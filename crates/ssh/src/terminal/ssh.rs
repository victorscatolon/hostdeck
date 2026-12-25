use super::{Backend, Gone, Source, TerminalOptions, TerminalReceiver, TerminalSession, create};
use crate::channel::{ChannelReader, ChannelWriter};
use crate::error::from_russh;
use crate::manager::{Phase, SshConnection};
use crate::session::Session;
use crate::shell;
use bytes::Bytes;
use hostdeck_core::Result;
use hostdeck_core::ssh::{ConnectionState, TerminalEvent, TerminalSize};
use russh::{ChannelMsg, Pty};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::sync::{mpsc, watch};

struct Shell {
    reader: ShellReader,
    writer: ChannelWriter,
}

struct ShellReader {
    reader: ChannelReader,
    /// `Some` when the server ended the shell; `None` at the end means a drop.
    exit: Option<Option<u32>>,
}

impl Source for ShellReader {
    async fn next(&mut self) -> Option<Bytes> {
        loop {
            match self.reader.next().await? {
                ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                    return Some(data);
                }
                ChannelMsg::ExitStatus { exit_status } => self.exit = Some(Some(exit_status)),
                ChannelMsg::ExitSignal { .. } => self.exit = Some(None),
                ChannelMsg::Close => {
                    self.exit.get_or_insert(None);
                    return None;
                }
                _ => {}
            }
        }
    }
}

async fn open_shell(
    session: Arc<Session>,
    options: &TerminalOptions,
    size: TerminalSize,
) -> Result<Shell> {
    let mut channel = session.open_session().await?;
    let modes = [
        (Pty::IUTF8, 1),
        (Pty::TTY_OP_ISPEED, 38400),
        (Pty::TTY_OP_OSPEED, 38400),
    ];
    channel
        .get()?
        .request_pty(
            true,
            &options.term,
            size.cols.into(),
            size.rows.into(),
            0,
            0,
            &modes,
        )
        .await
        .map_err(from_russh)?;
    channel.expect_success("allocating a terminal").await?;
    match (&options.command, &options.cwd) {
        (Some(command), _) => {
            let line = shell::command_line(command)?;
            channel.get()?.exec(true, line).await
        }
        (None, None) => channel.get()?.request_shell(true).await,
        (None, Some(cwd)) => channel.get()?.exec(true, shell::login_shell_in(cwd)?).await,
    }
    .map_err(from_russh)?;
    channel.expect_success("starting the shell").await?;
    let (reader, writer) = channel.split()?;
    if let Some(command) = options
        .startup_command
        .as_deref()
        .filter(|c| !c.trim().is_empty())
    {
        writer.data(shell::typed_command(command)).await?;
    }
    Ok(Shell {
        reader: ShellReader { reader, exit: None },
        writer,
    })
}

impl SshConnection {
    /// Opens a shell with a PTY. If the connection drops and the host has `auto_reconnect`, a new
    /// shell is opened in the same `TerminalSession`; state changes arrive as
    /// `TerminalEvent::Connection`.
    pub async fn open_terminal(
        &self,
        options: TerminalOptions,
    ) -> Result<(TerminalSession, TerminalReceiver)> {
        let size = super::clamp(options.size);
        let shell = self.with_session(|s| open_shell(s, &options, size)).await?;
        let (session, receiver, backend) = create(size, options.flow.clone());
        tokio::spawn(run(self.clone(), options, shell, backend));
        Ok((session, receiver))
    }
}

/// Passes on typing and resizes. Never ends: an error here always comes with the end of the
/// reading, which is what decides.
async fn feed(
    writer: &ChannelWriter,
    input: &mut mpsc::Receiver<Vec<u8>>,
    size: &mut watch::Receiver<TerminalSize>,
) {
    let write = async {
        while let Some(data) = input.recv().await {
            if writer.data(data).await.is_err() {
                break;
            }
        }
    };
    let resize = async {
        while size.changed().await.is_ok() {
            let s = *size.borrow_and_update();
            let _ = writer
                .write
                .window_change(s.cols.into(), s.rows.into(), 0, 0)
                .await;
        }
    };
    tokio::join!(write, resize);
    std::future::pending::<()>().await;
}

async fn run(
    connection: SshConnection,
    options: TerminalOptions,
    mut shell: Shell,
    mut io: Backend,
) {
    let stop = io.stop.clone();
    let gone = io.output.tx.clone();
    tokio::select! {
        () = stop.cancelled() => {}
        () = gone.closed() => {}
        _ = async {
            loop {
                io.output.event(TerminalEvent::Connection { state: ConnectionState::Connected }).await?;
                io.connected.store(true, Ordering::Release);
                tokio::select! {
                    r = io.output.pump(&mut shell.reader) => r?,
                    () = feed(&shell.writer, &mut io.input, &mut io.size) => {}
                }
                io.connected.store(false, Ordering::Release);
                if let Some(code) = shell.reader.exit {
                    return io.output.event(TerminalEvent::Exit { code }).await;
                }
                match reopen(&connection, &options, &mut io).await? {
                    Some(next) => shell = next,
                    None => return Ok(()),
                }
            }
        } => {}
    }
    io.connected.store(false, Ordering::Release);
}

/// Follows the reconnection until there is a new shell. `None` when there will be no other.
async fn reopen(
    connection: &SshConnection,
    options: &TerminalOptions,
    io: &mut Backend,
) -> Result<Option<Shell>, Gone> {
    let mut phase = connection.phase();
    loop {
        let current = phase.borrow_and_update().clone();
        match current {
            Phase::Connected(session) if !session.is_closed() => {
                let size = *io.size.borrow_and_update();
                match open_shell(session.clone(), options, size).await {
                    Ok(shell) => {
                        // Leftovers typed before the drop must not run in the new shell.
                        while io.input.try_recv().is_ok() {}
                        return Ok(Some(shell));
                    }
                    Err(_) if session.is_closed() && connection.auto_reconnect() => {}
                    Err(e) => {
                        let state = ConnectionState::Disconnected {
                            reason: Some(e.message),
                        };
                        io.output.event(TerminalEvent::Connection { state }).await?;
                        return Ok(None);
                    }
                }
            }
            // The session died, but the supervisor has not published the next state yet.
            Phase::Connected(_) | Phase::Connecting => {}
            phase => {
                let state = phase.state();
                io.output.event(TerminalEvent::Connection { state }).await?;
                if matches!(phase, Phase::Closed(_)) {
                    return Ok(None);
                }
            }
        }
        if phase.changed().await.is_err() {
            return Ok(None);
        }
    }
}
