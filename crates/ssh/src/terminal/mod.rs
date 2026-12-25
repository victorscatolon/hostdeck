//! Terminal session: the same interface for a shell on a host or on this computer, Telnet and serial.
#[cfg(feature = "local-terminal")]
pub(crate) mod local;
#[cfg(feature = "local-terminal")]
pub(crate) mod serial;
mod ssh;
pub(crate) mod telnet;

use crate::x11::X11Server;
use bytes::{Bytes, BytesMut};
use hostdeck_core::ssh::{ConnectionState, TerminalEvent, TerminalSize};
use hostdeck_core::{Error, ErrorCode, Result};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::{Notify, mpsc, watch};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, DropGuard};

#[derive(Debug, Clone)]
pub struct FlowOptions {
    /// Bytes delivered and not acknowledged beyond which the reading stops. May be exceeded by at
    /// most one batch.
    pub max_unacked: usize,
    pub max_batch: usize,
    /// Minimum interval between batches. The first byte after a pause goes out at once, without
    /// waiting.
    pub batch_delay: Duration,
}

impl Default for FlowOptions {
    fn default() -> Self {
        Self {
            max_unacked: 512 * 1024,
            max_batch: 64 * 1024,
            batch_delay: Duration::from_millis(4),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TerminalOptions {
    pub size: TerminalSize,
    /// Accepts an absolute path, `~`, `~/...` or one relative to the home folder. Requires
    /// `/bin/sh` on the server.
    pub cwd: Option<String>,
    /// Program and arguments to run instead of the login shell, also after a reconnection. The
    /// terminal ends with it, and `cwd` does not apply.
    pub command: Option<Vec<String>>,
    /// Typed into the shell on every opening, including after a reconnection.
    pub startup_command: Option<String>,
    pub term: String,
    /// Where the graphical programs of the server open their windows, also after a reconnection.
    pub x11: Option<X11Server>,
    pub flow: FlowOptions,
}

impl Default for TerminalOptions {
    fn default() -> Self {
        Self {
            size: TerminalSize { cols: 80, rows: 24 },
            cwd: None,
            command: None,
            startup_command: None,
            term: "xterm-256color".into(),
            x11: None,
            flow: FlowOptions::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum TerminalOutput {
    Data(Vec<u8>),
    Event(TerminalEvent),
}

struct Flow {
    options: FlowOptions,
    unacked: AtomicUsize,
    acked: Notify,
}

impl Flow {
    async fn ready(&self) {
        while self.unacked.load(Ordering::Acquire) >= self.options.max_unacked.max(1) {
            self.acked.notified().await;
        }
    }
    fn ack(&self, bytes: usize) {
        let _ = self
            .unacked
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                Some(n.saturating_sub(bytes))
            });
        self.acked.notify_one();
    }
}

/// Control of an open terminal. Dropping it ends the shell.
pub struct TerminalSession {
    input: mpsc::Sender<Vec<u8>>,
    size: watch::Sender<TerminalSize>,
    flow: Arc<Flow>,
    connected: Arc<AtomicBool>,
    stop: DropGuard,
}

/// Output of a terminal. Ends (`None`) after `Exit`, a final disconnection or closing. Dropping it
/// also ends the shell.
pub struct TerminalReceiver {
    output: mpsc::Receiver<TerminalOutput>,
}

impl TerminalReceiver {
    pub async fn recv(&mut self) -> Option<TerminalOutput> {
        self.output.recv().await
    }
}

impl TerminalSession {
    /// Sends what was typed. Does not depend on the output: Ctrl+C goes through even with the
    /// reading paused. Fails during a reconnection, so that nothing typed blindly runs later.
    pub async fn write(&self, data: &[u8]) -> Result<()> {
        let closed = || Error::new(ErrorCode::Network, "the terminal is not connected");
        if !self.connected.load(Ordering::Acquire) {
            return Err(closed());
        }
        if data.is_empty() {
            return Ok(());
        }
        self.input.send(data.to_vec()).await.map_err(|_| closed())
    }

    /// Only the last size matters, and it also applies to the shell reopened after a drop.
    pub fn resize(&self, size: TerminalSize) {
        self.size.send_replace(clamp(size));
    }

    /// Acknowledges bytes already drawn.
    pub fn ack(&self, bytes: usize) {
        self.flow.ack(bytes);
    }

    pub fn unacked(&self) -> usize {
        self.flow.unacked.load(Ordering::Acquire)
    }

    pub fn close(self) {
        drop(self.stop);
    }
}

fn clamp(size: TerminalSize) -> TerminalSize {
    TerminalSize {
        cols: size.cols.max(1),
        rows: size.rows.max(1),
    }
}

/// Core side of a `TerminalSession`.
struct Backend {
    input: mpsc::Receiver<Vec<u8>>,
    size: watch::Receiver<TerminalSize>,
    output: Output,
    connected: Arc<AtomicBool>,
    stop: CancellationToken,
}

fn create(size: TerminalSize, flow: FlowOptions) -> (TerminalSession, TerminalReceiver, Backend) {
    let (input_tx, input) = mpsc::channel(64);
    let (output_tx, output) = mpsc::channel(16);
    let (size_tx, size) = watch::channel(clamp(size));
    let flow = Arc::new(Flow {
        options: flow,
        unacked: AtomicUsize::new(0),
        acked: Notify::new(),
    });
    let connected = Arc::new(AtomicBool::new(true));
    let stop = CancellationToken::new();
    (
        TerminalSession {
            input: input_tx,
            size: size_tx,
            flow: flow.clone(),
            connected: connected.clone(),
            stop: stop.clone().drop_guard(),
        },
        TerminalReceiver { output },
        Backend {
            input,
            size,
            output: Output {
                tx: output_tx,
                flow,
            },
            connected,
            stop,
        },
    )
}

/// Whoever received the output is gone.
struct Gone;

struct Output {
    tx: mpsc::Sender<TerminalOutput>,
    flow: Arc<Flow>,
}

trait Source {
    /// Next piece of output; `None` at the end. Must be cancellable without losing data.
    fn next(&mut self) -> impl Future<Output = Option<Bytes>> + Send;
}

/// Source of a terminal that is not reopened. Knows why it ended.
trait Finite: Source {
    fn end(self) -> TerminalEvent;
}

/// Event for a connection that failed; `None` is a normal end.
fn ending(error: Option<std::io::Error>) -> TerminalEvent {
    match error {
        None => TerminalEvent::Exit { code: None },
        Some(e) => TerminalEvent::Connection {
            state: ConnectionState::Disconnected {
                reason: Some(Error::from(e).message),
            },
        },
    }
}

/// Carries a terminal until either side ends it. `feed` writes and never ends: a failure there always
/// comes with the end of the reading, which is what decides.
async fn run_once(
    stop: CancellationToken,
    connected: Arc<AtomicBool>,
    output: Output,
    mut source: impl Finite,
    feed: impl Future<Output = ()>,
) {
    let finished = tokio::select! {
        () = stop.cancelled() => false,
        () = output.tx.closed() => false,
        r = output.pump(&mut source) => r.is_ok(),
        () = feed => false,
    };
    connected.store(false, Ordering::Release);
    if finished {
        let _ = output.event(source.end()).await;
    }
}

impl Output {
    async fn event(&self, event: TerminalEvent) -> Result<(), Gone> {
        self.tx
            .send(TerminalOutput::Event(event))
            .await
            .map_err(|_| Gone)
    }

    async fn emit(&self, data: Vec<u8>) -> Result<(), Gone> {
        self.flow.ready().await;
        self.flow.unacked.fetch_add(data.len(), Ordering::AcqRel);
        self.tx
            .send(TerminalOutput::Data(data))
            .await
            .map_err(|_| Gone)
    }

    /// Carries the output from the source to the receiver until it ends. Only reads when there is
    /// credit.
    async fn pump(&self, source: &mut impl Source) -> Result<(), Gone> {
        let max = self.flow.options.max_batch.max(1);
        let delay = self.flow.options.batch_delay;
        let mut buf = BytesMut::new();
        let mut last: Option<Instant> = None;
        loop {
            while buf.len() >= max {
                self.emit(buf.split_to(max).to_vec()).await?;
                last = Some(Instant::now());
            }
            if buf.is_empty() {
                self.flow.ready().await;
                match source.next().await {
                    Some(chunk) => buf.extend_from_slice(&chunk),
                    None => return Ok(()),
                }
                continue;
            }
            let more = match last.map(|l| l + delay).filter(|d| *d > Instant::now()) {
                Some(deadline) => tokio::select! {
                    chunk = source.next() => Some(chunk),
                    () = tokio::time::sleep_until(deadline) => None,
                },
                None => None,
            };
            match more {
                Some(Some(chunk)) => buf.extend_from_slice(&chunk),
                end => {
                    self.emit(std::mem::take(&mut buf).to_vec()).await?;
                    last = Some(Instant::now());
                    if end.is_some() {
                        return Ok(());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Chunks(mpsc::UnboundedReceiver<Bytes>);
    impl Source for Chunks {
        async fn next(&mut self) -> Option<Bytes> {
            self.0.recv().await
        }
    }

    fn setup(
        flow: FlowOptions,
    ) -> (
        TerminalSession,
        TerminalReceiver,
        mpsc::UnboundedSender<Bytes>,
    ) {
        let (session, receiver, backend) = create(TerminalSize { cols: 0, rows: 0 }, flow);
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let _ = backend.output.pump(&mut Chunks(rx)).await;
        });
        (session, receiver, tx)
    }

    async fn data(rx: &mut TerminalReceiver) -> Option<Vec<u8>> {
        match tokio::time::timeout(Duration::from_millis(200), rx.recv()).await {
            Ok(Some(TerminalOutput::Data(d))) => Some(d),
            _ => None,
        }
    }

    #[tokio::test]
    async fn stops_at_the_limit_and_resumes_on_ack() {
        let (session, mut rx, tx) = setup(FlowOptions {
            max_unacked: 100,
            max_batch: 40,
            batch_delay: Duration::from_millis(1),
        });
        let sent: Vec<u8> = (0..=255).cycle().take(1000).collect();
        for chunk in sent.chunks(7) {
            tx.send(Bytes::copy_from_slice(chunk)).unwrap();
        }
        drop(tx);
        let mut got = Vec::new();
        while let Some(d) = data(&mut rx).await {
            assert!(d.len() <= 40);
            got.extend(d);
        }
        assert!((100..140).contains(&got.len()), "stopped at {}", got.len());
        assert_eq!(session.unacked(), got.len());
        session.ack(got.len());
        while let Some(d) = data(&mut rx).await {
            session.ack(d.len());
            got.extend(d);
        }
        assert_eq!(got, sent);
        // Acknowledging too much does not overflow the counter.
        session.ack(usize::MAX);
        assert_eq!(session.unacked(), 0);
    }

    #[tokio::test]
    async fn first_chunk_is_immediate_and_the_rest_is_batched() {
        let (_session, mut rx, tx) = setup(FlowOptions {
            batch_delay: Duration::from_millis(80),
            ..FlowOptions::default()
        });
        let start = Instant::now();
        tx.send(Bytes::from_static(b"a")).unwrap();
        assert_eq!(data(&mut rx).await.unwrap(), b"a");
        assert!(start.elapsed() < Duration::from_millis(60));
        tx.send(Bytes::from_static(b"b")).unwrap();
        tx.send(Bytes::from_static(b"c")).unwrap();
        assert_eq!(data(&mut rx).await.unwrap(), b"bc");
        assert!(start.elapsed() >= Duration::from_millis(75));
    }
}
