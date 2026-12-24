//! Reading and writing files, always sequentially: that is what the protocol allows.
use super::conn::{REPLY_TIMEOUT, Stream};
use super::{FtpClient, Lease, Use, ambiguous, split, timed_out};
use crate::endpoint::{Attrs, Meta, exists_error};
use crate::names;
use crate::sftp::lock;
use hostdeck_core::files::FileKind;
use hostdeck_core::{Error, ErrorCode, Result};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

const CHUNK: usize = 256 * 1024;
/// Wait for the outcome of something that already finished or failed.
const SHORT: Duration = Duration::from_secs(10);

fn lost(e: &io::Error) -> Error {
    Error::new(ErrorCode::Network, format!("data connection lost: {e}"))
}

/// Appends to `out` whatever arrives; 0 at the end. Many servers close TLS without notice: what
/// tells whether the transfer was complete is the reply on the control connection.
pub async fn receive(stream: &mut Stream, out: &mut Vec<u8>) -> Result<usize> {
    if out.capacity() - out.len() < 16 * 1024 {
        out.reserve(64 * 1024);
    }
    match timeout(REPLY_TIMEOUT, stream.read_buf(out)).await {
        Ok(Ok(n)) => Ok(n),
        Ok(Err(e)) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(0),
        Ok(Err(e)) => Err(lost(&e)),
        Err(_) => Err(timed_out()),
    }
}

/// File open for reading. The connection is only taken on the first request.
pub(crate) struct Download {
    client: Arc<FtpClient>,
    path: String,
    state: tokio::sync::Mutex<State>,
}

#[derive(Default)]
struct State {
    running: Option<Running>,
    /// Where the file ended, if that has been reached.
    end: Option<u64>,
}

struct Running {
    // Before the connection, so that the data channel closes first.
    stream: Stream,
    lease: Lease,
    at: u64,
}

impl Running {
    /// Once read up to the expected size, only the server's confirmation of the end is missing, and
    /// the connection can serve the next file. If there is content left, closing it is simpler.
    async fn release(self) {
        let Self {
            mut stream,
            mut lease,
            ..
        } = self;
        let mut rest = Vec::with_capacity(16 * 1024);
        if let Ok(Ok(0)) = timeout(SHORT, receive(&mut stream, &mut rest)).await {
            drop(stream);
            let _ = timeout(SHORT, lease.reply()).await;
        }
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        if let Some(running) = self.state.get_mut().running.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(running.release());
        }
    }
}

impl Download {
    pub fn new(client: Arc<FtpClient>, path: &str) -> Self {
        Self {
            client,
            path: path.to_owned(),
            state: tokio::sync::Mutex::default(),
        }
    }

    pub const fn chunk(&self) -> usize {
        CHUNK
    }

    /// Queries the server again; ends the read in progress.
    pub async fn meta(&self) -> Result<Meta> {
        let old = std::mem::take(&mut *self.state.lock().await);
        if let Some(running) = old.running {
            running.release().await;
        }
        self.client.stat(&self.path).await
    }

    async fn start(&self, offset: u64) -> Result<Running> {
        let mut lease = self.client.checkout(Use::Read).await?;
        let skip = !self.client.has("REST STREAM");
        let from = if skip { 0 } else { offset };
        let name = names::encode(&self.path);
        let stream = match lease.data("RETR", Some(&name), from, &self.path).await {
            Ok(stream) => stream,
            Err(e) => {
                drop(lease);
                return Err(self.client.explain(e, &self.path).await);
            }
        };
        let mut running = Running {
            stream,
            lease,
            at: from,
        };
        // Server that cannot restart midway: go again through what was already read.
        let mut skipped = Vec::new();
        while running.at < offset {
            skipped.clear();
            let left = usize::try_from(offset - running.at).unwrap_or(usize::MAX);
            let got = read_up_to(&mut running.stream, &mut skipped, left.min(CHUNK)).await?;
            if got == 0 {
                break;
            }
            running.at += got as u64;
        }
        Ok(running)
    }

    /// Reads `len` bytes; fewer only at the end of the file.
    pub async fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>> {
        let mut state = self.state.lock().await;
        if state.end.is_some_and(|end| offset >= end) {
            return Ok(Vec::new());
        }
        // Taken out during use: if this read is cancelled, the connection is closed.
        let current = state.running.take().filter(|r| r.at == offset);
        let mut running = match current {
            Some(running) => running,
            None => self.start(offset).await?,
        };
        if running.at != offset {
            return Ok(Vec::new());
        }
        let mut data = Vec::with_capacity(len);
        while data.len() < len {
            let left = len - data.len();
            if read_up_to(&mut running.stream, &mut data, left).await? == 0 {
                let Running {
                    stream, mut lease, ..
                } = running;
                drop(stream);
                let reply = lease.reply().await?;
                if !reply.ok() {
                    return Err(reply.error(&self.path));
                }
                state.end = Some(offset + data.len() as u64);
                return Ok(data);
            }
        }
        running.at += len as u64;
        state.running = Some(running);
        Ok(data)
    }
}

async fn read_up_to(stream: &mut Stream, out: &mut Vec<u8>, max: usize) -> Result<usize> {
    let start = out.len();
    out.resize(start + max, 0);
    let read = timeout(REPLY_TIMEOUT, stream.read(&mut out[start..])).await;
    let read = match read {
        Ok(Ok(n)) => Ok(n),
        Ok(Err(e)) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(0),
        Ok(Err(e)) => Err(lost(&e)),
        Err(_) => Err(timed_out()),
    };
    out.truncate(start + *read.as_ref().unwrap_or(&0));
    read
}

enum Message {
    Data(u64, Vec<u8>, oneshot::Sender<Result<()>>),
    Finish(Attrs, oneshot::Sender<Result<()>>),
}

/// File being written. Dropping it without `finish` aborts the upload.
pub(crate) struct Upload {
    messages: mpsc::UnboundedSender<Message>,
    end: Mutex<u64>,
}

struct Sending {
    stream: Stream,
    lease: Lease,
    at: u64,
}

struct Sender {
    client: Arc<FtpClient>,
    path: String,
    sending: Option<Sending>,
}

impl Upload {
    /// Opens the file right away, empty, so that a refusal shows up here.
    pub async fn create(client: &Arc<FtpClient>, path: &str, new: bool) -> Result<Self> {
        if new && client.probe(path).await?.is_some() {
            return Err(exists_error(path));
        }
        let mut sender = Sender {
            client: client.clone(),
            path: path.to_owned(),
            sending: None,
        };
        sender.open(0).await?;
        Ok(Self::run(sender))
    }

    /// Continues an existing file from wherever the first write comes.
    pub fn resume(client: &Arc<FtpClient>, path: &str) -> Self {
        Self::run(Sender {
            client: client.clone(),
            path: path.to_owned(),
            sending: None,
        })
    }

    fn run(mut sender: Sender) -> Self {
        // The queue size is bounded by the copier, which waits for the acknowledgements.
        let (messages, mut inbox) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut failed: Option<Error> = None;
            while let Some(message) = inbox.recv().await {
                let (done, reply) = match (message, &failed) {
                    (Message::Data(.., reply) | Message::Finish(_, reply), Some(e)) => {
                        (Err(e.clone()), reply)
                    }
                    (Message::Data(offset, data, reply), None) => {
                        (sender.write(offset, &data).await, reply)
                    }
                    (Message::Finish(attrs, reply), None) => (sender.finish(attrs).await, reply),
                };
                if let Err(e) = &done {
                    sender.sending = None;
                    failed = Some(e.clone());
                }
                let _ = reply.send(done);
            }
        });
        Self {
            messages,
            end: Mutex::new(0),
        }
    }

    pub const fn chunk(&self) -> usize {
        CHUNK
    }

    fn send(
        &self,
        message: impl FnOnce(oneshot::Sender<Result<()>>) -> Message,
    ) -> impl Future<Output = Result<()>> + Send + 'static {
        let (reply, answer) = oneshot::channel();
        // With no receiver, `answer` fails just below.
        let _ = self.messages.send(message(reply));
        async move {
            let stopped = |_| Error::internal("upload task stopped");
            answer.await.map_err(stopped)?
        }
    }

    pub fn write(
        &self,
        offset: u64,
        data: Vec<u8>,
    ) -> impl Future<Output = Result<()>> + Send + 'static {
        *lock(&self.end) = offset + data.len() as u64;
        self.send(move |reply| Message::Data(offset, data, reply))
    }

    /// How far it was written; `finish` checks with the server.
    pub fn meta(&self) -> Meta {
        Meta {
            kind: FileKind::File,
            size: *lock(&self.end),
            modified: None,
            mode: None,
            owner: None,
        }
    }

    pub async fn finish(self, attrs: Attrs) -> Result<()> {
        self.send(move |reply| Message::Finish(attrs, reply)).await
    }
}

impl Sender {
    async fn open(&mut self, offset: u64) -> Result<&mut Sending> {
        let mut lease = self.client.checkout(Use::Write).await?;
        let name = names::encode(&self.path);
        let stream = match lease.data("STOR", Some(&name), offset, &self.path).await {
            Ok(stream) => stream,
            Err(e) => {
                drop(lease);
                return Err(self.refused(e, offset).await);
            }
        };
        Ok(self.sending.insert(Sending {
            stream,
            lease,
            at: offset,
        }))
    }

    async fn refused(&mut self, e: Error, offset: u64) -> Error {
        if matches!(e.code, ErrorCode::Network | ErrorCode::Timeout) {
            return e;
        }
        if offset > 0 {
            // Does not accept continuing uploads. As a network failure, the queue retries from the
            // start.
            self.client
                .no_resume
                .store(true, std::sync::atomic::Ordering::Relaxed);
            return Error {
                code: ErrorCode::Network,
                ..e
            };
        }
        if !ambiguous(&e) && e.code != ErrorCode::PermissionDenied {
            return e;
        }
        let dir = split(&self.path).0;
        let code = match self.client.probe(&dir).await {
            Ok(None) => ErrorCode::NotFound,
            Ok(Some(_)) if e.message.starts_with("55") => ErrorCode::PermissionDenied,
            _ => return e,
        };
        Error { code, ..e }
    }

    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<()> {
        if self.sending.is_none() {
            self.open(offset).await?;
        }
        let Some(sending) = self.sending.as_mut().filter(|s| s.at == offset) else {
            return Err(Error::internal("FTP upload out of order"));
        };
        match timeout(REPLY_TIMEOUT, sending.stream.write_all(data)).await {
            Ok(Ok(())) => {
                sending.at += data.len() as u64;
                Ok(())
            }
            Ok(Err(e)) => Err(self.reason(lost(&e)).await),
            Err(_) => Err(timed_out()),
        }
    }

    /// The server cut the data: the reason (disk full, quota) comes on the control connection.
    async fn reason(&mut self, e: Error) -> Error {
        let Some(Sending { mut lease, .. }) = self.sending.take() else {
            return e;
        };
        match timeout(SHORT, lease.reply()).await {
            Ok(Ok(reply)) if reply.code >= 400 => reply.error(&self.path),
            _ => e,
        }
    }

    async fn finish(&mut self, attrs: Attrs) -> Result<()> {
        if self.sending.is_none() {
            self.open(0).await?;
        }
        let Some(sending) = self.sending.as_mut() else {
            return Err(Error::internal("FTP upload not open"));
        };
        let closed = async {
            sending.stream.flush().await?;
            sending.stream.shutdown().await
        };
        match timeout(REPLY_TIMEOUT, closed).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(self.reason(lost(&e)).await),
            Err(_) => return Err(timed_out()),
        }
        let Some(Sending {
            stream,
            mut lease,
            at,
        }) = self.sending.take()
        else {
            return Ok(());
        };
        // Waits for the server to close its side: closing earlier can drop the end of the upload.
        let mut stream = stream;
        let mut rest = Vec::new();
        let _ = timeout(SHORT, receive(&mut stream, &mut rest)).await;
        drop(stream);
        let reply = lease.reply().await?;
        if !reply.ok() {
            return Err(reply.error(&self.path));
        }
        let name = names::encode(&self.path);
        let size = lease.command("SIZE", Some(&name)).await?;
        if size.code == 213 && size.text.trim().parse() != Ok(at) {
            return Err(Error::new(
                ErrorCode::Io,
                format!("server stored {} bytes, expected {at}", size.text.trim()),
            ));
        }
        // Each on its own: the refusal of one neither prevents the other nor invalidates the
        // content.
        for attrs in [
            Attrs {
                mode: attrs.mode,
                ..Attrs::default()
            },
            Attrs {
                modified: attrs.modified,
                ..Attrs::default()
            },
        ] {
            match self.client.apply(&mut lease, &self.path, attrs).await {
                Err(e) if matches!(e.code, ErrorCode::Network | ErrorCode::Timeout) => {
                    return Err(e);
                }
                Err(e) => tracing::warn!(code = ?e.code, "server refused file attributes"),
                Ok(()) => {}
            }
        }
        Ok(())
    }
}
