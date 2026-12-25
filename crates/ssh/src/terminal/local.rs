use super::{FlowOptions, Source, TerminalReceiver, TerminalSession, create};
use crate::session::lock;
use crate::shell::typed_command;
use bytes::{Bytes, BytesMut};
use hostdeck_core::ssh::{TerminalEvent, TerminalSize};
use hostdeck_core::{Error, Result};
use portable_pty::{Child, ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use tokio::sync::{Notify, mpsc, oneshot};

#[derive(Debug, Clone)]
pub struct LocalTerminalOptions {
    pub size: TerminalSize,
    /// `None` uses the default shell: PowerShell on Windows, `$SHELL` elsewhere.
    pub program: Option<String>,
    pub args: Vec<String>,
    pub env: Vec<(String, OsString)>,
    /// `None` uses the user's folder.
    pub cwd: Option<PathBuf>,
    pub startup_command: Option<String>,
    pub flow: FlowOptions,
}

impl Default for LocalTerminalOptions {
    fn default() -> Self {
        Self {
            size: TerminalSize { cols: 80, rows: 24 },
            program: None,
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
            startup_command: None,
            flow: FlowOptions::default(),
        }
    }
}

type Master = Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>;

struct Pty {
    master: Master,
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

fn command(options: &LocalTerminalOptions) -> Result<CommandBuilder> {
    let mut command = match &options.program {
        Some(program) => CommandBuilder::new(program),
        #[cfg(windows)]
        None => CommandBuilder::new(windows_shell()),
        #[cfg(not(windows))]
        None => CommandBuilder::new_default_prog(),
    };
    if options.program.is_some() {
        command.args(&options.args);
    }
    if let Some(dir) = options.cwd.clone().or_else(std::env::home_dir) {
        if !dir.is_dir() {
            return Err(Error::not_found(format!("directory {}", dir.display())));
        }
        command.cwd(dir);
    }
    #[cfg(not(windows))]
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    for (key, value) in &options.env {
        command.env(key, value);
    }
    Ok(command)
}

#[cfg(windows)]
fn windows_shell() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    ["pwsh.exe", "powershell.exe"]
        .iter()
        .flat_map(|name| std::env::split_paths(&path).map(move |dir| dir.join(name)))
        .find(|p| p.is_file())
        .or_else(|| std::env::var_os("COMSPEC").map(PathBuf::from))
        .unwrap_or_else(|| "cmd.exe".into())
}

fn pty_size(size: TerminalSize) -> PtySize {
    PtySize {
        rows: size.rows,
        cols: size.cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn spawn(options: &LocalTerminalOptions) -> Result<Pty> {
    let command = command(options)?;
    let failed = |what: &str| {
        let what = what.to_owned();
        move |e: Box<dyn std::error::Error + Send + Sync>| {
            Error::new(hostdeck_core::ErrorCode::Io, format!("could not {what}"))
                .with_detail(e.to_string())
        }
    };
    let pair = native_pty_system()
        .openpty(pty_size(super::clamp(options.size)))
        .map_err(|e| failed("create the terminal")(e.into()))?;
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| failed("read the terminal")(e.into()))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|e| failed("write to the terminal")(e.into()))?;
    let child = pair
        .slave
        .spawn_command(command)
        .map_err(|e| failed("start the shell")(e.into()))?;
    let killer = child.clone_killer();
    Ok(Pty {
        master: Arc::new(Mutex::new(Some(pair.master))),
        reader,
        writer,
        child,
        killer,
    })
}

/// Output read and not taken yet beyond which the reading stops: the backpressure reaches the process.
const MAX_PENDING: usize = 128 * 1024;

/// What the reading thread leaves for the session. The pseudoconsole of Windows delivers line by
/// line, and handing over each one would cost a thread switch: whoever takes it takes all there is.
#[derive(Default)]
struct Shared {
    pending: Mutex<Pending>,
    space: Condvar,
    data: Notify,
}

#[derive(Default)]
struct Pending {
    bytes: BytesMut,
    finished: bool,
    abandoned: bool,
}

struct Chunks(Arc<Shared>);

impl Source for Chunks {
    async fn next(&mut self) -> Option<Bytes> {
        loop {
            {
                let mut pending = lock(&self.0.pending);
                if !pending.bytes.is_empty() {
                    self.0.space.notify_one();
                    return Some(pending.bytes.split().freeze());
                }
                if pending.finished {
                    return None;
                }
            }
            self.0.data.notified().await;
        }
    }
}

impl Drop for Chunks {
    fn drop(&mut self) {
        lock(&self.0.pending).abandoned = true;
        self.0.space.notify_one();
    }
}

/// The PTY only has blocking reads.
fn read_loop(mut reader: Box<dyn Read + Send>, shared: &Shared) {
    let mut buf = vec![0; 32 * 1024];
    while let Ok(n @ 1..) = reader.read(&mut buf) {
        let mut pending = shared
            .space
            .wait_while(lock(&shared.pending), |p| {
                !p.abandoned && p.bytes.len() >= MAX_PENDING
            })
            .unwrap_or_else(PoisonError::into_inner);
        if !pending.abandoned {
            pending.bytes.extend_from_slice(&buf[..n]);
            drop(pending);
            shared.data.notify_one();
        } else if !cfg!(windows) {
            // On Windows, closing the pseudoconsole hangs if nobody consumes the rest of the output.
            break;
        }
    }
    lock(&shared.pending).finished = true;
    shared.data.notify_one();
}

/// Opens a shell on the local machine, with the same interface as the SSH terminal.
pub async fn open_local_terminal(
    options: LocalTerminalOptions,
) -> Result<(TerminalSession, TerminalReceiver)> {
    let (options, pty) =
        tokio::task::spawn_blocking(move || spawn(&options).map(|pty| (options, pty)))
            .await
            .map_err(|_| Error::internal("terminal creation was interrupted"))??;
    let Pty {
        master,
        reader,
        mut writer,
        mut child,
        mut killer,
    } = pty;
    let (session, receiver, mut io) = create(options.size, options.flow);

    let shared = Arc::new(Shared::default());
    let chunks = Chunks(shared.clone());
    let (write_tx, mut write_rx) = mpsc::channel::<Vec<u8>>(4);
    let (exit_tx, exit_rx) = oneshot::channel();
    let thread = |name: &str, body: Box<dyn FnOnce() + Send>| {
        std::thread::Builder::new()
            .name(format!("hostdeck-pty-{name}"))
            .spawn(body)
    };
    thread("read", Box::new(move || read_loop(reader, &shared)))?;
    thread(
        "write",
        Box::new(move || {
            while let Some(data) = write_rx.blocking_recv() {
                if writer
                    .write_all(&data)
                    .and_then(|()| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        }),
    )?;
    let exited = master.clone();
    thread(
        "wait",
        Box::new(move || {
            let code = child
                .wait()
                .ok()
                .filter(|s| s.signal().is_none())
                .map(|s| s.exit_code());
            let _ = exit_tx.send(code);
            // Closing the pseudoconsole flushes what is left and ends the reading.
            let master = lock(&exited).take();
            drop(master);
        }),
    )?;

    tokio::spawn(async move {
        let stop = io.stop.clone();
        let gone = io.output.tx.clone();
        let mut chunks = chunks;
        let startup = options.startup_command.filter(|c| !c.trim().is_empty());
        let feed = async {
            if let Some(command) = startup {
                let _ = write_tx.send(typed_command(&command)).await;
            }
            while let Some(data) = io.input.recv().await {
                if write_tx.send(data).await.is_err() {
                    break;
                }
            }
            std::future::pending::<()>().await;
        };
        let resize = async {
            while io.size.changed().await.is_ok() {
                let size = *io.size.borrow_and_update();
                if let Some(master) = lock(&master).as_ref() {
                    let _ = master.resize(pty_size(size));
                }
            }
            std::future::pending::<()>().await;
        };
        let finished = tokio::select! {
            () = stop.cancelled() => false,
            () = gone.closed() => false,
            r = io.output.pump(&mut chunks) => r.is_ok(),
            () = feed => false,
            () = resize => false,
        };
        io.connected.store(false, Ordering::Release);
        if finished {
            let code = exit_rx.await.unwrap_or(None);
            let _ = io.output.event(TerminalEvent::Exit { code }).await;
        } else {
            drop(chunks);
            // It may block, so it leaves here.
            tokio::task::spawn_blocking(move || {
                // On Windows, a command the shell is starting at this very moment may survive.
                // Closing the console and killing the shell right after was the order that left the
                // fewest leftovers.
                if cfg!(windows) {
                    drop(lock(&master).take());
                }
                let _ = killer.kill();
            });
        }
    });
    Ok((session, receiver))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One line per read, like the pseudoconsole of Windows.
    struct Lines(usize);
    impl Read for Lines {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0 == 0 {
                return Ok(0);
            }
            self.0 -= 1;
            buf[..8].copy_from_slice(b"a line\r\n");
            Ok(8)
        }
    }

    #[tokio::test]
    async fn joins_the_lines_and_waits_for_whoever_reads() {
        let shared = Arc::new(Shared::default());
        let mut chunks = Chunks(shared.clone());
        let total = 5 * MAX_PENDING;
        let reader = std::thread::spawn({
            let shared = shared.clone();
            move || read_loop(Box::new(Lines(total / 8)), &shared)
        });
        while lock(&shared.pending).bytes.len() < MAX_PENDING {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        let first = chunks.next().await.unwrap();
        assert_eq!(first.len(), MAX_PENDING);
        let mut got = first.to_vec();
        while let Some(chunk) = chunks.next().await {
            got.extend_from_slice(&chunk);
        }
        assert_eq!(got, b"a line\r\n".repeat(total / 8));
        reader.join().unwrap();
    }

    #[test]
    fn giving_up_releases_the_reader() {
        let shared = Arc::new(Shared::default());
        let chunks = Chunks(shared.clone());
        let reader = std::thread::spawn({
            let shared = shared.clone();
            move || read_loop(Box::new(Lines(MAX_PENDING)), &shared)
        });
        while lock(&shared.pending).bytes.len() < MAX_PENDING {
            std::thread::yield_now();
        }
        drop(chunks);
        reader.join().unwrap();
    }
}
