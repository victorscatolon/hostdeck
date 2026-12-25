//! RDP server that paints the screen red, copies a text and plays a sound.
use async_trait::async_trait;
use hostdeck_core::ssh::BoxStream;
use ironrdp::cliprdr::backend::{ClipboardMessage, CliprdrBackend, CliprdrBackendFactory};
use ironrdp::cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
    FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
    OwnedFormatDataResponse,
};
use ironrdp::core::impl_as_any;
use ironrdp::displaycontrol::pdu::DisplayControlMonitorLayout;
use ironrdp::rdpsnd::pdu::{AudioFormat, WaveFormat};
use ironrdp::rdpsnd::server::{NegotiatedFormat, RdpsndError};
use ironrdp_server::{
    BitmapUpdate, CliprdrServerFactory, Credentials, DesktopSize, DisplayContext, DisplayUpdate,
    KeyboardEvent, MouseEvent, PixelFormat, RdpServer, RdpServerDisplay, RdpServerDisplayUpdates,
    RdpServerInputHandler, RdpsndServerHandler, RdpsndServerMessage, ServerEvent,
    ServerEventSender, ServerResult, SoundServerFactory,
};
use sha2::{Digest, Sha256};
use std::num::{NonZeroU16, NonZeroUsize};
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::ring;
use tokio_rustls::rustls::pki_types::PrivateKeyDer;

pub enum Security {
    Nla,
    Tls,
    None,
}

pub struct Running {
    pub stream: BoxStream,
    pub fingerprint: String,
    /// What the client did.
    pub log: mpsc::UnboundedReceiver<String>,
}

type Log = mpsc::UnboundedSender<String>;

pub fn start(security: Security) -> Running {
    start_with(security, super::PASSWORD)
}

pub fn start_with(security: Security, password: &str) -> Running {
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["server".into()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let hex: Vec<String> = Sha256::digest(cert.der())
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    #[allow(deprecated)]
    let config = ServerConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.der().clone()],
            PrivateKeyDer::Pkcs8(key.serialize_der().into()),
        )
        .unwrap();
    let tls = TlsAcceptor::from(Arc::new(config));
    let public_key = key.public_key_raw().to_vec();
    let credentials = Credentials {
        username: "deck".into(),
        password: password.into(),
        domain: None,
    };
    let (client, stream) = tokio::io::duplex(64 * 1024);
    let (log, seen) = mpsc::unbounded_channel();
    // The library's futures cannot change threads.
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let builder = RdpServer::builder().with_addr(([127, 0, 0, 1], 0));
            let builder = match security {
                Security::Nla => builder.with_hybrid(tls, public_key),
                Security::Tls => builder.with_tls(tls),
                Security::None => builder.with_no_security(),
            };
            let mut server = builder
                .with_input_handler(Input(log.clone()))
                .with_display_handler(Display(watch::Sender::new((800, 600))))
                .with_cliprdr_factory(Some(Box::new(Clipboard {
                    log: log.clone(),
                    events: None,
                })))
                .with_sound_factory(Some(Box::new(Sound(None))))
                .build();
            server.set_credentials(Some(credentials));
            if let Err(e) = server.run_connection(stream).await {
                println!("server: {e:?}");
            }
            let _ = log.send("closed".into());
        });
    });
    Running {
        stream: Box::new(client),
        fingerprint: hex.join(":"),
        log: seen,
    }
}

struct Input(Log);

impl RdpServerInputHandler for Input {
    fn keyboard(&mut self, event: KeyboardEvent) {
        if !matches!(event, KeyboardEvent::Synchronize(_)) {
            let _ = self.0.send(format!("{event:?}"));
        }
    }
    fn mouse(&mut self, event: MouseEvent) {
        let _ = self.0.send(format!("{event:?}"));
    }
}

/// Current resolution.
struct Display(watch::Sender<(u16, u16)>);

#[async_trait]
impl RdpServerDisplay for Display {
    async fn size(&mut self) -> DesktopSize {
        let (width, height) = *self.0.borrow();
        DesktopSize { width, height }
    }
    async fn updates(
        &mut self,
        _: DisplayContext,
    ) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        Ok(Box::new(Updates {
            size: self.0.subscribe(),
            drawn: false,
        }))
    }
    fn request_layout(&mut self, layout: DisplayControlMonitorLayout) {
        let (width, height) = layout.monitors()[0].dimensions();
        let size = (width.try_into().unwrap(), height.try_into().unwrap());
        self.0.send_if_modified(|now| {
            let changed = *now != size;
            *now = size;
            changed
        });
    }
}

struct Updates {
    size: watch::Receiver<(u16, u16)>,
    drawn: bool,
}

#[async_trait]
impl RdpServerDisplayUpdates for Updates {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        if self.drawn {
            if self.size.changed().await.is_err() {
                return Ok(None);
            }
            let (width, height) = *self.size.borrow_and_update();
            return Ok(Some(DisplayUpdate::Resize(DesktopSize { width, height })));
        }
        self.drawn = true;
        let (width, height) = *self.size.borrow_and_update();
        let red = [255, 0, 0, 255].repeat(usize::from(width) * usize::from(height));
        Ok(Some(DisplayUpdate::Bitmap(BitmapUpdate {
            x: 0,
            y: 0,
            width: NonZeroU16::new(width).unwrap(),
            height: NonZeroU16::new(height).unwrap(),
            format: PixelFormat::RgbA32,
            data: red.into(),
            stride: NonZeroUsize::new(usize::from(width) * 4).unwrap(),
        })))
    }
}

/// Asks for what the client copied and, after receiving it, copies a text of its own.
#[derive(Debug, Clone)]
struct Clipboard {
    log: Log,
    events: Option<mpsc::UnboundedSender<ServerEvent>>,
}

impl_as_any!(Clipboard);

impl Clipboard {
    fn send(&self, message: ClipboardMessage) {
        let events = self.events.as_ref().unwrap();
        events.send(ServerEvent::Clipboard(message)).unwrap();
    }
}

impl ServerEventSender for Clipboard {
    fn set_sender(&mut self, sender: mpsc::UnboundedSender<ServerEvent>) {
        self.events = Some(sender);
    }
}
impl CliprdrBackendFactory for Clipboard {
    fn build_cliprdr_backend(&self) -> Box<dyn CliprdrBackend> {
        Box::new(self.clone())
    }
}
impl CliprdrServerFactory for Clipboard {}

impl CliprdrBackend for Clipboard {
    fn temporary_directory(&self) -> &str {
        ""
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES
    }
    fn on_ready(&mut self) {}
    fn on_request_format_list(&mut self) {}
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        if let Some(format) = formats.first() {
            self.send(ClipboardMessage::SendInitiatePaste(format.id()));
        }
    }
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        assert_eq!(request.format, ClipboardFormatId::CF_UNICODETEXT);
        let text = OwnedFormatDataResponse::new_unicode_string("do servidor\r\nção");
        self.send(ClipboardMessage::SendFormatData(text));
    }
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        let text = response.to_unicode_string().unwrap();
        let _ = self.log.send(format!("clipboard {text}"));
        let formats = vec![
            ClipboardFormat::new(ClipboardFormatId::CF_TEXT),
            ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT),
        ];
        self.send(ClipboardMessage::SendInitiateCopy(formats));
    }
    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

#[derive(Debug, Clone)]
struct Sound(Option<mpsc::UnboundedSender<ServerEvent>>);

impl ServerEventSender for Sound {
    fn set_sender(&mut self, sender: mpsc::UnboundedSender<ServerEvent>) {
        self.0 = Some(sender);
    }
}
impl SoundServerFactory for Sound {
    fn build_backend(&self) -> Box<dyn RdpsndServerHandler> {
        Box::new(self.clone())
    }
}
impl RdpsndServerHandler for Sound {
    fn get_formats(&self) -> &[AudioFormat] {
        const PCM: AudioFormat = AudioFormat {
            format: WaveFormat::PCM,
            n_channels: 2,
            n_samples_per_sec: 44100,
            n_avg_bytes_per_sec: 44100 * 4,
            n_block_align: 4,
            bits_per_sample: 16,
            data: None,
        };
        &[PCM]
    }
    fn choose_format<'a>(
        &mut self,
        common: &'a [NegotiatedFormat],
    ) -> Option<&'a NegotiatedFormat> {
        common.first()
    }
    fn start(&mut self, _: &NegotiatedFormat) -> Result<(), Box<dyn RdpsndError>> {
        let wave = RdpsndServerMessage::Wave(vec![1, 2, 3, 4, 5, 6, 7, 8], 0);
        let events = self.0.as_ref().unwrap();
        events.send(ServerEvent::Rdpsnd(wave)).unwrap();
        Ok(())
    }
    fn stop(&mut self) {}
}
