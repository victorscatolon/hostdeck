//! Private keys in PEM or DER, also protected by a passphrase.
use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{BlockModeDecrypt, KeyIvInit};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use md5::{Digest, Md5};
use pkcs8::EncryptedPrivateKeyInfoRef;
use portopus_core::{Error, ErrorCode, Result};
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs1KeyDer, PrivateSec1KeyDer};
use zeroize::Zeroizing;

pub(crate) fn private_key(data: &[u8], passphrase: &str) -> Result<PrivateKeyDer<'static>> {
    let invalid = || Error::invalid("the private key is not in a supported format");
    let text = match std::str::from_utf8(data) {
        Ok(text) if text.contains("-----BEGIN") => text,
        _ => return PrivateKeyDer::try_from(data.to_vec()).map_err(|_| invalid()),
    };
    if let Some(body) = section(text, "ENCRYPTED PRIVATE KEY") {
        need(passphrase)?;
        let der = decode(body)?;
        let key = EncryptedPrivateKeyInfoRef::try_from(der.as_slice())
            .map_err(|_| invalid())?
            .decrypt(passphrase)
            .map_err(|_| wrong())?;
        return Ok(PrivateKeyDer::Pkcs8(key.as_bytes().to_vec().into()));
    }
    for label in ["RSA PRIVATE KEY", "EC PRIVATE KEY"] {
        let Some(body) = section(text, label).filter(|b| b.contains("Proc-Type: 4,ENCRYPTED"))
        else {
            continue;
        };
        need(passphrase)?;
        let der = legacy(body, passphrase)?;
        return Ok(if label.starts_with("RSA") {
            PrivatePkcs1KeyDer::from(der).into()
        } else {
            PrivateSec1KeyDer::from(der).into()
        });
    }
    PrivateKeyDer::from_pem_slice(data).map_err(|_| invalid())
}

fn need(passphrase: &str) -> Result<()> {
    if passphrase.is_empty() {
        return Err(Error::new(
            ErrorCode::WrongPassword,
            "the private key needs a passphrase",
        ));
    }
    Ok(())
}

fn wrong() -> Error {
    Error::new(
        ErrorCode::WrongPassword,
        "wrong passphrase for the private key, or unsupported encryption",
    )
}

fn section<'a>(text: &'a str, label: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(&format!("-----BEGIN {label}-----"))?;
    rest.split_once(&format!("-----END {label}-----"))
        .map(|(body, _)| body)
}

fn decode(body: &str) -> Result<Zeroizing<Vec<u8>>> {
    let compact: Zeroizing<String> =
        Zeroizing::new(body.chars().filter(|c| !c.is_whitespace()).collect());
    STANDARD
        .decode(compact.as_bytes())
        .map(Zeroizing::new)
        .map_err(|_| Error::invalid("the private key is not valid PEM"))
}

/// Format OpenSSL wrote before PKCS#8: AES or 3DES in CBC, key derived with MD5.
fn legacy(body: &str, passphrase: &str) -> Result<Vec<u8>> {
    let info = body
        .lines()
        .find_map(|l| l.trim().strip_prefix("DEK-Info:"))
        .ok_or_else(wrong)?;
    let (cipher, iv) = info.trim().split_once(',').ok_or_else(wrong)?;
    let iv = hex(iv.trim())
        .filter(|iv| iv.len() >= 8)
        .ok_or_else(wrong)?;
    let content = body
        .replace("\r\n", "\n")
        .split_once("\n\n")
        .map(|(_, content)| content.to_owned())
        .ok_or_else(wrong)?;
    let data = decode(&content)?;
    let size = match cipher {
        "AES-128-CBC" => 16,
        "AES-192-CBC" | "DES-EDE3-CBC" => 24,
        "AES-256-CBC" => 32,
        _ => return Err(wrong()),
    };
    let mut key = Zeroizing::new(Vec::new());
    let mut last = Vec::new();
    while key.len() < size {
        let mut hash = Md5::new();
        hash.update(&last);
        hash.update(passphrase);
        hash.update(&iv[..8]);
        last = hash.finalize().to_vec();
        key.extend(&last);
    }
    let key = &key[..size];
    macro_rules! open {
        ($cipher:ty) => {
            cbc::Decryptor::<$cipher>::new_from_slices(key, &iv)
                .map_err(|_| wrong())?
                .decrypt_padded_vec::<Pkcs7>(&data)
                .map_err(|_| wrong())
        };
    }
    match cipher {
        "AES-128-CBC" => open!(aes::Aes128),
        "AES-192-CBC" => open!(aes::Aes192),
        "AES-256-CBC" => open!(aes::Aes256),
        _ => open!(des::TdesEde3),
    }
}

pub(crate) fn hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

pub(crate) fn to_hex(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made by `openssl ec -aes256` and the others, from a key made only for this.
    #[test]
    fn opens_the_old_format_of_openssl() {
        let plain = hex("307702010104203f3cee1b5f13d729212e154e1971ac299f88989dfab662285835cfeb6fedfecaa00a06082a8648ce3d030107a144034200042b0dd8069ece364f108f64ab4d64cc758748b1c34099b6f886998f6eec218310fab9ddcefb65d47b791abdada9f3f9c52c895c571fb3a53e94143e22ac5a5e4b").unwrap();
        for pem in [
            "
-----BEGIN EC PRIVATE KEY-----
Proc-Type: 4,ENCRYPTED
DEK-Info: AES-256-CBC,62DF1F7CDC18A2B1A9D853C4AB51EA13

uB2aofeFtOB2rUu+KZucCjisv9aPm8H4vZbBZjg5k8NHECQskdTy4OHdg7S0O/dQ
5dAbzyB1f9t+GrTb5HHPnkF40I6sGHKN9X7WOUv/OYl15hh8H/3KTzXSDJCcrOoq
02foDz74qC5UTmL4XAyaYV2ElPrXuHdsYe+eEPOI0lg=
-----END EC PRIVATE KEY-----
",
            "
-----BEGIN EC PRIVATE KEY-----
Proc-Type: 4,ENCRYPTED
DEK-Info: AES-128-CBC,C2DF2763C5A2AC73B94C01B9289FCE81

BA/7pRPWwZi8O+/s7lfKksY6MlCPhXguz2t/3a5oPDDOHjOxPv65WicJJlTdnmyC
iwfNYwWBqULmuGsv6rKlErl+miiA1nLc88mvuQEtQMSIVV7D+G70nZ7oCYV4hG2g
Yq1sS3ag6kAfJpI/vRPM8QSiECzmGNd3snlo91U8Cao=
-----END EC PRIVATE KEY-----
",
            "
-----BEGIN EC PRIVATE KEY-----
Proc-Type: 4,ENCRYPTED
DEK-Info: DES-EDE3-CBC,0E86CBAF42991F6D

UXrX8NLT2hjsCi2NkRwbdB/kYDBLGEKZxrHyBc6IUe+rHjS9lZYVhAxcS3ypzS7z
kpGOCpKbE375T4rQQX/zXE2CvuFpEX1acs/5Po8iU8XIF79F/xF2NkB3K7kTBeb3
nS0DT5uCcK8Ln0Riev9K6mZTbw/vM3S/+TGKk4hdwQg=
-----END EC PRIVATE KEY-----
",
        ] {
            let pem = pem.trim();
            let key = private_key(pem.as_bytes(), "hunter2").unwrap();
            assert_eq!(key.secret_der(), plain);
            for bad in ["", "other"] {
                let error = private_key(pem.as_bytes(), bad).unwrap_err();
                assert_eq!(error.code, ErrorCode::WrongPassword);
            }
        }
    }
}
