//! A shell of a host kept open between the commands of an agent, so that the folder, the variables
//! and the functions stay.
use portopus_core::ssh::{RemoteProcess, SshChannels};
use portopus_core::{Error, ErrorCode, Result, new_id};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::Instant;

/// `bash` when there is one, without the files of the user, which may ask something. Works from any
/// login shell.
const START: &str = "exec sh -c 'command -v bash >/dev/null 2>&1 && exec bash --noprofile --norc 2>&1; exec sh 2>&1'";
/// The beginning says what ran and the end how it finished.
const HEAD: usize = 16 * 1024;
const TAIL: usize = 48 * 1024;
const COMPACT: usize = 1024 * 1024;

pub struct Shell {
    stdin: Box<dyn AsyncWrite + Unpin + Send>,
    stdout: Box<dyn AsyncRead + Unpin + Send>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    /// Standard output and errors, in the order they came.
    pub text: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    /// The shell ended with the command, such as in `exit`.
    pub ended: bool,
}

/// Keeps the start and the end of what does not fit.
#[derive(Default)]
pub struct Kept {
    head: Vec<u8>,
    rest: Vec<u8>,
    dropped: usize,
}

impl Kept {
    pub fn push(&mut self, data: &[u8]) {
        let room = HEAD.saturating_sub(self.head.len()).min(data.len());
        self.head.extend_from_slice(&data[..room]);
        self.rest.extend_from_slice(&data[room..]);
        if self.rest.len() > COMPACT {
            self.compact();
        }
    }

    fn compact(&mut self) {
        let extra = self.rest.len().saturating_sub(TAIL);
        self.rest.drain(..extra);
        self.dropped += extra;
    }

    pub fn text(mut self) -> String {
        self.compact();
        if self.dropped == 0 {
            self.head.append(&mut self.rest);
            return String::from_utf8_lossy(&self.head).into_owned();
        }
        format!(
            "{}\n… [{} bytes left out] …\n{}",
            String::from_utf8_lossy(&self.head),
            self.dropped,
            String::from_utf8_lossy(&self.rest)
        )
    }
}

/// Text between single quotes for a POSIX shell.
pub fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

impl Shell {
    pub async fn open(channels: &dyn SshChannels) -> Result<Self> {
        let RemoteProcess { stdin, stdout, .. } = channels.exec(START).await?;
        Ok(Self { stdin, stdout })
    }

    /// Gives the shell back when it can go on. After a time-out it cannot: the command may still be
    /// running in it, and dropping it asks the server to end it.
    pub async fn run(mut self, command: &str, limit: Duration) -> Result<(Output, Option<Self>)> {
        let mark = format!("portopus-{}", new_id());
        // `command` keeps a syntax error from ending a POSIX shell. The input is empty, so that the
        // program does not read the lines that come next.
        let line = format!(
            "{{ command eval {}; }} </dev/null 2>&1; printf '\\n%s %s\\n' {mark} \"$?\"\n",
            quote(command)
        );
        let lost = || {
            Error::new(
                ErrorCode::Network,
                "the shell of the host was closed; run the command again",
            )
        };
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|_| lost())?;
        self.stdin.flush().await.map_err(|_| lost())?;
        let until = Instant::now() + limit;
        let mut kept = Kept::default();
        // What may be the start of the mark, not given to `kept` yet.
        let mut window: Vec<u8> = Vec::new();
        let start = format!("\n{mark} ").into_bytes();
        let mut buffer = vec![0; 32 * 1024];
        let mut out = Output::default();
        loop {
            let read = tokio::time::timeout_at(until, self.stdout.read(&mut buffer)).await;
            let n = match read {
                Err(_) => {
                    kept.push(&window);
                    out.text = kept.text();
                    out.timed_out = true;
                    return Ok((out, None));
                }
                Ok(Err(e)) => return Err(e.into()),
                Ok(Ok(0)) => {
                    kept.push(&window);
                    out.text = kept.text();
                    out.ended = true;
                    return Ok((out, None));
                }
                Ok(Ok(n)) => n,
            };
            window.extend_from_slice(&buffer[..n]);
            if let Some(at) = find(&window, &start) {
                let code = &window[at + start.len()..];
                let Some(end) = code.iter().position(|b| *b == b'\n') else {
                    continue;
                };
                out.exit_code = std::str::from_utf8(&code[..end])
                    .ok()
                    .and_then(|c| c.trim().parse().ok());
                kept.push(&window[..at]);
                out.text = kept.text();
                return Ok((out, Some(self)));
            }
            let safe = window.len().saturating_sub(start.len());
            kept.push(&window[..safe]);
            window.drain(..safe);
        }
    }
}

fn find(text: &[u8], what: &[u8]) -> Option<usize> {
    text.windows(what.len()).position(|w| w == what)
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use portopus_core::ssh::BoxStream;
    use std::path::Path;
    use std::process::Stdio;

    /// Runs in the shell of this computer. On Windows, in the one that comes with Git.
    struct Here;

    #[async_trait]
    impl SshChannels for Here {
        async fn open_subsystem(&self, _: &str) -> Result<BoxStream> {
            Err(Error::invalid("not here"))
        }
        async fn open_tcp(&self, _: &str, _: u16) -> Result<BoxStream> {
            Err(Error::invalid("not here"))
        }
        async fn exec(&self, command: &str) -> Result<RemoteProcess> {
            let git = Path::new("C:/Program Files/Git/bin/sh.exe");
            let program = if cfg!(windows) { git } else { Path::new("sh") };
            let mut child = tokio::process::Command::new(program)
                .args(["-c", command])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(false)
                .spawn()?;
            let (tx, exit) = tokio::sync::oneshot::channel();
            let process = RemoteProcess {
                stdin: Box::new(child.stdin.take().unwrap()),
                stdout: Box::new(child.stdout.take().unwrap()),
                stderr: Box::new(child.stderr.take().unwrap()),
                exit,
            };
            tokio::spawn(async move {
                let code = child.wait().await.ok().and_then(|s| s.code());
                let _ = tx.send(code.map(|c| c as u32));
            });
            Ok(process)
        }
    }

    const LIMIT: Duration = Duration::from_secs(20);

    async fn next(shell: Shell, command: &str) -> (Output, Option<Shell>) {
        shell.run(command, LIMIT).await.unwrap()
    }

    #[tokio::test]
    async fn the_folder_and_the_variables_stay() {
        let shell = Shell::open(&Here).await.unwrap();
        let (out, shell) = next(shell, "cd / && NAME=\"it's here\"; false").await;
        assert_eq!((out.text.as_str(), out.exit_code), ("", Some(1)));
        let (out, shell) = next(shell.unwrap(), "pwd; printf %s \"$NAME\"; echo oops >&2").await;
        assert_eq!(out.text, "/\nit's hereoops\n");
        assert_eq!(out.exit_code, Some(0));
        // It would swallow what comes next if it had the input of the shell.
        let (out, shell) = next(shell.unwrap(), "cat").await;
        assert_eq!((out.text.as_str(), out.exit_code), ("", Some(0)));
        let (out, shell) = next(shell.unwrap(), "if then ;").await;
        assert_ne!(out.exit_code, Some(0));
        let (out, shell) = next(shell.unwrap(), "for i in 1 2\ndo echo $i\ndone").await;
        assert_eq!(out.text, "1\n2\n");
        let (out, shell) = next(shell.unwrap(), "echo bye; exit 3").await;
        assert!(out.ended && shell.is_none());
        assert_eq!(out.text, "bye\n");
    }

    #[tokio::test]
    async fn a_long_output_keeps_both_ends() {
        let shell = Shell::open(&Here).await.unwrap();
        let many = "i=0; while [ $i -lt 20000 ]; do echo \"line $i\"; i=$((i+1)); done";
        let (out, shell) = next(shell, many).await;
        assert!(shell.is_some());
        assert!(out.text.starts_with("line 0\nline 1\n"));
        assert!(out.text.ends_with("line 19999\n"));
        assert!(out.text.contains("bytes left out"));
        assert!(out.text.len() < HEAD + TAIL + 100);
    }

    #[tokio::test]
    async fn what_takes_too_long_gives_what_it_had() {
        let shell = Shell::open(&Here).await.unwrap();
        // Starting the shell can take longer than the limit below on a busy computer.
        let (_, shell) = next(shell, "true").await;
        let (out, shell) = shell
            .unwrap()
            .run("echo first; sleep 5", Duration::from_millis(1500))
            .await
            .unwrap();
        assert!(out.timed_out && shell.is_none());
        assert_eq!(out.text.trim_end(), "first");
    }
}
