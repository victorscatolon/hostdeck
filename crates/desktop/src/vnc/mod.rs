//! VNC client: the RFB protocol from 3.3 to 3.8 (RFC 6143), without encryption of its own.
//!
//! The server only sends a picture after being asked, so there is never more than one on its way: the
//! next one is asked for once the last one is on the screen.
mod auth;
mod decode;
mod input;
#[cfg(test)]
mod tests;

use crate::session::{Backend, Command, Output, Start, start};
use crate::{DesktopOutput, DesktopReceiver, DesktopSession, DesktopTarget, Rect, Screen, wire};
use decode::{Decoder, incomplete};
use input::Input;
use portopus_core::desktop::DesktopEvent;
use portopus_core::ssh::{BoxStream, SshDelegate};
use portopus_core::{Error, ErrorCode, Result};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::io::{BufReader, split};
use tokio::sync::{Notify, mpsc};
use tokio::time::timeout;

/// For each step of the login; the time the user takes to answer does not count.
const STEP: Duration = Duration::from_secs(15);
/// The first picture is a whole screen, and the link may be slow.
const FIRST_PICTURE: Duration = Duration::from_secs(60);
const MAX_NAME: usize = 64 * 1024;
const MAX_CLIPBOARD: usize = 1024 * 1024;
const MAX_CURSOR: u16 = 1024;
/// Messages kept from before the session starts.
const MAX_EARLY: usize = 16;

const COPY_RECT: i32 = 1;
const RAW: i32 = 0;
const TIGHT: i32 = 7;
const ZRLE: i32 = 16;
const DESKTOP_SIZE: i32 = -223;
const LAST_RECT: i32 = -224;
const CURSOR: i32 = -239;
const EXTENDED_DESKTOP_SIZE: i32 = -308;
/// In order of preference. Without a quality level in the list, Tight does not lose colours.
const ENCODINGS: [i32; 8] = [
    TIGHT,
    ZRLE,
    COPY_RECT,
    RAW,
    CURSOR,
    EXTENDED_DESKTOP_SIZE,
    DESKTOP_SIZE,
    LAST_RECT,
];
/// 32 bits per pixel, 24 of colour, little-endian, in the order the UI draws: red, green, blue.
const PIXEL_FORMAT: [u8; 16] = [32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0];

pub(crate) async fn open(
    stream: BoxStream,
    target: DesktopTarget,
    delegate: Arc<dyn SshDelegate>,
) -> Result<(DesktopSession, DesktopReceiver)> {
    let (read, mut write) = split(stream);
    let mut read = BufReader::with_capacity(64 * 1024, read);
    auth::login(&mut read, &mut write, &target, &*delegate).await?;
    let (size, name) = limited(STEP, initialise(&mut read, &mut write)).await?;

    let link = Arc::new(Link::new(size));
    let mut early = Canvas::Early(Screen::new(size.0, size.1)?, Vec::new());
    let mut reader = Reader {
        input: read,
        decoder: Decoder::default(),
        link: link.clone(),
        clipboard: target.clipboard,
    };
    limited(STEP, async {
        let mut hello = vec![0, 0, 0, 0];
        hello.extend(PIXEL_FORMAT);
        hello.extend([2, 0]);
        hello.extend((ENCODINGS.len() as u16).to_be_bytes());
        hello.extend(ENCODINGS.iter().flat_map(|e| e.to_be_bytes()));
        link.request(&mut hello);
        write.write_all(&hello).await.map_err(lost)?;
        write.flush().await.map_err(lost)
    })
    .await?;
    // The first answer says whether the server can change the size. One that is late to draw is
    // still worth showing.
    while let Ok(ready) = timeout(STEP, reader.input.fill_buf()).await {
        ready.map_err(lost)?;
        match limited(FIRST_PICTURE, reader.message(&mut early)).await? {
            Message::Picture => break,
            Message::Other => {}
            Message::End => return Err(closed()),
        }
    }
    let Canvas::Early(screen, messages) = early else {
        return Err(Error::internal("the session started twice"));
    };
    let (width, height) = screen.size();
    let connected = DesktopEvent::Connected {
        width,
        height,
        name,
        insecure: !target.tunnelled,
        can_resize: link.state().layout.is_some(),
    };
    let begin = Start {
        screen,
        view_only: target.view_only,
        clipboard: target.clipboard,
        connected,
    };
    Ok(start(begin, move |backend| {
        run(backend, reader, write, messages)
    }))
}

async fn run(
    backend: Backend,
    mut reader: Reader<impl AsyncBufRead + Unpin>,
    write: impl AsyncWrite + Unpin,
    early: Vec<DesktopOutput>,
) -> Result<()> {
    let link = reader.link.clone();
    for message in early {
        match message {
            DesktopOutput::Bytes(b) => backend.output.bytes(b),
            DesktopOutput::Event(e) => backend.output.event(e).await,
        }
    }
    let mut canvas = Canvas::Live(backend.output);
    let reading = async {
        while !matches!(reader.message(&mut canvas).await?, Message::End) {}
        Ok(())
    };
    let mut reading = std::pin::pin!(reading);
    let failed = tokio::select! {
        r = &mut reading => return r,
        r = send(write, backend.commands, &link) => match r {
            Ok(()) => return Ok(()),
            Err(e) => e,
        },
    };
    // A server that is leaving refuses what we send before we read its last words.
    timeout(Duration::from_secs(1), reading)
        .await
        .unwrap_or(Err(failed))
}

/// ClientInit, sharing the screen with whoever is already connected, and ServerInit.
async fn initialise(
    read: &mut (impl AsyncBufRead + Unpin),
    write: &mut (impl AsyncWrite + Unpin),
) -> Result<((u16, u16), String)> {
    write.write_all(&[1]).await.map_err(lost)?;
    write.flush().await.map_err(lost)?;
    let width = read.read_u16().await.map_err(lost)?;
    let height = read.read_u16().await.map_err(lost)?;
    read.read_exact(&mut [0; 16]).await.map_err(lost)?;
    let length = read.read_u32().await.map_err(lost)? as usize;
    if length > MAX_NAME {
        return Err(Error::invalid("the server sent a name that is too long"));
    }
    let mut name = vec![0; length];
    read.read_exact(&mut name).await.map_err(lost)?;
    Ok(((width, height), printable(&name)))
}

/// Text of the server for the user to read.
fn printable(text: &[u8]) -> String {
    String::from_utf8_lossy(text)
        .chars()
        .filter(|c| !c.is_control())
        .take(256)
        .collect()
}

async fn limited<T>(limit: Duration, work: impl Future<Output = Result<T>>) -> Result<T> {
    timeout(limit, work).await.unwrap_or_else(|_| {
        Err(Error::new(
            ErrorCode::Timeout,
            "the VNC server took too long to answer",
        ))
    })
}

fn closed() -> Error {
    Error::new(ErrorCode::Network, "the VNC server closed the connection")
}

/// Every failure of the stream is one of the network, whatever the system calls it.
fn lost(e: std::io::Error) -> Error {
    if e.kind() == std::io::ErrorKind::UnexpectedEof {
        return closed();
    }
    Error::new(ErrorCode::Network, e.to_string())
}

struct State {
    size: (u16, u16),
    /// Id and flags of the first monitor. Known when the server lets us change the size.
    layout: Option<[u8; 8]>,
    /// The next request is for the whole screen.
    whole: bool,
}

/// What reading and writing share.
struct Link {
    state: Mutex<State>,
    /// Time to ask for the next picture. It holds one permit, so a server that sends without being
    /// asked does not pile up requests.
    next: Notify,
}

impl Link {
    fn new(size: (u16, u16)) -> Self {
        Self {
            state: Mutex::new(State {
                size,
                layout: None,
                whole: true,
            }),
            next: Notify::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn request(&self, out: &mut Vec<u8>) {
        let mut state = self.state();
        let incremental = !std::mem::take(&mut state.whole);
        out.extend([3, u8::from(incremental), 0, 0, 0, 0]);
        out.extend(state.size.0.to_be_bytes());
        out.extend(state.size.1.to_be_bytes());
    }

    fn resize(&self, out: &mut Vec<u8>, width: u16, height: u16) {
        let state = self.state();
        let Some(layout) = state.layout else { return };
        if state.size == (width, height) {
            return;
        }
        let size = [width.to_be_bytes(), height.to_be_bytes()].concat();
        out.extend([251, 0]);
        out.extend(&size);
        // A single monitor that covers everything.
        out.extend([1, 0]);
        out.extend(&layout[..4]);
        out.extend([0; 4]);
        out.extend(&size);
        out.extend(&layout[4..]);
    }
}

async fn send(
    mut write: impl AsyncWrite + Unpin,
    mut commands: mpsc::Receiver<Command>,
    link: &Link,
) -> Result<()> {
    let mut input = Input::default();
    let mut out = Vec::new();
    loop {
        out.clear();
        tokio::select! {
            () = link.next.notified() => link.request(&mut out),
            command = commands.recv() => {
                let Some(command) = command else { return Ok(()) };
                encode(command, &mut input, link, &mut out);
                while out.len() < 16 * 1024
                    && let Ok(command) = commands.try_recv()
                {
                    encode(command, &mut input, link, &mut out);
                }
            }
        }
        write.write_all(&out).await.map_err(lost)?;
        write.flush().await.map_err(lost)?;
    }
}

fn encode(command: Command, input: &mut Input, link: &Link, out: &mut Vec<u8>) {
    match command {
        Command::Input(event) => {
            let size = link.state().size;
            input.encode(event, size, out);
        }
        Command::Resize { width, height } => link.resize(out, width, height),
        Command::Clipboard(text) => {
            let text = to_latin1(&text);
            let Ok(length) = u32::try_from(text.len()) else {
                return;
            };
            out.extend([6, 0, 0, 0]);
            out.extend(length.to_be_bytes());
            out.extend(text);
        }
    }
}

/// The only text the protocol has. Lines end in `\n`.
fn to_latin1(text: &str) -> Vec<u8> {
    text.replace("\r\n", "\n")
        .chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
        .collect()
}

/// Where the pictures and the events go. The session only starts after the first picture.
enum Canvas {
    Early(Screen, Vec<DesktopOutput>),
    Live(Output),
}

impl Canvas {
    fn draw<T>(&mut self, change: impl FnOnce(&mut Screen) -> T) -> T {
        match self {
            Self::Early(screen, _) => change(screen),
            Self::Live(output) => output.draw(change),
        }
    }
    async fn event(&mut self, event: DesktopEvent) {
        match self {
            Self::Early(_, kept) => keep(kept, DesktopOutput::Event(event)),
            Self::Live(output) => output.event(event).await,
        }
    }
    fn bytes(&mut self, message: Vec<u8>) {
        match self {
            Self::Early(_, kept) => keep(kept, DesktopOutput::Bytes(message)),
            Self::Live(output) => output.bytes(message),
        }
    }
}

fn keep(kept: &mut Vec<DesktopOutput>, message: DesktopOutput) {
    if kept.len() < MAX_EARLY {
        kept.push(message);
    }
}

#[derive(Debug, PartialEq)]
enum Message {
    Picture,
    Other,
    /// The server closed the connection between two messages: that is how a session ends.
    End,
}

struct Reader<R> {
    input: R,
    decoder: Decoder,
    link: Arc<Link>,
    clipboard: bool,
}

impl<R: AsyncBufRead + Unpin> Reader<R> {
    async fn u8(&mut self) -> Result<u8> {
        self.input.read_u8().await.map_err(lost)
    }
    async fn u16(&mut self) -> Result<u16> {
        self.input.read_u16().await.map_err(lost)
    }
    async fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut out = [0; N];
        self.input.read_exact(&mut out).await.map_err(lost)?;
        Ok(out)
    }
    async fn skip(&mut self, mut bytes: usize) -> Result<()> {
        while bytes > 0 {
            let ready = self.input.fill_buf().await.map_err(lost)?.len().min(bytes);
            if ready == 0 {
                return Err(closed());
            }
            self.input.consume(ready);
            bytes -= ready;
        }
        Ok(())
    }

    async fn message(&mut self, canvas: &mut Canvas) -> Result<Message> {
        if self.input.fill_buf().await.map_err(lost)?.is_empty() {
            return Ok(Message::End);
        }
        match self.u8().await? {
            0 => {
                self.picture(canvas).await?;
                self.link.next.notify_one();
                return Ok(Message::Picture);
            }
            // A palette, which our pixel format does not use.
            1 => {
                self.skip(3).await?;
                let colours = self.u16().await?;
                self.skip(usize::from(colours) * 6).await?;
            }
            2 => canvas.event(DesktopEvent::Bell).await,
            3 => self.clipboard(canvas).await?,
            other => {
                return Err(Error::invalid(format!(
                    "the server sent an unknown message ({other})"
                )));
            }
        }
        Ok(Message::Other)
    }

    async fn clipboard(&mut self, canvas: &mut Canvas) -> Result<()> {
        self.skip(3).await?;
        let length = self.input.read_u32().await.map_err(lost)? as usize;
        // Half of a text would be worse than none.
        if !self.clipboard || length > MAX_CLIPBOARD {
            return self.skip(length).await;
        }
        let mut text = vec![0; length];
        self.input.read_exact(&mut text).await.map_err(lost)?;
        let text = text.into_iter().map(char::from).collect();
        canvas.event(DesktopEvent::Clipboard { text }).await;
        Ok(())
    }

    async fn picture(&mut self, canvas: &mut Canvas) -> Result<()> {
        self.skip(1).await?;
        for _ in 0..self.u16().await? {
            let r = Rect::new(
                self.u16().await?,
                self.u16().await?,
                self.u16().await?,
                self.u16().await?,
            );
            let encoding = self.input.read_i32().await.map_err(lost)?;
            match encoding {
                LAST_RECT => break,
                CURSOR => self.cursor(r, canvas).await?,
                DESKTOP_SIZE => self.resized(r.width, r.height, canvas)?,
                EXTENDED_DESKTOP_SIZE => self.layout(r, canvas).await?,
                COPY_RECT => {
                    let (x, y) = (self.u16().await?, self.u16().await?);
                    canvas.draw(|s| s.copy(Rect { x, y, ..r }, r.x, r.y))?;
                }
                RAW | TIGHT | ZRLE => {
                    let (width, height) = self.link.state().size;
                    if u32::from(r.x) + u32::from(r.width) > u32::from(width)
                        || u32::from(r.y) + u32::from(r.height) > u32::from(height)
                    {
                        return Err(Error::invalid("the server drew outside the screen"));
                    }
                    let (decoder, input) = (&mut self.decoder, &mut self.input);
                    match encoding {
                        RAW => decoder.raw(input, r, canvas).await?,
                        TIGHT => decoder.tight(input, r, canvas).await?,
                        _ => decoder.zrle(input, r, canvas).await?,
                    }
                }
                other => {
                    return Err(Error::invalid(format!(
                        "the server used an encoding we did not ask for ({other})"
                    )));
                }
            }
        }
        Ok(())
    }

    fn resized(&mut self, width: u16, height: u16, canvas: &mut Canvas) -> Result<()> {
        if canvas.draw(|s| s.size()) == (width, height) {
            return Ok(());
        }
        canvas.draw(|s| s.resize(width, height))?;
        let mut state = self.link.state();
        state.size = (width, height);
        state.whole = true;
        Ok(())
    }

    /// The new size comes in the rectangle; `x` says who asked and `y` whether it was refused.
    async fn layout(&mut self, r: Rect, canvas: &mut Canvas) -> Result<()> {
        let screens = self.u8().await?;
        self.skip(3).await?;
        for i in 0..screens {
            let screen: [u8; 16] = self.array().await?;
            if i == 0 {
                let [a, b, c, d, .., e, f, g, h] = screen;
                self.link.state().layout = Some([a, b, c, d, e, f, g, h]);
            }
        }
        if r.x == 1 && r.y != 0 {
            tracing::debug!(reason = r.y, "the VNC server refused the new size");
            return Ok(());
        }
        self.resized(r.width, r.height, canvas)
    }

    async fn cursor(&mut self, r: Rect, canvas: &mut Canvas) -> Result<()> {
        if r.width > MAX_CURSOR || r.height > MAX_CURSOR {
            return Err(Error::invalid("the server sent a cursor that is too large"));
        }
        let (width, height) = (usize::from(r.width), usize::from(r.height));
        let mut pixels = vec![0; width * height * 4];
        self.input.read_exact(&mut pixels).await.map_err(lost)?;
        let line = width.div_ceil(8);
        let mut mask = vec![0; line * height];
        self.input.read_exact(&mut mask).await.map_err(lost)?;
        for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % width, i / width);
            let visible = mask.get(y * line + x / 8).ok_or_else(incomplete)? & (0x80 >> (x % 8));
            p[3] = if visible == 0 { 0 } else { 255 };
        }
        canvas.bytes(wire::cursor(r.x, r.y, r.width, r.height, &pixels));
        Ok(())
    }
}
