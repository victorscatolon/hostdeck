//! Processes whose input and output are the connection, on this computer or on a host.
use futures::FutureExt;
use futures::future::BoxFuture;
use hostdeck_core::ssh::SshChannels;
use hostdeck_core::{Error, ErrorCode, Result};
use std::io;
use std::pin::Pin;
use std::process::Stdio;
use std::task::{Context, Poll, ready};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};
use tokio_util::sync::CancellationToken;

/// What is kept of the messages of a process.
const MAX_MESSAGE: usize = 4096;
const MAX_OUTPUT: u64 = 64 * 1024;
const PREFACE: &[u8] = b"HTTP/";

/// Dropping it ends the process.
pub(crate) struct Process {
    stdin: Box<dyn AsyncWrite + Unpin + Send>,
    stdout: Box<dyn AsyncRead + Unpin + Send>,
    stderr: Box<dyn AsyncRead + Unpin + Send>,
    exit: BoxFuture<'static, Option<i64>>,
}

pub(crate) struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub code: Option<i64>,
}

impl Process {
    pub fn spawn(program: &str, args: &[String]) -> Result<Self> {
        let mut command = tokio::process::Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            // The messages of `wsl.exe` itself come in UTF-16 without this variable.
            command
                .creation_flags(CREATE_NO_WINDOW)
                .env("WSL_UTF8", "1");
        }
        let mut child = command.spawn().map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => {
                Error::new(ErrorCode::Unsupported, "the program was not found").with_detail(program)
            }
            _ => Error::from(e),
        })?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(Error::internal("process without its input or output"));
        };
        Ok(Self {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
            exit: async move { child.wait().await.ok()?.code().map(i64::from) }.boxed(),
        })
    }

    pub async fn remote(channels: &dyn SshChannels, command: &str) -> Result<Self> {
        let process = channels.exec(command).await?;
        let exit = process.exit;
        Ok(Self {
            stdin: process.stdin,
            stdout: process.stdout,
            stderr: process.stderr,
            exit: async move { exit.await.ok().flatten().map(i64::from) }.boxed(),
        })
    }

    /// Runs it to the end without giving it any input.
    pub async fn collect(self, limit: Duration, cancel: &CancellationToken) -> Result<Output> {
        let Self {
            stdin,
            stdout,
            stderr,
            exit,
        } = self;
        drop(stdin);
        let run = async {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let (mut stdout, mut stderr) = (stdout.take(MAX_OUTPUT), stderr.take(MAX_OUTPUT));
            tokio::try_join!(stdout.read_to_end(&mut out), stderr.read_to_end(&mut err))?;
            Ok(Output {
                stdout: out,
                stderr: err,
                code: exit.await,
            })
        };
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(Error::cancelled()),
            r = tokio::time::timeout(limit, run) => {
                r.map_err(|_| Error::new(ErrorCode::Timeout, "the command took too long"))?
            }
        }
    }

    pub fn into_stream(self) -> ProcessStream {
        ProcessStream {
            process: self,
            spoke: false,
            stdout_ended: false,
            stderr_ended: false,
            said: Vec::new(),
            complained: Vec::new(),
        }
    }
}

/// Until the first byte of an HTTP answer arrives, whatever goes wrong is told by what the process
/// writes and by how it ends: the reading then fails with a `hostdeck_core::Error` inside.
pub(crate) struct ProcessStream {
    process: Process,
    spoke: bool,
    stdout_ended: bool,
    stderr_ended: bool,
    said: Vec<u8>,
    complained: Vec<u8>,
}

fn keep(target: &mut Vec<u8>, bytes: &[u8]) {
    let room = MAX_MESSAGE.saturating_sub(target.len());
    target.extend(bytes.iter().take(room));
}

impl ProcessStream {
    /// A full pipe would stop the process, so it is always emptied.
    fn drain_stderr(&mut self, cx: &mut Context<'_>) {
        let mut chunk = [0; 1024];
        while !self.stderr_ended {
            let mut buf = ReadBuf::new(&mut chunk);
            match Pin::new(&mut self.process.stderr).poll_read(cx, &mut buf) {
                Poll::Ready(Ok(())) if !buf.filled().is_empty() => {
                    keep(&mut self.complained, buf.filled());
                }
                Poll::Ready(_) => self.stderr_ended = true,
                Poll::Pending => return,
            }
        }
    }
}

impl AsyncRead for ProcessStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        this.drain_stderr(cx);
        while !this.stdout_ended {
            let before = buf.filled().len();
            ready!(Pin::new(&mut this.process.stdout).poll_read(cx, buf))?;
            if this.spoke {
                return Poll::Ready(Ok(()));
            }
            let new = &buf.filled()[before..];
            let known = new.len().min(PREFACE.len());
            if new.is_empty() {
                this.stdout_ended = true;
            } else if this.said.is_empty() && new[..known] == PREFACE[..known] {
                this.spoke = true;
                return Poll::Ready(Ok(()));
            } else {
                keep(&mut this.said, new);
                buf.set_filled(before);
            }
        }
        if !this.stderr_ended {
            return Poll::Pending;
        }
        let code = ready!(this.process.exit.as_mut().poll(cx));
        // The future of the exit cannot be polled again.
        this.process.exit = std::future::ready(code).boxed();
        let error = explain(&this.complained, &this.said, code);
        Poll::Ready(Err(io::Error::other(error)))
    }
}

impl AsyncWrite for ProcessStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let written = ready!(Pin::new(&mut self.process.stdin).poll_write(cx, buf));
        Poll::Ready(match written {
            // The process ended before answering: the reading tells why.
            Err(_) if !self.spoke => Ok(buf.len()),
            other => other,
        })
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let flushed = ready!(Pin::new(&mut self.process.stdin).poll_flush(cx));
        Poll::Ready(if self.spoke { flushed } else { Ok(()) })
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.process.stdin).poll_shutdown(cx)
    }
}

/// Why a process that should reach the engine did not. `detail` has what it said.
pub(crate) fn explain(stderr: &[u8], stdout: &[u8], code: Option<i64>) -> Error {
    let text = [stderr, stdout]
        .map(|bytes| String::from_utf8_lossy(bytes).trim().to_owned())
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let lower = text.to_lowercase();
    let has = |any: &[&str]| any.iter().any(|t| lower.contains(t));
    let missing = code == Some(127)
        || has(&[
            "execvpe",
            "command not found",
            "not recognized",
            "is not a docker command",
            "unknown command",
            "unrecognized command",
        ]);
    let (code, message) = if has(&["distro_not_found"]) {
        (ErrorCode::NotFound, "the distribution does not exist")
    } else if missing {
        (ErrorCode::Unsupported, "the program was not found")
    } else if has(&["permission denied", "access is denied"]) {
        (
            ErrorCode::PermissionDenied,
            "the user may not talk to the engine",
        )
    } else {
        (ErrorCode::Network, "the engine does not answer")
    };
    let mut detail: String = text.chars().take(500).collect();
    if detail.is_empty() {
        detail = "the process ended without a message".into();
    }
    Error::new(code, message).with_detail(detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_apart_why_the_engine_does_not_answer() {
        let code = |text: &str, exit| explain(text.as_bytes(), b"", Some(exit)).code;
        // Real messages of Docker 29, Podman 5.8 and WSL.
        assert_eq!(
            code(
                "failed to open the raw stream connection: dial unix /var/run/docker.sock: connect: permission denied",
                1
            ),
            ErrorCode::PermissionDenied
        );
        assert_eq!(
            code(
                "Error: failed to open connection to podman: unable to connect to Podman socket: Get \"http://d/v5.8.0/libpod/_ping\": dial unix /run/user/1000/podman/podman.sock: connect: no such file or directory",
                125
            ),
            ErrorCode::Network
        );
        assert_eq!(
            code(
                "<3>WSL (33162 - Relay) ERROR: CreateProcessCommon:818: execvpe(podman) failed: No such file or directory",
                1
            ),
            ErrorCode::Unsupported
        );
        assert_eq!(
            code("sh: 1: exec: podman: not found", 127),
            ErrorCode::Unsupported
        );
        assert_eq!(
            code("Error code: Wsl/Service/WSL_E_DISTRO_NOT_FOUND", -1),
            ErrorCode::NotFound
        );
    }
}
