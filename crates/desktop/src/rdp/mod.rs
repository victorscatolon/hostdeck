//! RDP: the connection with IronRDP and the session loop. The certificate is judged in `tls` before
//! any credential leaves this computer.
mod channels;
mod connect;
mod error;
mod input;
mod layout;
mod tls;

use crate::session::{Backend, Command, Output, Start, start};
use crate::{DesktopReceiver, DesktopSession, DesktopTarget, Rect, Screen, wire};
use channels::{Clipboard, MAX_TEXT};
use connect::{connect, fit, read_by_hint, read_pdu, redirected, step};
use hostdeck_core::desktop::DesktopEvent;
use hostdeck_core::ssh::{BoxStream, SshDelegate};
use hostdeck_core::{Error, Result};
use input::Input;
use ironrdp::cliprdr::pdu::{ClipboardFormat, ClipboardFormatId, OwnedFormatDataResponse};
use ironrdp::cliprdr::{Client, CliprdrClient, CliprdrSvcMessages};
use ironrdp::connector::connection_activation::{
    ConnectionActivationFactory, ConnectionActivationState,
};
use ironrdp::connector::{ConnectionResult, DesktopSize, Sequence};
use ironrdp::core::WriteBuf;
use ironrdp::graphics::image_processing::PixelFormat;
use ironrdp::graphics::pointer::DecodedPointer;
use ironrdp::pdu::geometry::InclusiveRectangle;
use ironrdp::pdu::rdp::capability_sets::InputFlags;
use ironrdp::pdu::rdp::server_error_info::ErrorInfo;
use ironrdp::pdu::{Action, PduResult};
use ironrdp::session::image::DecodedImage;
use ironrdp::session::{
    ActiveStage, ActiveStageBuilder, ActiveStageOutput, SessionError, encode_fastpath_input,
};
use ironrdp_tokio::MovableTokioFramed;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout_at};
use tokio_rustls::client::TlsStream;
use tokio_util::task::AbortOnDropHandle;

/// How long the server has, after the login, to say whether it can change the resolution.
const SETTLE: Duration = Duration::from_millis(1500);
/// Largest message of a virtual channel, which is buffered whole. A 4K picture fits.
const MAX_CHANNEL_MESSAGE: usize = 64 * 1024 * 1024;

type Tls = TlsStream<BoxStream>;
type Reader = MovableTokioFramed<ReadHalf<Tls>>;

pub(crate) async fn open(
    stream: BoxStream,
    target: DesktopTarget,
    delegate: Arc<dyn SshDelegate>,
) -> Result<(DesktopSession, DesktopReceiver)> {
    let (sound_tx, sound) = mpsc::unbounded_channel();
    let (result, reader, writer) = connect(stream, &target, &*delegate, sound_tx).await?;
    let mut session = Session::new(result, reader, writer, sound)?;
    let can_resize = session.settle().await?;

    let Out::Early { screen, messages } = std::mem::replace(&mut session.out, Out::Gone) else {
        return Err(Error::internal("the RDP session started twice"));
    };
    let (width, height) = screen.size();
    let begin = Start {
        screen,
        view_only: target.view_only,
        clipboard: target.clipboard,
        connected: DesktopEvent::Connected {
            width,
            height,
            name: String::new(),
            insecure: false,
            can_resize,
        },
    };
    Ok(start(begin, |backend| async move {
        for message in messages {
            backend.output.bytes(message);
        }
        session.run(backend).await
    }))
}

/// Where the pictures go. Before the UI is told of the connection they are drawn on a loose screen.
enum Out {
    Early {
        screen: Screen,
        messages: Vec<Vec<u8>>,
    },
    Live(Output),
    Gone,
}

impl Out {
    fn draw(&mut self, change: impl FnOnce(&mut Screen) -> Result<()>) -> Result<()> {
        match self {
            Self::Early { screen, .. } => change(screen),
            Self::Live(output) => output.draw(change),
            Self::Gone => Ok(()),
        }
    }
    /// Sound or cursor.
    fn bytes(&mut self, message: Vec<u8>) {
        match self {
            // The last cursor is enough, and an old sound is worth nothing.
            Self::Early { messages, .. } => *messages = vec![message],
            Self::Live(output) => output.bytes(message),
            Self::Gone => {}
        }
    }
    async fn event(&mut self, event: DesktopEvent) {
        if let Self::Live(output) = self {
            output.event(event).await;
        }
    }
}

struct Session {
    reader: Reader,
    /// Goes to a task of its own: if both sides wrote without reading, they would wait forever.
    writer: mpsc::Sender<Vec<u8>>,
    _writing: AbortOnDropHandle<()>,
    stage: ActiveStage,
    /// Makes the sequence that follows a change of resolution.
    activation: ConnectionActivationFactory,
    /// The library decodes over the previous picture, so it keeps a screen of its own.
    image: DecodedImage,
    out: Out,
    /// The server accepts the only format of input that is implemented.
    takes_input: bool,
    input: Input,
    /// Last resolution asked for.
    asked: DesktopSize,
    sound: mpsc::UnboundedReceiver<Vec<u8>>,
    /// Text copied here, with the lines of Windows.
    copied: Option<String>,
    /// Why the server is about to disconnect.
    reason: Option<ErrorInfo>,
}

enum Flow {
    Go,
    End,
}

impl Session {
    fn new(
        result: ConnectionResult,
        reader: Reader,
        mut write: WriteHalf<Tls>,
        sound: mpsc::UnboundedReceiver<Vec<u8>>,
    ) -> Result<Self> {
        let size = result.desktop_size;
        // Also refuses an absurd size, before the library allocates it.
        let screen = Screen::new(size.width, size.height)?;
        let (writer, mut frames) = mpsc::channel::<Vec<u8>>(256);
        let writing = tokio::spawn(async move {
            while let Some(frame) = frames.recv().await {
                if write.write_all(&frame).await.is_err() {
                    return;
                }
                if frames.is_empty() && write.flush().await.is_err() {
                    return;
                }
            }
        });
        let fast = InputFlags::FASTPATH_INPUT | InputFlags::FASTPATH_INPUT_2;
        let takes_input = result.input_flags.intersects(fast);
        if !takes_input {
            tracing::warn!("the RDP server is too old for the keyboard and mouse input");
        }
        Ok(Self {
            reader,
            writer,
            _writing: AbortOnDropHandle::new(writing),
            activation: result.activation_factory,
            image: DecodedImage::new(PixelFormat::RgbA32, size.width, size.height),
            stage: ActiveStageBuilder {
                static_channels: result.static_channels,
                user_channel_id: result.user_channel_id,
                io_channel_id: result.io_channel_id,
                message_channel_id: result.message_channel_id,
                share_id: result.share_id,
                compression_type: result.compression_type,
                enable_server_pointer: result.enable_server_pointer,
                pointer_software_rendering: result.pointer_software_rendering,
            }
            .build(),
            out: Out::Early {
                screen,
                messages: Vec::new(),
            },
            takes_input,
            input: Input::default(),
            asked: size,
            sound,
            copied: None,
            reason: None,
        })
    }

    /// Lets the session begin and tells whether its resolution can change.
    async fn settle(&mut self) -> Result<bool> {
        let limit = Instant::now() + SETTLE;
        while self.stage.display_control_ready() != Some(true) {
            // Only the reading can be interrupted: it keeps what already arrived.
            let Ok(read) = timeout_at(limit, read_pdu(&mut self.reader)).await else {
                return Ok(false);
            };
            let (action, frame) = read.map_err(|e| self.lost(&e))?;
            if let Flow::End = self.frame(action, &frame).await? {
                return Err(error::network("the server ended the session"));
            }
        }
        Ok(true)
    }

    async fn run(mut self, backend: Backend) -> Result<()> {
        self.out = Out::Live(backend.output);
        let mut commands = backend.commands;
        let mut batch = Vec::new();
        loop {
            tokio::select! {
                read = read_pdu(&mut self.reader) => {
                    let (action, frame) = match read {
                        Ok(read) => read,
                        Err(e) => return self.end(Some(&e)),
                    };
                    if let Flow::End = self.frame(action, &frame).await? {
                        return self.end(None);
                    }
                }
                n = commands.recv_many(&mut batch, 64) => {
                    if n == 0 {
                        return Ok(());
                    }
                    self.obey(std::mem::take(&mut batch)).await?;
                }
            }
        }
    }

    fn lost(&mut self, e: &std::io::Error) -> Error {
        let reason = self.reason.take().and_then(error::server);
        reason.unwrap_or_else(|| error::from_io(e))
    }

    /// The reason the server gave wins over how the connection ended.
    fn end(&mut self, e: Option<&std::io::Error>) -> Result<()> {
        match (self.reason.take(), e) {
            (Some(reason), _) => error::server(reason).map_or(Ok(()), Err),
            (None, Some(e)) => Err(error::from_io(e)),
            (None, None) => Ok(()),
        }
    }

    async fn send(&mut self, frame: Vec<u8>) -> Result<()> {
        if frame.is_empty() {
            return Ok(());
        }
        self.writer
            .send(frame)
            .await
            .map_err(|_| error::network("the connection was lost"))
    }

    async fn frame(&mut self, action: Action, frame: &[u8]) -> Result<Flow> {
        let at = self.reader.last_read_at();
        let outputs = self
            .stage
            .process(&mut self.image, action, frame, at)
            .map_err(|e| broken(&e))?;
        if let Some(info) = self.stage.take_server_error_info() {
            self.reason = Some(info);
        }
        self.paint()?;
        for output in outputs {
            match output {
                ActiveStageOutput::ResponseFrame(frame) => self.send(frame).await?,
                ActiveStageOutput::PointerDefault => self.out.bytes(arrow()),
                ActiveStageOutput::PointerHidden => self.out.bytes(wire::cursor(0, 0, 0, 0, &[])),
                ActiveStageOutput::PointerBitmap(p) => self.out.bytes(pointer(&p)),
                ActiveStageOutput::PlaySound(_) => self.out.event(DesktopEvent::Bell).await,
                ActiveStageOutput::DeactivateAll => self.reactivate().await?,
                ActiveStageOutput::ServerRedirection(_) => return Err(redirected()),
                ActiveStageOutput::Terminate(why) => {
                    tracing::debug!(%why, "RDP session ended by the server");
                    return Ok(Flow::End);
                }
                _ => {}
            }
        }
        while let Ok(message) = self.sound.try_recv() {
            self.out.bytes(message);
        }
        self.clipboard().await?;
        Ok(Flow::Go)
    }

    /// Copies what changed to the shared screen.
    fn paint(&mut self) -> Result<()> {
        let regions = self.stage.take_damage_regions();
        let image = &self.image;
        self.out.draw(|screen| {
            let size = (image.width(), image.height());
            // The graphics pipeline changes the size without a new activation.
            if screen.size() != size {
                screen.resize(size.0, size.1)?;
            }
            regions.iter().try_for_each(|r| copy(image, r, screen))
        })
    }

    /// Repeats the end of the connection sequence, which is how the resolution changes.
    async fn activate(&mut self) -> Result<ConnectionActivationState> {
        let mut sequence = self.activation.create();
        let mut buf = WriteBuf::new();
        loop {
            buf.clear();
            let written = if let Some(hint) = sequence.next_pdu_hint() {
                let read = read_by_hint(&mut self.reader, hint).await;
                let pdu = read.map_err(|e| self.lost(&e))?;
                sequence.step(&pdu, self.reader.last_read_at(), &mut buf)
            } else {
                sequence.step_no_input(&mut buf)
            }
            .map_err(|e| error::connector(&e, false))?;
            if written.size().is_some() {
                self.send(buf.filled().to_vec()).await?;
            }
            let state = sequence.connection_activation_state();
            match state {
                ConnectionActivationState::Finalized { .. } => return Ok(state),
                ConnectionActivationState::Redirected { .. } => return Err(redirected()),
                _ => {}
            }
        }
    }

    async fn reactivate(&mut self) -> Result<()> {
        let state = step(self.activate()).await?;
        let ConnectionActivationState::Finalized {
            desktop_size: size,
            share_id,
            static_channel_chunk_size,
            enable_server_pointer,
            pointer_software_rendering,
            ..
        } = state
        else {
            return Ok(());
        };
        self.out
            .draw(|screen| screen.resize(size.width, size.height))?;
        self.image = DecodedImage::new(PixelFormat::RgbA32, size.width, size.height);
        let accepted = self.stage.reactivate(
            self.activation.io_channel_id(),
            self.activation.user_channel_id(),
            share_id,
            enable_server_pointer,
            pointer_software_rendering,
            static_channel_chunk_size,
        );
        if !accepted {
            return Err(error::network("the server sent invalid settings"));
        }
        Ok(())
    }

    async fn obey(&mut self, batch: Vec<Command>) -> Result<()> {
        let size = (self.image.width(), self.image.height());
        let mut events = Vec::new();
        for command in batch {
            match command {
                Command::Input(event) => {
                    if self.takes_input {
                        self.input.apply(event, size, &mut events);
                    }
                }
                Command::Resize { width, height } => self.resize(fit(width, height)).await?,
                Command::Clipboard(text) => self.offer(&text).await?,
            }
        }
        if !events.is_empty() {
            for frame in encode_fastpath_input(&events).map_err(|e| broken(&e))? {
                self.send(frame).await?;
            }
        }
        Ok(())
    }

    async fn resize(&mut self, size: DesktopSize) -> Result<()> {
        if size == self.asked {
            return Ok(());
        }
        let (width, height) = (u32::from(size.width), u32::from(size.height));
        // `None` while the server has not opened the channel.
        if let Some(frame) = self.stage.encode_resize(width, height, None, None) {
            self.asked = size;
            self.send(frame.map_err(|e| broken(&e))?).await?;
        }
        Ok(())
    }

    /// Announces a text copied here. The server asks for it when somebody pastes.
    async fn offer(&mut self, text: &str) -> Result<()> {
        if text.len() > MAX_TEXT {
            return Ok(());
        }
        self.copied = Some(channels::with_crlf(text));
        if self
            .stage
            .get_svc_processor::<CliprdrClient>()
            .is_some_and(CliprdrClient::is_ready)
        {
            self.announce().await?;
        }
        Ok(())
    }

    async fn announce(&mut self) -> Result<()> {
        let formats: &[ClipboardFormat] = if self.copied.is_some() {
            &[ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)]
        } else {
            &[]
        };
        let frame = self.answer(|c| c.initiate_copy(formats))?;
        self.send(frame).await
    }

    /// Answers what the server asked on the clipboard channel.
    async fn clipboard(&mut self) -> Result<()> {
        let Some(asked) = self
            .stage
            .get_svc_processor_mut::<CliprdrClient>()
            .and_then(|c| c.downcast_backend_mut::<Clipboard>())
            .map(std::mem::take)
        else {
            return Ok(());
        };
        if asked.list {
            self.announce().await?;
        }
        for format in asked.requests {
            let response = match &self.copied {
                Some(text) if format == ClipboardFormatId::CF_UNICODETEXT => {
                    OwnedFormatDataResponse::new_unicode_string(text)
                }
                _ => OwnedFormatDataResponse::new_error(),
            };
            let frame = self.answer(|c| c.submit_format_data(response))?;
            self.send(frame).await?;
        }
        if asked.offered {
            let frame = self.answer(|c| c.initiate_paste(ClipboardFormatId::CF_UNICODETEXT))?;
            self.send(frame).await?;
        }
        if let Some(text) = asked.text {
            // Some servers announce what they have just received.
            let ours = self.copied.as_deref() == Some(&channels::with_crlf(&text));
            if !ours {
                self.out.event(DesktopEvent::Clipboard { text }).await;
            }
        }
        Ok(())
    }

    /// Message for the clipboard channel. If it fails nothing is sent: it is not worth the session.
    fn answer(
        &mut self,
        make: impl FnOnce(&mut CliprdrClient) -> PduResult<CliprdrSvcMessages<Client>>,
    ) -> Result<Vec<u8>> {
        let Some(channel) = self.stage.get_svc_processor_mut::<CliprdrClient>() else {
            return Ok(Vec::new());
        };
        match make(channel) {
            Ok(messages) => self
                .stage
                .process_svc_processor_messages(messages)
                .map_err(|e| broken(&e)),
            Err(e) => {
                tracing::warn!(error = %error::chain(&e), "RDP clipboard");
                Ok(Vec::new())
            }
        }
    }
}

fn broken(e: &SessionError) -> Error {
    error::network("the server sent something that could not be understood")
        .with_detail(error::chain(e))
}

/// Copies an area of the decoded picture.
fn copy(image: &DecodedImage, r: &InclusiveRectangle, screen: &mut Screen) -> Result<()> {
    let right = r.right.min(image.width().saturating_sub(1));
    let bottom = r.bottom.min(image.height().saturating_sub(1));
    if r.left > right || r.top > bottom {
        return Ok(());
    }
    let (x, width) = (r.left, right - r.left + 1);
    if width == image.width() {
        let rows = usize::from(r.top) * image.stride()..(usize::from(bottom) + 1) * image.stride();
        let rect = Rect::new(0, r.top, width, bottom - r.top + 1);
        return screen.draw(rect, &image.data()[rows], false);
    }
    for y in r.top..=bottom {
        let start = usize::from(y) * image.stride() + usize::from(x) * 4;
        let line = &image.data()[start..start + usize::from(width) * 4];
        screen.draw(Rect::new(x, y, width, 1), line, false)?;
    }
    Ok(())
}

fn pointer(p: &DecodedPointer) -> Vec<u8> {
    wire::cursor(p.hotspot_x, p.hotspot_y, p.width, p.height, &p.bitmap_data)
}

/// The arrow of the system, which the server names without drawing it.
fn arrow() -> Vec<u8> {
    const SHAPE: [&[u8; 12]; 19] = [
        b"#           ",
        b"##          ",
        b"#.#         ",
        b"#..#        ",
        b"#...#       ",
        b"#....#      ",
        b"#.....#     ",
        b"#......#    ",
        b"#.......#   ",
        b"#........#  ",
        b"#.........# ",
        b"#......#####",
        b"#...#..#    ",
        b"#..##..#    ",
        b"#.#  #..#   ",
        b"##   #..#   ",
        b"#     #..#  ",
        b"      #..#  ",
        b"       ##   ",
    ];
    let pixels: Vec<u8> = SHAPE
        .iter()
        .flat_map(|row| row.iter())
        .flat_map(|c| match c {
            b'#' => [0, 0, 0, 255],
            b'.' => [255; 4],
            _ => [0; 4],
        })
        .collect();
    wire::cursor(0, 0, 12, 19, &pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_beyond_the_picture_is_cut() {
        let image = DecodedImage::new(PixelFormat::RgbA32, 8, 4);
        let mut screen = Screen::new(8, 4).unwrap();
        for (left, top, right, bottom) in [(2, 1, 5, 2), (0, 0, 99, 99), (9, 0, 12, 3)] {
            let r = InclusiveRectangle {
                left,
                top,
                right,
                bottom,
            };
            copy(&image, &r, &mut screen).unwrap();
        }
    }
}
