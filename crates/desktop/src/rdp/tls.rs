//! TLS of an RDP connection. As in FTPS, the certificate is judged after the handshake and before
//! any credential, so that a self-signed one (the default on Windows) can be approved by the user.
use crate::DesktopTarget;
use portopus_core::ssh::{BoxStream, HostKeyDecision, HostKeyInfo, SshDelegate};
use portopus_core::{Error, ErrorCode, Result};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::client::WebPkiServerVerifier;
use tokio_rustls::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use tokio_rustls::rustls::crypto::{
    CryptoProvider, ring, verify_tls12_signature, verify_tls13_signature,
};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio_rustls::rustls::version::{TLS12, TLS13};
use tokio_rustls::rustls::{
    ClientConfig, DigitallySignedStruct, Error as TlsError, RootCertStore, SignatureScheme,
};
use x509_cert::der::Decode;

const X509: &str = "x509";

/// Accepts any certificate, but checks that the server holds its key. The trust decision belongs to
/// `check`.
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

#[derive(Debug)]
pub struct PeerCertificate {
    /// Issued by a recognised authority, valid and for this address.
    pub trusted: bool,
    /// SHA-256 of the certificate, as shown by browsers and OpenSSL.
    pub fingerprint: String,
    /// NLA ties the login to it. `None` if the certificate could not be read.
    pub public_key: Option<Vec<u8>>,
}

// `ring` is deprecated in rustls only for lacking post-quantum algorithms; it is the project's
// default.
#[allow(deprecated)]
pub async fn upgrade(
    stream: BoxStream,
    address: &str,
) -> Result<(TlsStream<BoxStream>, PeerCertificate)> {
    let internal = |e: &dyn std::fmt::Display| Error::internal(format!("TLS setup: {e}"));
    let provider = Arc::new(ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&TLS13, &TLS12])
        .map_err(|e| internal(&e))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Deferred(provider.clone())))
        .with_no_client_auth();
    let name = ServerName::try_from(address.to_owned())
        .map_err(|_| Error::invalid(format!("invalid server address: {address}")))?;
    let stream = TlsConnector::from(Arc::new(config))
        .connect(name.clone(), stream)
        .await
        .map_err(|e| Error::new(ErrorCode::Network, format!("TLS negotiation failed: {e}")))?;

    let chain = stream.get_ref().1.peer_certificates().unwrap_or_default();
    let Some(leaf) = chain.first() else {
        return Err(Error::new(
            ErrorCode::Network,
            "the server presented no certificate",
        ));
    };
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let trusted = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
        .build()
        .map_err(|e| internal(&e))?
        .verify_server_cert(leaf, &chain[1..], &name, &[], UnixTime::now())
        .is_ok();
    let hex: Vec<String> = Sha256::digest(leaf)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    let public_key = x509_cert::Certificate::from_der(leaf).ok().and_then(|c| {
        let key = c.tbs_certificate().subject_public_key_info();
        key.subject_public_key.as_bytes().map(<[u8]>::to_vec)
    });
    let peer = PeerCertificate {
        trusted,
        fingerprint: hex.join(":"),
        public_key,
    };
    Ok((stream, peer))
}

/// Decides whether the certificate is accepted. Returns `true` when it had to ask.
pub async fn check(
    cert: &PeerCertificate,
    target: &DesktopTarget,
    delegate: &dyn SshDelegate,
) -> Result<bool> {
    if cert.trusted {
        return Ok(false);
    }
    let key = format!("{X509} {}", cert.fingerprint);
    let known = delegate.known_keys(&target.known_as, target.port).await?;
    let known: Vec<&String> = known.iter().filter(|k| k.starts_with(X509)).collect();
    if known.contains(&&key) {
        return Ok(false);
    }
    if let Some(old) = known.first() {
        let old = old.split_once(' ').map_or("", |(_, fp)| fp);
        let detail = format!("expected X.509 {old}\nreceived X.509 {}", cert.fingerprint);
        return Err(
            Error::new(ErrorCode::HostKeyChanged, "server certificate changed").with_detail(detail),
        );
    }
    let info = HostKeyInfo {
        address: target.known_as.clone(),
        port: target.port,
        algorithm: "X.509".into(),
        fingerprint: cert.fingerprint.clone(),
        public_key: key,
    };
    match delegate.confirm_new_key(info.clone()).await? {
        HostKeyDecision::Accept => delegate.remember_key(info).await?,
        HostKeyDecision::Reject => {
            return Err(Error::new(
                ErrorCode::HostKeyUnknown,
                "server certificate was not accepted",
            ));
        }
    }
    Ok(true)
}
