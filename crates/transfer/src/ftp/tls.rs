//! TLS for FTPS. The certificate is checked after the handshake and before the credentials, so that
//! a self-signed one can be approved by the user, like an SSH server key.
use super::conn::Stream;
use hostdeck_core::{Error, ErrorCode, Result};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use tokio_rustls::rustls::client::{Resumption, WebPkiServerVerifier};
use tokio_rustls::rustls::crypto::{
    CryptoProvider, ring, verify_tls12_signature, verify_tls13_signature,
};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio_rustls::rustls::version::{TLS12, TLS13};
use tokio_rustls::rustls::{
    AlertDescription, ClientConfig, DigitallySignedStruct, Error as TlsError, RootCertStore,
    SignatureScheme,
};

/// Accepts any certificate, but checks that the server holds its key. The trust decision belongs to
/// `PeerCertificate`.
#[derive(Debug)]
struct Deferred(Arc<CryptoProvider>);

impl ServerCertVerifier for Deferred {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Configuration for one server.
#[derive(Clone)]
pub struct TlsSettings {
    config: Arc<ClientConfig>,
    name: ServerName<'static>,
    webpki: Arc<WebPkiServerVerifier>,
}

impl TlsSettings {
    /// TLS 1.2 comes first: there a session can be resumed without limit. In 1.3 each resumption
    /// spends a ticket, and uploads do not receive new ones; the server would start refusing them.
    // `ring` is deprecated in rustls only for lacking post-quantum algorithms; it is the project's
    // default.
    #[allow(deprecated)]
    pub fn new(address: &str, v13: bool) -> Result<Self> {
        let internal = |e: &dyn std::fmt::Display| Error::internal(format!("TLS setup: {e}"));
        let provider = Arc::new(ring::default_provider());
        let versions = if v13 { [&TLS13] } else { [&TLS12] };
        let config = ClientConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&versions)
            .map_err(|e| internal(&e))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Deferred(provider.clone())))
            .with_no_client_auth();
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let webpki = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
            .build()
            .map_err(|e| internal(&e))?;
        let name = ServerName::try_from(address.to_owned())
            .map_err(|_| Error::invalid(format!("invalid server address: {address}")))?;
        Ok(Self {
            config: Arc::new(config),
            name,
            webpki,
        })
    }

    /// Many servers only accept on the data channel the TLS session of its own control connection;
    /// a cache shared by several connections would offer another one's.
    pub fn session(&self) -> Tls {
        let mut config = (*self.config).clone();
        config.resumption = Resumption::in_memory_sessions(8);
        Tls {
            settings: Self {
                config: Arc::new(config),
                ..self.clone()
            },
            chain: Arc::default(),
        }
    }
}

/// TLS of a control connection and its data channels.
pub struct Tls {
    settings: TlsSettings,
    chain: Arc<Mutex<Vec<CertificateDer<'static>>>>,
}

impl Tls {
    pub async fn wrap(&self, stream: Stream) -> Result<Stream> {
        let connector = TlsConnector::from(self.settings.config.clone());
        let stream = connector
            .connect(self.settings.name.clone(), stream)
            .await
            .map_err(handshake_error)?;
        let chain = stream.get_ref().1.peer_certificates().unwrap_or_default();
        let mut first = crate::sftp::lock(&self.chain);
        if first.is_empty() {
            *first = chain.iter().map(|c| c.clone().into_owned()).collect();
        } else if first.first() != chain.first() {
            // Another machine answered on the data channel.
            return Err(Error::new(
                ErrorCode::Network,
                "the data channel presented a different certificate",
            ));
        }
        drop(first);
        Ok(Box::new(stream))
    }

    pub fn peer(&self) -> Option<PeerCertificate> {
        let chain = crate::sftp::lock(&self.chain).clone();
        let leaf = chain.first()?;
        let trusted = self
            .settings
            .webpki
            .verify_server_cert(leaf, &chain[1..], &self.settings.name, &[], UnixTime::now())
            .is_ok();
        let digest = Sha256::digest(leaf);
        let hex: Vec<String> = digest.iter().map(|b| format!("{b:02X}")).collect();
        Some(PeerCertificate {
            trusted,
            fingerprint: hex.join(":"),
        })
    }
}

/// No protocol version in common, flagged in `detail` so the other one is tried.
pub const VERSION: &str = "tlsVersion";

fn handshake_error(e: std::io::Error) -> Error {
    let version = e
        .get_ref()
        .and_then(|e| e.downcast_ref::<TlsError>())
        .is_some_and(|e| {
            matches!(
                e,
                TlsError::AlertReceived(
                    AlertDescription::ProtocolVersion | AlertDescription::HandshakeFailure
                ) | TlsError::PeerIncompatible(_)
            )
        });
    let error = Error::new(ErrorCode::Network, format!("TLS negotiation failed: {e}"));
    if version {
        return error.with_detail(VERSION);
    }
    error
}

pub struct PeerCertificate {
    /// Issued by a recognised authority, valid and for this address.
    pub trusted: bool,
    /// SHA-256 of the certificate, as shown by browsers and OpenSSL.
    pub fingerprint: String,
}
