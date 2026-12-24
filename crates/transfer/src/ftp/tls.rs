//! TLS do FTPS. O certificado é conferido depois do aperto de mão e antes das credenciais, para
//! que um autoassinado possa ser aprovado pelo usuário, como a chave de um servidor SSH.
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

/// Aceita qualquer certificado, mas confere que o servidor tem a chave dele. A decisão de
/// confiar é de `PeerCertificate`.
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

/// Configuração de um servidor.
#[derive(Clone)]
pub struct TlsSettings {
    config: Arc<ClientConfig>,
    name: ServerName<'static>,
    webpki: Arc<WebPkiServerVerifier>,
}

impl TlsSettings {
    /// O TLS 1.2 vem primeiro: nele a sessão pode ser retomada sem limite. No 1.3 cada retomada
    /// gasta um tíquete, e envios não recebem novos; o servidor passaria a recusá-los.
    // `ring` é obsoleto no rustls só por não ter algoritmos pós-quânticos; é o padrão do projeto.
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

    /// Muitos servidores só aceitam no canal de dados a sessão TLS da própria conexão de
    /// controle; um cache comum a várias conexões ofereceria a de outra.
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

/// TLS de uma conexão de controle e dos canais de dados dela.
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
            // Outra máquina respondeu no canal de dados.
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

/// Protocolo sem versão em comum, sinalizado em `detail` para tentar a outra.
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
    /// Emitido por uma autoridade reconhecida, válido e para este endereço.
    pub trusted: bool,
    /// SHA-256 do certificado, como os navegadores e o OpenSSL mostram.
    pub fingerprint: String,
}
