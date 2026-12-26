//! TLS for the drivers that receive a connection of ours.
use portopus_core::db::DbTarget;
use portopus_core::model::TlsMode;
use portopus_core::{Error, ErrorCode, Result};
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, ring, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    ClientConfig, DigitallySignedStruct, Error as TlsError, RootCertStore, SignatureScheme,
};
use std::sync::Arc;
use tokio_rustls::TlsConnector;

/// "Required" encrypts without saying who is on the other side, like the option of the same name in
/// MySQL and PostgreSQL. The server still proves that it holds the key.
#[derive(Debug)]
struct AnyCertificate(Arc<CryptoProvider>);

impl ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, TlsError> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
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
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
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

/// These drivers either verify everything or only encrypt.
pub(crate) fn no_ca_mode(target: &DbTarget) -> Result<()> {
    if target.tls == TlsMode::VerifyCa {
        return Err(Error::new(
            ErrorCode::Unsupported,
            "TLS mode \"verify CA\" is not available for this database; use \"verify full\"",
        ));
    }
    Ok(())
}

/// `None` for a connection without TLS.
// `ring` is deprecated in rustls only for lacking post-quantum algorithms; it is the project's
// default.
#[allow(deprecated)]
pub(crate) fn connector(target: &DbTarget) -> Result<Option<(TlsConnector, ServerName<'static>)>> {
    no_ca_mode(target)?;
    let name = super::tls_name(target)?;
    let bad = |e: &dyn std::fmt::Display| Error::new(ErrorCode::Network, format!("TLS: {e}"));
    let provider = Arc::new(ring::default_provider());
    let verifier: Arc<dyn ServerCertVerifier> = match target.tls {
        TlsMode::Disabled | TlsMode::Preferred => return Ok(None),
        TlsMode::Required => Arc::new(AnyCertificate(provider.clone())),
        TlsMode::VerifyCa | TlsMode::VerifyFull => {
            let mut roots = RootCertStore::empty();
            match &target.ca_cert_path {
                Some(path) => {
                    for cert in CertificateDer::pem_file_iter(path).map_err(|e| bad(&e))? {
                        roots.add(cert.map_err(|e| bad(&e))?).map_err(|e| bad(&e))?;
                    }
                }
                None => roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
            }
            WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
                .build()
                .map_err(|e| bad(&e))?
        }
    };
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| bad(&e))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    let name = ServerName::try_from(name.to_owned())
        .map_err(|_| Error::invalid(format!("invalid server name: {name}")))?;
    Ok(Some((TlsConnector::from(Arc::new(config)), name)))
}
