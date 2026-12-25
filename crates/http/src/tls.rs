//! TLS over a stream already open: authorities, certificates approved by the user and client
//! certificates.
use crate::{ClientCert, Options, address};
use base64::Engine as _;
use hostdeck_core::api::{ApiCertificate, ApiFailure, ApiPhase, ApiTls};
use hostdeck_core::ssh::BoxStream;
use hostdeck_core::{Error, ErrorCode, Result};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::OnceCell;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use tokio_rustls::rustls::client::{Resumption, WebPkiServerVerifier};
use tokio_rustls::rustls::crypto::{CryptoProvider, ring};
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{
    CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime,
};
use tokio_rustls::rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme, version,
};
use x509_parser::extensions::GeneralName;
use x509_parser::prelude::{FromDer, X509Certificate};
use zeroize::Zeroizing;

/// A key or certificate larger than this is not one.
const MAX_CERT_FILE: u64 = 4 << 20;

pub(crate) struct Tls {
    provider: Arc<CryptoProvider>,
    /// Those of the browsers plus those of the system, which has the ones of the company.
    roots: OnceCell<Arc<RootCertStore>>,
}

pub(crate) struct Secured {
    pub stream: BoxStream,
    pub info: ApiTls,
    /// Certificate of the server, DER.
    pub leaf: Option<Vec<u8>>,
    pub h2: bool,
}

impl Tls {
    // The alternative is aws-lc, which needs a C compiler.
    #[allow(deprecated)]
    pub fn new() -> Self {
        Self {
            provider: Arc::new(ring::default_provider()),
            roots: OnceCell::new(),
        }
    }

    async fn roots(&self, extra: &str) -> Result<Arc<RootCertStore>> {
        let base = self
            .roots
            .get_or_init(|| async {
                let native = tokio::task::spawn_blocking(rustls_native_certs::load_native_certs)
                    .await
                    .unwrap_or_default();
                let mut roots = RootCertStore {
                    roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
                };
                roots.add_parsable_certificates(native.certs);
                Arc::new(roots)
            })
            .await;
        if extra.trim().is_empty() {
            return Ok(base.clone());
        }
        let mut roots = RootCertStore::clone(base);
        let invalid = || Error::invalid("the extra certificate authorities are not valid PEM");
        let mut found = false;
        for cert in CertificateDer::pem_slice_iter(extra.as_bytes()) {
            roots
                .add(cert.map_err(|_| invalid())?)
                .map_err(|_| invalid())?;
            found = true;
        }
        if found {
            Ok(Arc::new(roots))
        } else {
            Err(invalid())
        }
    }

    pub async fn connect(
        &self,
        stream: BoxStream,
        host: &str,
        port: u16,
        options: &Options,
        alpn: &[&[u8]],
    ) -> Result<Secured, Box<ApiFailure>> {
        let address = address::address(host, port);
        let plain = |error: Error| {
            Box::new(ApiFailure {
                phase: ApiPhase::Tls,
                error: Some(error),
                ..ApiFailure::default()
            })
        };
        let roots = self.roots(&options.ca_pem).await.map_err(plain)?;
        let internal = |e: &dyn std::fmt::Display| plain(Error::internal(format!("TLS: {e}")));
        let inner = WebPkiServerVerifier::builder_with_provider(roots, self.provider.clone())
            .build()
            .map_err(|e| internal(&e))?;
        let approved = options.trusted.get(&address).cloned();
        let verifier = Arc::new(Verifier {
            inner,
            approved: approved.clone(),
            seen: Mutex::default(),
        });
        let builder = ClientConfig::builder_with_provider(self.provider.clone())
            .with_protocol_versions(&[&version::TLS13, &version::TLS12])
            .map_err(|e| internal(&e))?
            .dangerous()
            .with_custom_certificate_verifier(verifier.clone());
        let own = options
            .client_certs
            .iter()
            .find(|c| matches_host(&c.cert.host, host, port));
        let mut config = match own {
            None => builder.with_no_client_auth(),
            Some(own) => {
                let (chain, key) = load_client(own).await.map_err(plain)?;
                builder.with_client_auth_cert(chain, key).map_err(|_| {
                    plain(Error::invalid(
                        "the key of the client certificate does not match it",
                    ))
                })?
            }
        };
        // The verifier belongs to one connection: a resumed session would skip it.
        config.resumption = Resumption::disabled();
        config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
        let name = ServerName::try_from(host.trim_end_matches('.').to_owned())
            .map_err(|_| plain(Error::invalid("invalid host name for TLS")))?;
        let result = TlsConnector::from(Arc::new(config))
            .connect(name, stream)
            .await;
        let mut seen = verifier.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let stream = match result {
            Ok(stream) => stream,
            Err(e) => {
                let mut failure = plain(Error::from(e));
                let Some(refused) = seen.refused.take() else {
                    if let Some(error) = &mut failure.error
                        && error.code == ErrorCode::Io
                    {
                        error.code = ErrorCode::Network;
                        error.message = format!("TLS failed: {}", error.message);
                    }
                    return Err(failure);
                };
                failure.error = Some(
                    match approved {
                        None => Error::new(
                            ErrorCode::HostKeyUnknown,
                            format!("the certificate of {address} was not accepted: {refused}"),
                        ),
                        Some(_) => Error::new(
                            ErrorCode::HostKeyChanged,
                            format!("the certificate of {address} is not the one approved"),
                        ),
                    }
                    .with_detail(refused),
                );
                failure.certificate = seen.chain.first().map(|c| describe(c));
                failure.address = Some(address);
                return Err(failure);
            }
        };
        let (_, session) = stream.get_ref();
        let chain = session.peer_certificates().unwrap_or_default();
        Ok(Secured {
            info: ApiTls {
                protocol: match session.protocol_version() {
                    Some(tokio_rustls::rustls::ProtocolVersion::TLSv1_3) => "TLS 1.3".into(),
                    Some(tokio_rustls::rustls::ProtocolVersion::TLSv1_2) => "TLS 1.2".into(),
                    other => other.map(|v| format!("{v:?}")).unwrap_or_default(),
                },
                cipher: session
                    .negotiated_cipher_suite()
                    .and_then(|s| s.suite().as_str())
                    .unwrap_or_default()
                    .into(),
                chain: chain.iter().map(|c| describe(c)).collect(),
                pinned: seen.pinned,
            },
            leaf: chain.first().map(|c| c.to_vec()),
            h2: session.alpn_protocol() == Some(b"h2"),
            stream: Box::new(stream),
        })
    }
}

#[derive(Debug, Default)]
struct Seen {
    chain: Vec<CertificateDer<'static>>,
    pinned: bool,
    refused: Option<String>,
}

#[derive(Debug)]
struct Verifier {
    inner: Arc<WebPkiServerVerifier>,
    approved: Option<String>,
    seen: Mutex<Seen>,
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, tokio_rustls::rustls::Error> {
        let result = self.inner.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        );
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.chain = std::iter::once(end_entity)
            .chain(intermediates)
            .map(|c| c.clone().into_owned())
            .collect();
        let Err(error) = result else {
            return result;
        };
        if self
            .approved
            .as_ref()
            .is_some_and(|a| a.eq_ignore_ascii_case(&fingerprint(end_entity)))
        {
            seen.pinned = true;
            return Ok(ServerCertVerified::assertion());
        }
        seen.refused = Some(reason(&error));
        Err(error)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, tokio_rustls::rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, tokio_rustls::rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

fn reason(error: &tokio_rustls::rustls::Error) -> String {
    use CertificateError as E;
    let tokio_rustls::rustls::Error::InvalidCertificate(error) = error else {
        return error.to_string();
    };
    match error {
        E::Expired | E::ExpiredContext { .. } => "it has expired",
        E::NotValidYet | E::NotValidYetContext { .. } => "it is not valid yet",
        E::UnknownIssuer => "its issuer is not known",
        E::NotValidForName | E::NotValidForNameContext { .. } => "it is for another name",
        E::Revoked => "it was revoked",
        E::BadEncoding => "it is malformed",
        E::InvalidPurpose | E::InvalidPurposeContext { .. } => "it is not for a server",
        other => return format!("{other:?}"),
    }
    .into()
}

/// "SHA256:" and the pairs of digits that browsers and `openssl` show.
pub(crate) fn fingerprint(der: &[u8]) -> String {
    let hex: Vec<String> = Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    format!("SHA256:{}", hex.join(":"))
}

fn describe(der: &[u8]) -> ApiCertificate {
    let mut out = ApiCertificate {
        fingerprint: fingerprint(der),
        ..ApiCertificate::default()
    };
    let Ok((_, cert)) = X509Certificate::from_der(der) else {
        return out;
    };
    out.subject = cert.subject().to_string();
    out.issuer = cert.issuer().to_string();
    out.not_before = cert.validity().not_before.timestamp().saturating_mul(1000);
    out.not_after = cert.validity().not_after.timestamp().saturating_mul(1000);
    if let Ok(Some(names)) = cert.subject_alternative_name() {
        out.names = names
            .value
            .general_names
            .iter()
            .filter_map(|name| match name {
                GeneralName::DNSName(name) => Some((*name).to_owned()),
                GeneralName::IPAddress(ip) => match ip.len() {
                    4 => <[u8; 4]>::try_from(*ip)
                        .ok()
                        .map(|ip| std::net::Ipv4Addr::from(ip).to_string()),
                    _ => <[u8; 16]>::try_from(*ip)
                        .ok()
                        .map(|ip| std::net::Ipv6Addr::from(ip).to_string()),
                },
                _ => None,
            })
            .collect();
    }
    out
}

/// Whether the signature of the certificate uses SHA-384 or SHA-512, for the channel binding.
pub(crate) fn signature_hash_bits(der: &[u8]) -> u16 {
    let Ok((_, cert)) = X509Certificate::from_der(der) else {
        return 256;
    };
    match cert.signature_algorithm.algorithm.to_id_string().as_str() {
        "1.2.840.113549.1.1.12" | "1.2.840.10045.4.3.3" => 384,
        "1.2.840.113549.1.1.13" | "1.2.840.10045.4.3.4" => 512,
        _ => 256,
    }
}

/// `pattern`: "api.example.com", "*.example.com" or with a port. An address is accepted too.
pub(crate) fn matches_host(pattern: &str, host: &str, port: u16) -> bool {
    let pattern = pattern.trim();
    let pattern = pattern
        .split_once("://")
        .map_or(pattern, |(_, rest)| rest)
        .trim_end_matches('/');
    let after = pattern.rfind(']').map_or(0, |i| i + 1);
    let (name, wanted) = match pattern[after..].rfind(':').map(|i| i + after) {
        // An IPv6 without brackets has no port.
        Some(i) if after > 0 || pattern.matches(':').count() == 1 => {
            (&pattern[..i], Some(&pattern[i + 1..]))
        }
        _ => (pattern, None),
    };
    let name = name.trim_start_matches('[').trim_end_matches(']');
    if name.is_empty() || wanted.is_some_and(|p| p != "*" && p.parse() != Ok(port)) {
        return false;
    }
    match name.strip_prefix("*.") {
        Some(suffix) => {
            host.len() > suffix.len() + 1 && {
                let (start, end) = host.split_at(host.len() - suffix.len());
                start.ends_with('.') && end.eq_ignore_ascii_case(suffix)
            }
        }
        None => name == "*" || name.eq_ignore_ascii_case(host),
    }
}

type Identity = (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>);

async fn read(path: &str, what: &str) -> Result<Zeroizing<Vec<u8>>> {
    let fail = |e: std::io::Error| {
        let error = Error::from(e);
        Error::new(
            error.code,
            format!("could not read {what}: {}", error.message),
        )
    };
    let size = tokio::fs::metadata(path).await.map_err(fail)?.len();
    if size > MAX_CERT_FILE {
        return Err(Error::invalid(format!("{what} is too large")));
    }
    tokio::fs::read(path)
        .await
        .map(Zeroizing::new)
        .map_err(fail)
}

async fn load_client(own: &ClientCert) -> Result<Identity> {
    let passphrase = own.passphrase.clone().unwrap_or_default();
    if let Some(path) = own.cert.pfx_path.as_deref().filter(|p| !p.is_empty()) {
        let data = read(path, "the client certificate").await?;
        // Deriving the key takes a while.
        return tokio::task::spawn_blocking(move || from_pfx(&data, passphrase.expose()))
            .await
            .map_err(|_| Error::internal("reading the certificate failed"))?;
    }
    let path = |p: &Option<String>| p.clone().filter(|p| !p.is_empty());
    let cert_path = path(&own.cert.cert_path)
        .ok_or_else(|| Error::invalid("the client certificate has no file"))?;
    let cert = read(&cert_path, "the client certificate").await?;
    // One file may have both.
    let key = match path(&own.cert.key_path) {
        Some(path) => read(&path, "the key of the client certificate").await?,
        None => cert.clone(),
    };
    tokio::task::spawn_blocking(move || {
        let chain = CertificateDer::pem_slice_iter(&cert)
            .collect::<Result<Vec<_>, _>>()
            .ok()
            .filter(|c| !c.is_empty())
            .or_else(|| {
                // DER, as in a ".cer" file.
                X509Certificate::from_der(&cert).ok()?;
                Some(vec![CertificateDer::from(cert.to_vec())])
            })
            .ok_or_else(|| Error::invalid("the client certificate is not PEM"))?;
        Ok((chain, crate::pem::private_key(&key, passphrase.expose())?))
    })
    .await
    .map_err(|_| Error::internal("reading the certificate failed"))?
}

fn from_pfx(data: &[u8], passphrase: &str) -> Result<Identity> {
    let archive = p12_keystore::Pkcs12Archive::from_pkcs12(data, passphrase).map_err(|_| {
        Error::new(
            ErrorCode::WrongPassword,
            "could not open the PFX file: wrong passphrase or unsupported format",
        )
    })?;
    let key = archive
        .keys
        .first()
        .ok_or_else(|| Error::invalid("the PFX file has no private key"))?;
    let id = key.local_key_id.as_ref();
    let leaf = archive
        .certs
        .iter()
        .find(|c| id.is_some_and(|id| c.local_key_id.as_deref() == Some(id.as_ref())))
        .or_else(|| archive.certs.first())
        .ok_or_else(|| Error::invalid("the PFX file has no certificate"))?;
    let mut chain = vec![&leaf.cert];
    while let Some(issuer) = archive.certs.iter().map(|c| &c.cert).find(|c| {
        chain
            .last()
            .is_some_and(|last| last.issuer() == c.subject() && last.issuer() != last.subject())
            && !chain.contains(c)
    }) {
        chain.push(issuer);
    }
    Ok((
        chain
            .into_iter()
            .map(|c| CertificateDer::from(c.as_der().to_vec()))
            .collect(),
        PrivatePkcs8KeyDer::from(key.key.as_der().to_vec()).into(),
    ))
}

/// Channel binding "tls-server-end-point" (RFC 5929) in the form NTLM uses.
pub(crate) fn channel_binding(leaf: &[u8]) -> [u8; 16] {
    use md5::Md5;
    use sha2::{Sha384, Sha512};
    let hash = match signature_hash_bits(leaf) {
        384 => Sha384::digest(leaf).to_vec(),
        512 => Sha512::digest(leaf).to_vec(),
        _ => Sha256::digest(leaf).to_vec(),
    };
    let mut data = b"tls-server-end-point:".to_vec();
    data.extend(hash);
    // gss_channel_bindings_struct: both addresses empty, then the data.
    let mut binding = vec![0; 16];
    binding.extend((data.len() as u32).to_le_bytes());
    binding.extend(data);
    Md5::digest(&binding).into()
}

/// For keys of the pool: identifies the settings without keeping them.
pub(crate) fn settings_id(options: &Options, host: &str, port: u16) -> String {
    let mut hash = Sha256::new();
    let mut add = |text: &str| {
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text);
    };
    add(&options.ca_pem);
    add(options
        .trusted
        .get(&address::address(host, port))
        .map_or("", String::as_str));
    if let Some(own) = options
        .client_certs
        .iter()
        .find(|c| matches_host(&c.cert.host, host, port))
    {
        for part in [&own.cert.cert_path, &own.cert.key_path, &own.cert.pfx_path] {
            add(part.as_deref().unwrap_or_default());
        }
        add(own.passphrase.as_ref().map_or("", |p| p.expose()));
    }
    base64::engine::general_purpose::STANDARD.encode(hash.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_the_client_certificate_by_host() {
        for (pattern, yes) in [
            ("api.example.com", true),
            ("API.example.com:8443", true),
            ("api.example.com:443", false),
            ("*.example.com", true),
            ("*.api.example.com", false),
            ("https://api.example.com/", true),
            ("*", true),
            ("example.com", false),
            ("", false),
        ] {
            assert_eq!(
                matches_host(pattern, "api.example.com", 8443),
                yes,
                "{pattern}"
            );
        }
        assert!(matches_host("[::1]:8443", "::1", 8443));
        assert!(matches_host("::1", "::1", 1));
        assert!(!matches_host("*.example.com", "example.com", 1));
        assert!(!matches_host("*.example.com", "badexample.com", 1));
    }
}
