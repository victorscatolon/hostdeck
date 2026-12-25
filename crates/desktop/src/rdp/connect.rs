//! Everything up to the session: negotiation, TLS, NLA and activation.
use super::channels::{Clipboard, Sound};
use super::{MAX_CHANNEL_MESSAGE, Reader, Tls, error, layout, tls};
use crate::rdp_file::split_account;
use crate::{DesktopTarget, Secret};
use hostdeck_core::ssh::{BoxStream, SshDelegate};
use hostdeck_core::{Error, ErrorCode, Result};
use ironrdp::cliprdr::CliprdrClient;
use ironrdp::connector::connection_activation::ConnectionActivationFactory;
use ironrdp::connector::credssp::{CredsspAuth, CredsspSequence};
use ironrdp::connector::{
    AudioPlaybackMode, ClientConnector, Config, ConnectionOutcome, ConnectionResult,
    ConnectorError, ConnectorErrorExt, ConnectorErrorKind, ConnectorResult, Credentials,
    DesktopSize, Sequence, ServerName,
};
use ironrdp::core::WriteBuf;
use ironrdp::displaycontrol::client::DisplayControlClient;
use ironrdp::dvc::DrdynvcClient;
use ironrdp::pdu::gcc::{ConnectionType, KeyboardType, RdpVersion};
use ironrdp::pdu::rdp::capability_sets::{MajorPlatformType, RailSupportLevel};
use ironrdp::pdu::rdp::client_info::{PerformanceFlags, TimezoneInfo};
use ironrdp::pdu::{Action, PduHint};
use ironrdp::rdpsnd::client::Rdpsnd;
use ironrdp_egfx::client::{GraphicsPipelineClient, GraphicsPipelineHandler};
use ironrdp_tokio::MovableTokioFramed;
use ironrdp_tokio::bytes::{Bytes, BytesMut};
use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, WriteHalf};
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout};
use tracing::instrument::WithSubscriber;
use tracing::subscriber::NoSubscriber;

/// For each step of the connection, without the time the user takes to look at a certificate.
const STEP: Duration = Duration::from_secs(30);
/// Servers wait less than this for the login; more is the time of somebody checking a certificate.
const PATIENCE: Duration = Duration::from_secs(10);

/// Limits of the protocol for the resolution, and what the screen accepts.
const MIN_SIDE: u16 = 200;
const MAX_WIDTH: u16 = 7680;
const MAX_HEIGHT: u16 = 4320;

fn account(target: &DesktopTarget) -> (String, Option<String>) {
    let (user, domain) = split_account(&target.username, &target.domain);
    // "." is the computer itself, which is what the server assumes without a domain.
    let domain = (!domain.is_empty() && domain != ".").then_some(domain);
    (user, domain)
}

/// Closest size the protocol accepts.
pub fn fit(width: u16, height: u16) -> DesktopSize {
    DesktopSize {
        width: width.clamp(MIN_SIDE, MAX_WIDTH) & !1,
        height: height.clamp(MIN_SIDE, MAX_HEIGHT),
    }
}

#[expect(
    deprecated,
    reason = "a `Config` literal must name every field, including the deprecated one"
)]
fn config(target: &DesktopTarget) -> Config {
    let (username, domain) = account(target);
    let password = target.password.as_ref().map_or("", Secret::expose);
    Config {
        // NLA has no way to ask for the user, so without one the server's login screen is used.
        enable_credssp: !username.is_empty(),
        autologon: !username.is_empty() && !password.is_empty(),
        credentials: Credentials::UsernamePassword {
            username,
            password: password.to_owned(),
        },
        domain,
        enable_tls: true,
        // Neither checks the server nor protects the password.
        enable_standard_rdp_security: false,
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_layout: layout::current(),
        keyboard_functional_keys_count: 12,
        connection_type: ConnectionType::Lan,
        ime_file_name: String::new(),
        dig_product_id: String::new(),
        desktop_size: fit(target.width, target.height),
        monitor_layout: None,
        bitmap: None,
        client_build: 0,
        // Not the name of this computer, which is nobody's business.
        client_name: "HOSTDECK".to_owned(),
        client_dir: String::new(),
        platform: if cfg!(windows) {
            MajorPlatformType::WINDOWS
        } else if cfg!(target_os = "macos") {
            MajorPlatformType::MACINTOSH
        } else {
            MajorPlatformType::UNIX
        },
        enable_server_pointer: true,
        pointer_software_rendering: false,
        request_data: None,
        enable_audio_playback: false,
        enable_audio_capture: false,
        redirect_multiple_audio_devices: false,
        audio_playback_mode: Some(if target.audio {
            AudioPlaybackMode::Client
        } else {
            AudioPlaybackMode::Disabled
        }),
        // The library does not expect compressed messages while the resolution changes, and the
        // pictures already come compressed.
        compression_type: None,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: true,
        rdp_version: RdpVersion::V5_PLUS,
        performance_flags: PerformanceFlags::default(),
        desktop_scale_factor: 100,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout: None,
        relative_mouse_input: false,
        hardware_id: None,
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        dynamic_time_zone: None,
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: RailSupportLevel::empty(),
    }
}

/// The defaults offer everything that does not need H.264.
struct Graphics;
impl GraphicsPipelineHandler for Graphics {}

pub async fn step<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
    timeout(STEP, work).await.map_err(|_| error::timeout())?
}

pub async fn connect(
    stream: BoxStream,
    target: &DesktopTarget,
    delegate: &dyn SshDelegate,
    sound: mpsc::UnboundedSender<Vec<u8>>,
) -> Result<(ConnectionResult, Reader, WriteHalf<Tls>)> {
    // Only goes in a field the servers ignore.
    let here = SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0));
    let mut connector = ClientConnector::new(config(target), here);
    let dynamic = DrdynvcClient::new()
        .with_max_message_size(MAX_CHANNEL_MESSAGE)
        .with_dynamic_channel(DisplayControlClient::new(|_| Ok(Vec::new())))
        .with_dynamic_channel(GraphicsPipelineClient::new(Box::new(Graphics), None));
    connector.attach_static_channel(dynamic);
    if target.clipboard {
        connector.attach_static_channel(CliprdrClient::new(Box::new(Clipboard::default())));
    }
    if target.audio {
        connector.attach_static_channel(Rdpsnd::new(Box::new(Sound { out: sound })));
    }
    connector
        .static_channels
        .set_max_message_size(MAX_CHANNEL_MESSAGE);

    let (stream, cert) = step(async {
        let mut framed = MovableTokioFramed::new(stream);
        let mut buf = WriteBuf::new();
        while !connector.should_perform_security_upgrade() {
            let done = advance(&mut framed, &mut connector, &mut buf).await;
            done.map_err(|e| error::connector(&e, false))?;
        }
        let (stream, extra) = framed.into_inner();
        if !extra.is_empty() {
            return Err(error::network("the server sent data before TLS"));
        }
        tls::upgrade(stream, &target.address).await
    })
    .await?;

    let before = Instant::now();
    tls::check(&cert, target, delegate).await?;
    let slow = before.elapsed() > PATIENCE;
    let public_key = cert
        .public_key
        .ok_or_else(|| error::network("the certificate of the server could not be read"))?;

    let mut framed = MovableTokioFramed::new(stream);
    connector.mark_security_upgrade_as_done();
    let finish = step(async {
        if connector.should_perform_credssp() {
            let name = ServerName::new(&target.address);
            nla(&mut connector, &mut framed, name, public_key)
                // The library logs the password when everything is being logged.
                .with_subscriber(NoSubscriber::default())
                .await
                .map_err(|e| error::connector(&e, true))?;
        }
        let mut buf = WriteBuf::new();
        loop {
            let done = advance(&mut framed, &mut connector, &mut buf).await;
            done.map_err(|e| error::connector(&e, false))?;
            if let Some(outcome) = connector.state.take_outcome() {
                return Ok(outcome);
            }
        }
    })
    .await;
    let outcome = match finish {
        // The certificate is remembered by now, so the next attempt does not stop to ask.
        Err(e) if slow && io_closed(&e) => {
            return Err(error::network(
                "the server gave up waiting while the certificate was being checked: connect again",
            )
            .with_detail(e.detail.unwrap_or(e.message)));
        }
        r => r?,
    };
    let ConnectionOutcome::Connected(mut result) = outcome else {
        return Err(redirected());
    };
    // It keeps the settings for the changes of resolution, which do not need the password.
    let settings = Config {
        credentials: Credentials::UsernamePassword {
            username: String::new(),
            password: String::new(),
        },
        ..config(target)
    };
    result.activation_factory =
        ConnectionActivationFactory::new(settings, result.io_channel_id, result.user_channel_id);
    let (stream, extra) = framed.into_inner();
    let (read, write) = tokio::io::split(stream);
    let reader = MovableTokioFramed::new_with_leftover(read, extra);
    Ok((result, reader, write))
}

/// The server hung up, which in the NLA step reads as a refused login.
fn io_closed(e: &Error) -> bool {
    e.code == ErrorCode::Network
        || (e.code == ErrorCode::AuthFailed && e.message.contains("closed the connection"))
}

pub fn redirected() -> Error {
    Error::new(
        ErrorCode::Unsupported,
        "the server sends this session to another computer, which is not supported",
    )
}

/// Kerberos would talk to other servers; with NTLM the library never asks for the network.
async fn nla(
    connector: &mut ClientConnector,
    framed: &mut MovableTokioFramed<Tls>,
    name: ServerName,
    public_key: Vec<u8>,
) -> ConnectorResult<()> {
    let (mut sequence, mut request) =
        CredsspSequence::init_for_connector(connector, name, public_key, CredsspAuth::Ntlm)?;
    let mut buf = WriteBuf::new();
    loop {
        let state = sequence
            .process_ts_request(request)
            .resolve_to_result()
            .map_err(|e| ConnectorError::new("CredSSP", ConnectorErrorKind::Credssp(e)))?;
        buf.clear();
        sequence.handle_process_result(state, &mut buf)?;
        write(framed, &buf).await?;
        let Some(hint) = sequence.next_pdu_hint() else {
            break;
        };
        let answer = read_by_hint(framed, hint).await.map_err(io)?;
        match sequence.decode_server_message(&answer)? {
            Some(next) => request = next,
            None => break,
        }
    }
    connector.complete_credssp(sequence)
}

/// One step of the connection. The loops of `ironrdp-tokio` cannot be used: the compiler cannot
/// prove that their futures may change threads.
async fn advance<S: AsyncRead + AsyncWrite + Send + Unpin + 'static>(
    framed: &mut MovableTokioFramed<S>,
    connector: &mut ClientConnector,
    buf: &mut WriteBuf,
) -> ConnectorResult<()> {
    buf.clear();
    if let Some(hint) = connector.next_pdu_hint() {
        let pdu = read_by_hint(framed, hint).await.map_err(io)?;
        connector.step(&pdu, framed.last_read_at(), buf)?;
    } else {
        connector.step_no_input(buf)?;
    }
    write(framed, buf).await
}

async fn write<S: AsyncWrite + Send + Unpin>(
    framed: &mut MovableTokioFramed<S>,
    buf: &WriteBuf,
) -> ConnectorResult<()> {
    if buf.filled().is_empty() {
        return Ok(());
    }
    let (stream, _) = framed.get_inner_mut();
    stream.write_all(buf.filled()).await.map_err(io)?;
    stream.flush().await.map_err(io)
}

fn io(e: std::io::Error) -> ConnectorError {
    ConnectorError::custom("connection", e)
}

/// Boxed for the same reason as `advance`.
type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub fn read_pdu(reader: &mut Reader) -> Boxed<'_, std::io::Result<(Action, BytesMut)>> {
    Box::pin(reader.read_pdu())
}

pub fn read_by_hint<'a, S: AsyncRead + Send + Unpin + 'static>(
    framed: &'a mut MovableTokioFramed<S>,
    hint: &'a dyn PduHint,
) -> Boxed<'a, std::io::Result<Bytes>> {
    Box::pin(framed.read_by_hint(hint))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hostdeck_core::model::DesktopProtocol;

    fn target() -> DesktopTarget {
        DesktopTarget {
            protocol: DesktopProtocol::Rdp,
            address: "server".into(),
            port: 3389,
            known_as: "server".into(),
            tunnelled: false,
            username: "deck".into(),
            domain: String::new(),
            password: Some(Secret::new("p")),
            view_only: false,
            clipboard: true,
            audio: false,
            width: 1280,
            height: 720,
        }
    }

    #[test]
    fn the_domain_may_come_in_the_user_name() {
        let split = |username: &str, domain: &str| {
            account(&DesktopTarget {
                username: username.into(),
                domain: domain.into(),
                ..target()
            })
        };
        let corp = Some("CORP".to_owned());
        assert_eq!(split("CORP\\ana", ""), ("ana".into(), corp.clone()));
        assert_eq!(split("ana", "CORP"), ("ana".into(), corp));
        assert_eq!(split(".\\ana", ""), ("ana".into(), None));
        assert_eq!(split("ana@corp.com", ""), ("ana@corp.com".into(), None));
    }

    #[test]
    fn the_size_respects_the_protocol() {
        let size = |w, h| (fit(w, h).width, fit(w, h).height);
        assert_eq!(size(1281, 721), (1280, 721));
        assert_eq!(size(0, 100), (200, 200));
        assert_eq!(size(u16::MAX, u16::MAX), (7680, 4320));
    }

    #[test]
    fn unencrypted_security_is_never_offered() {
        let c = config(&target());
        assert!(c.enable_tls && c.enable_credssp && !c.enable_standard_rdp_security);
        let anonymous = config(&DesktopTarget {
            username: String::new(),
            ..target()
        });
        assert!(!anonymous.enable_credssp && !anonymous.autologon);
        assert!(!format!("{c:?}").contains("\"p\""));
    }
}
