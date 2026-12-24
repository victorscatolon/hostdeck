use hostdeck_core::ssh::HostKeyInfo;
use hostdeck_core::{Error, ErrorCode, Result};
use russh::keys::{Algorithm, EcdsaCurve, HashAlg, PublicKey};
use russh::{Preferred, kex};
use std::borrow::Cow;

pub(crate) fn info(address: &str, port: u16, key: &PublicKey) -> Result<HostKeyInfo> {
    let public_key = key
        .to_openssh()
        .map_err(|_| Error::internal("could not encode the server key"))?;
    Ok(HostKeyInfo {
        address: address.to_owned(),
        port,
        algorithm: key.algorithm().to_string(),
        fingerprint: fingerprint(key),
        public_key,
    })
}

pub(crate) fn parse_known(keys: &[String]) -> Result<Vec<PublicKey>> {
    keys.iter()
        .map(|k| {
            // Ignorar uma chave ilegível transformaria um host conhecido em desconhecido.
            PublicKey::from_openssh(k)
                .map_err(|_| Error::new(ErrorCode::Corrupted, "a saved server key is unreadable"))
        })
        .collect()
}

fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

#[derive(Debug)]
pub(crate) enum Verdict {
    Known,
    Unknown,
    Changed(Error),
}

pub(crate) fn check(address: &str, port: u16, known: &[PublicKey], offered: &PublicKey) -> Verdict {
    if known.iter().any(|k| k.key_data() == offered.key_data()) {
        return Verdict::Known;
    }
    let Some(expected) = known
        .iter()
        .find(|k| k.algorithm() == offered.algorithm())
        .or(known.first())
    else {
        return Verdict::Unknown;
    };
    Verdict::Changed(
        Error::new(
            ErrorCode::HostKeyChanged,
            format!("the server key of {address}:{port} does not match the saved one"),
        )
        .with_detail(format!(
            "expected {} {}\nreceived {} {}",
            expected.algorithm(),
            fingerprint(expected),
            offered.algorithm(),
            fingerprint(offered)
        )),
    )
}

/// Algoritmos oferecidos ao servidor. Os das chaves já conhecidas vêm primeiro: quando o servidor
/// tem várias chaves, a apresentada é a que sabemos verificar. SHA-1 fica de fora.
pub(crate) fn preferred(known: &[PublicKey]) -> Preferred {
    let ecdsa = |curve| Algorithm::Ecdsa { curve };
    let rsa = |hash| Algorithm::Rsa { hash: Some(hash) };
    let mut key = vec![
        Algorithm::Ed25519,
        ecdsa(EcdsaCurve::NistP256),
        ecdsa(EcdsaCurve::NistP384),
        ecdsa(EcdsaCurve::NistP521),
        rsa(HashAlg::Sha512),
        rsa(HashAlg::Sha256),
    ];
    // Ordenação estável: preserva a preferência dentro de cada grupo.
    key.sort_by_key(|a| {
        !known.iter().any(|k| {
            let k = k.algorithm();
            k == *a || (k.is_rsa() && a.clone().is_rsa())
        })
    });
    let mut kex = Preferred::DEFAULT.kex.into_owned();
    kex.extend([
        kex::ECDH_SHA2_NISTP256,
        kex::ECDH_SHA2_NISTP384,
        kex::ECDH_SHA2_NISTP521,
    ]);
    Preferred {
        key: Cow::Owned(key),
        kex: Cow::Owned(kex),
        ..Preferred::DEFAULT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ED: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ a";
    const ED2: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIA6rWI3G1sz07DnfFlrouTcysQlj2P+jpNSOEWD9OJ3X b";
    const EC: &str = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBHwf2HMM5TRXvo2SQJjsNkiDD5KqiiNjrGVv3UUh+mMT5RHxiRtOnlqvjhQtBq0VpmpCV/PwUdhOig4vkbqAcEc= c";

    fn key(s: &str) -> PublicKey {
        PublicKey::from_openssh(s).unwrap()
    }

    #[test]
    fn verdicts() {
        assert!(matches!(check("h", 22, &[], &key(ED)), Verdict::Unknown));
        // O comentário da chave não conta.
        let same = key(&ED.replace(" a", " outro"));
        assert!(matches!(check("h", 22, &[same], &key(ED)), Verdict::Known));
        let Verdict::Changed(e) = check("h", 22, &[key(ED)], &key(ED2)) else {
            panic!("deveria bloquear")
        };
        assert_eq!(e.code, ErrorCode::HostKeyChanged);
        assert_eq!(e.detail.unwrap().matches("SHA256:").count(), 2);
    }

    #[test]
    fn other_algorithm_for_known_host_is_blocked() {
        assert!(matches!(
            check("h", 22, &[key(ED)], &key(EC)),
            Verdict::Changed(_)
        ));
    }

    #[test]
    fn known_algorithm_is_negotiated_first() {
        assert_eq!(preferred(&[]).key[0], Algorithm::Ed25519);
        assert_eq!(preferred(&[key(EC)]).key[0], key(EC).algorithm());
        assert!(
            preferred(&[])
                .key
                .iter()
                .all(|a| *a != Algorithm::Rsa { hash: None })
        );
    }

    #[test]
    fn unreadable_saved_key_fails_closed() {
        assert!(parse_known(&["lixo".into()]).is_err());
    }
}
