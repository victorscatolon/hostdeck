//! What the two protocols have in common: the shared screen, the pace of the frames and the end.
use crate::{Screen, wire};
use portopus_core::desktop::{DesktopEvent, DesktopInput};
use portopus_core::{Error, ErrorCode, Result};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{Notify, mpsc};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, DropGuard};

/// Frames sent and not yet drawn. Two keep the UI busy without piling up old pictures.
const MAX_UNACKED: usize = 2;
/// Shortest interval between frames: about 60 per second.
const FRAME: Duration = Duration::from_millis(16);

#[derive(Debug)]
pub enum DesktopOutput {
    /// Message in the format of `wire`.
    Bytes(Vec<u8>),
    Event(DesktopEvent),
}

/// What the session asks from the protocol.
#[derive(Debug)]
pub(crate) enum Command {
    Input(DesktopInput),
    Resize { width: u16, height: u16 },
    Clipboard(String),
}

struct Shared {
    screen: Mutex<Screen>,
    changed: Notify,
    unacked: AtomicUsize,
    acked: Notify,
}

impl Shared {
    fn screen(&self) -> MutexGuard<'_, Screen> {
        self.screen.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Control of an open screen. Dropping it disconnects.
pub struct DesktopSession {
    commands: mpsc::Sender<Command>,
    shared: Arc<Shared>,
    view_only: bool,
    clipboard: bool,
    _stop: DropGuard,
}

impl DesktopSession {
    async fn send(&self, command: Command) -> Result<()> {
        self.commands
            .send(command)
            .await
            .map_err(|_| Error::new(ErrorCode::Network, "the remote desktop is not connected"))
    }

    pub async fn input(&self, events: Vec<DesktopInput>) -> Result<()> {
        if self.view_only {
            return Ok(());
        }
        for event in events {
            self.send(Command::Input(event)).await?;
        }
        Ok(())
    }

    pub async fn resize(&self, width: u16, height: u16) -> Result<()> {
        if self.view_only || width == 0 || height == 0 {
            return Ok(());
        }
        self.send(Command::Resize { width, height }).await
    }

    pub async fn set_clipboard(&self, text: String) -> Result<()> {
        if self.view_only || !self.clipboard {
            return Ok(());
        }
        self.send(Command::Clipboard(text)).await
    }

    /// One frame was drawn.
    pub fn ack(&self) {
        let _ = self
            .shared
            .unacked
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1));
        self.shared.acked.notify_one();
    }
}

/// Ends (`None`) after `Disconnected`. Dropping it also disconnects.
pub struct DesktopReceiver {
    output: mpsc::Receiver<DesktopOutput>,
}

impl DesktopReceiver {
    pub async fn recv(&mut self) -> Option<DesktopOutput> {
        self.output.recv().await
    }
}

/// Side of the protocol. It draws on the screen, and the frames go out by themselves.
pub(crate) struct Backend {
    pub commands: mpsc::Receiver<Command>,
    pub output: Output,
}

#[derive(Clone)]
pub(crate) struct Output {
    shared: Arc<Shared>,
    tx: mpsc::Sender<DesktopOutput>,
}

impl Output {
    /// Changes the screen. Never wait for anything inside.
    pub fn draw<T>(&self, change: impl FnOnce(&mut Screen) -> T) -> T {
        let (result, changed) = {
            let mut screen = self.shared.screen();
            let result = change(&mut screen);
            (result, screen.changed())
        };
        if changed {
            self.shared.changed.notify_one();
        }
        result
    }

    pub async fn event(&self, event: DesktopEvent) {
        let _ = self.tx.send(DesktopOutput::Event(event)).await;
    }

    /// Sound or cursor, already in the format of `wire`. Lost if the UI is far behind: neither is
    /// worth delaying the screen.
    pub fn bytes(&self, message: Vec<u8>) {
        let _ = self.tx.try_send(DesktopOutput::Bytes(message));
    }

    async fn frames(&self) {
        let mut due = Instant::now();
        loop {
            while self.shared.unacked.load(Ordering::Acquire) >= MAX_UNACKED {
                self.shared.acked.notified().await;
            }
            tokio::time::sleep_until(due).await;
            let frame = self.shared.screen().take_frame();
            let Some(frame) = frame else {
                self.shared.changed.notified().await;
                continue;
            };
            // Counted from when this one was due: the timer of Windows wakes up to 16 ms late, and
            // adding that to every frame would halve the rate.
            let now = Instant::now();
            due = (due + FRAME).max(now.checked_sub(FRAME).unwrap_or(now));
            self.shared.unacked.fetch_add(1, Ordering::AcqRel);
            // Milliseconds of work on a large screen.
            let Ok(frame) = tokio::task::spawn_blocking(|| wire::compress(frame)).await else {
                return;
            };
            if self.tx.send(DesktopOutput::Bytes(frame)).await.is_err() {
                return;
            }
        }
    }
}

pub(crate) struct Start {
    pub screen: Screen,
    pub view_only: bool,
    pub clipboard: bool,
    /// Must be `DesktopEvent::Connected`.
    pub connected: DesktopEvent,
}

/// Starts the session of a protocol already connected. `run` ends when the remote computer
/// disconnects; its error is what the user sees. It is dropped when the UI closes the session.
pub(crate) fn start<F>(
    start: Start,
    run: impl FnOnce(Backend) -> F,
) -> (DesktopSession, DesktopReceiver)
where
    F: Future<Output = Result<()>> + Send + 'static,
{
    let (commands, command_rx) = mpsc::channel(256);
    let (tx, output) = mpsc::channel(64);
    let shared = Arc::new(Shared {
        screen: Mutex::new(start.screen),
        changed: Notify::new(),
        unacked: AtomicUsize::new(0),
        acked: Notify::new(),
    });
    let stop = CancellationToken::new();
    let out = Output {
        shared: shared.clone(),
        tx,
    };
    let running = run(Backend {
        commands: command_rx,
        output: out.clone(),
    });
    let session = DesktopSession {
        commands,
        shared,
        view_only: start.view_only,
        clipboard: start.clipboard,
        _stop: stop.clone().drop_guard(),
    };
    tokio::spawn(async move {
        out.event(start.connected).await;
        let gone = out.tx.clone();
        // On a task of its own, a panic in a decoder ends the session and not the frames' task.
        let mut running = tokio::spawn(running);
        let error = tokio::select! {
            r = &mut running => match r {
                Ok(r) => r.err(),
                Err(e) => Some(Error::internal(format!("the session failed: {e}"))),
            },
            () = async { tokio::join!(out.frames(), std::future::pending::<()>()); } => None,
            () = stop.cancelled() => { running.abort(); return }
            () = gone.closed() => { running.abort(); return }
        };
        out.event(DesktopEvent::Disconnected { error }).await;
    });
    (session, DesktopReceiver { output })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rect;

    fn begin<F: Future<Output = Result<()>> + Send + 'static>(
        view_only: bool,
        run: impl FnOnce(Backend) -> F,
    ) -> (DesktopSession, DesktopReceiver) {
        let connected = DesktopEvent::Connected {
            width: 8,
            height: 8,
            name: String::new(),
            insecure: false,
            can_resize: false,
        };
        start(
            Start {
                screen: Screen::new(8, 8).unwrap(),
                view_only,
                clipboard: true,
                connected,
            },
            run,
        )
    }

    async fn next(rx: &mut DesktopReceiver) -> Option<DesktopOutput> {
        tokio::time::timeout(Duration::from_millis(300), rx.recv())
            .await
            .ok()
            .flatten()
    }

    #[tokio::test]
    async fn waits_for_the_ui_and_then_sends_only_the_latest_picture() {
        let (tx, mut turn) = mpsc::channel::<u8>(1);
        let (session, mut rx) = begin(false, |b| async move {
            while let Some(v) = turn.recv().await {
                b.output
                    .draw(|s| s.draw(Rect::new(0, 0, 1, 1), &[v; 4], false))?;
            }
            Ok(())
        });
        assert!(matches!(
            next(&mut rx).await,
            Some(DesktopOutput::Event(DesktopEvent::Connected { .. }))
        ));
        assert!(matches!(next(&mut rx).await, Some(DesktopOutput::Bytes(_))));
        tx.send(1).await.unwrap();
        assert!(matches!(next(&mut rx).await, Some(DesktopOutput::Bytes(_))));
        for v in 2..=9 {
            tx.send(v).await.unwrap();
        }
        assert!(next(&mut rx).await.is_none(), "two frames are pending");
        session.ack();
        let Some(DesktopOutput::Bytes(frame)) = next(&mut rx).await else {
            panic!("no frame after the ack");
        };
        assert_eq!(frame[16..], [9, 9, 9]);
        session.ack();
        session.ack();
        assert!(next(&mut rx).await.is_none());
    }

    #[tokio::test]
    async fn the_end_arrives_with_the_reason_even_without_acks() {
        let (_session, mut rx) = begin(false, |_| async { Err(Error::invalid("bad server")) });
        let mut last = None;
        while let Some(o) = next(&mut rx).await {
            last = Some(o);
        }
        let Some(DesktopOutput::Event(DesktopEvent::Disconnected { error: Some(e) })) = last else {
            panic!("ended with {last:?}");
        };
        assert_eq!(e.message, "bad server");
    }

    #[tokio::test]
    async fn view_only_sends_nothing_and_closing_stops_the_protocol() {
        let (seen_tx, mut seen) = mpsc::channel(1);
        let (session, _rx) = begin(true, |mut b| async move {
            while let Some(c) = b.commands.recv().await {
                let _ = seen_tx.send(format!("{c:?}")).await;
            }
            Ok(())
        });
        session.input(vec![DesktopInput::ReleaseAll]).await.unwrap();
        session.set_clipboard("x".into()).await.unwrap();
        session.resize(10, 10).await.unwrap();
        drop(session);
        let end = tokio::time::timeout(Duration::from_secs(1), seen.recv()).await;
        assert_eq!(end.unwrap(), None);
    }
}
