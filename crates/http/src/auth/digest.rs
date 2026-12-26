//! HTTP Digest (RFC 7616 and 2617).
use super::challenge::{Challenge, parse};
use super::{Subject, flag, given, param};
use crate::Auth;
use crate::pem::to_hex;
use md5::Md5;
use portopus_core::api::ApiAuthKind;
use portopus_core::{Error, ErrorCode, Result};
use sha2::digest::Digest as Hasher;
use sha2::{Sha256, Sha512_256};
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

/// Servers and users remembered at the same time.
const MAX_SEEN: usize = 200;

#[derive(Debug, Clone, PartialEq)]
struct Session {
    realm: String,
    nonce: String,
    opaque: Option<String>,
    /// As the server wrote it; `None` when it did not.
    algorithm: Option<String>,
    qop: Option<&'static str>,
    userhash: bool,
    /// Times this nonce was used.
    count: u32,
}

/// Challenges already seen, so that the next request brings the answer at once.
#[derive(Default)]
pub(crate) struct Digests(Mutex<HashMap<String, Session>>);

impl Digests {
    fn key(auth: &Auth, to: &Subject<'_>) -> String {
        to_hex(Sha256::digest(format!(
            "{}\n{}\n{}",
            to.target.origin(),
            param(auth, "username"),
            param(auth, "password")
        )))
    }

    /// Before sending: only when the challenge is known.
    pub async fn prepare(&self, auth: &Auth, to: &mut Subject<'_>) -> Result<()> {
        if auth.kind != ApiAuthKind::Digest {
            return Ok(());
        }
        let key = Self::key(auth, to);
        let known = {
            let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            seen.get_mut(&key).map(|s| {
                s.count = s.count.saturating_add(1);
                s.clone()
            })
        };
        let session = match known {
            Some(session) => session,
            None => match (given(auth, "nonce"), given(auth, "realm")) {
                (Some(nonce), Some(realm)) => Session {
                    realm: realm.into(),
                    nonce: nonce.into(),
                    opaque: given(auth, "opaque").map(str::to_owned),
                    algorithm: given(auth, "algorithm").map(str::to_owned),
                    qop: given(auth, "qop").and_then(choose_qop),
                    userhash: false,
                    count: given(auth, "nonceCount")
                        .and_then(|c| u32::from_str_radix(c, 16).ok())
                        .unwrap_or(1),
                },
                _ => return Ok(()),
            },
        };
        let own = given(auth, "clientNonce").map(str::to_owned);
        let cnonce = match own {
            Some(own) => own,
            None => super::nonce()?,
        };
        let value = answer(auth, to, &session, &cnonce).await?;
        to.authorization(value);
        Ok(())
    }

    /// After a 401. `true` if it is worth sending again.
    pub fn challenged<'a>(
        &self,
        auth: &Auth,
        to: &Subject<'_>,
        headers: impl IntoIterator<Item = &'a str>,
        answered: bool,
    ) -> Result<bool> {
        if auth.kind != ApiAuthKind::Digest || flag(auth, "disableRetryRequest", false) {
            return Ok(false);
        }
        let challenges: Vec<Challenge> = parse(headers)
            .into_iter()
            .filter(|c| c.scheme == "digest" && c.get("nonce").is_some())
            .collect();
        let Some(first) = challenges.first() else {
            return Ok(false);
        };
        let chosen = challenges
            .iter()
            .find(|c| Algorithm::parse(c.get("algorithm")).is_some())
            .ok_or_else(|| {
                Error::new(
                    ErrorCode::Unsupported,
                    "the server asks for a Digest algorithm that is not supported",
                )
                .with_detail(first.get("algorithm").unwrap_or_default())
            })?;
        let stale = chosen
            .get("stale")
            .is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let key = Self::key(auth, to);
        let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let nonce = chosen.get("nonce").unwrap_or_default();
        if answered
            && let Some(used) = seen.remove(&key)
            // A fresh answer was refused: the user or the password is wrong.
            && ((used.count <= 1 && !stale) || used.nonce == nonce)
        {
            return Ok(false);
        }
        if seen.len() >= MAX_SEEN {
            seen.clear();
        }
        seen.insert(
            key,
            Session {
                realm: chosen.get("realm").unwrap_or_default().into(),
                nonce: nonce.into(),
                opaque: chosen.get("opaque").map(str::to_owned),
                algorithm: chosen.get("algorithm").map(str::to_owned),
                qop: match chosen.get("qop") {
                    None => None,
                    Some(offered) => Some(choose_qop(offered).ok_or_else(|| {
                        Error::new(
                            ErrorCode::Unsupported,
                            "the server asks for a Digest protection that is not supported",
                        )
                    })?),
                },
                userhash: chosen
                    .get("userhash")
                    .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                count: 0,
            },
        );
        Ok(true)
    }
}

fn choose_qop(offered: &str) -> Option<&'static str> {
    let has = |name: &str| {
        offered
            .split(',')
            .any(|q| q.trim().eq_ignore_ascii_case(name))
    };
    if has("auth") {
        Some("auth")
    } else {
        has("auth-int").then_some("auth-int")
    }
}

#[derive(Clone, Copy)]
enum Algorithm {
    Md5,
    Sha256,
    Sha512_256,
}

impl Algorithm {
    /// And whether it is one of the "-sess" kind.
    fn parse(name: Option<&str>) -> Option<(Self, bool)> {
        let name = name.unwrap_or("MD5").to_ascii_uppercase();
        let (name, session) = match name.strip_suffix("-SESS") {
            Some(name) => (name, true),
            None => (name.as_str(), false),
        };
        let kind = match name {
            "MD5" => Self::Md5,
            "SHA-256" => Self::Sha256,
            "SHA-512-256" => Self::Sha512_256,
            _ => return None,
        };
        Some((kind, session))
    }
    fn hash(self, text: &str) -> String {
        match self {
            Self::Md5 => to_hex(Md5::digest(text)),
            Self::Sha256 => to_hex(Sha256::digest(text)),
            Self::Sha512_256 => to_hex(Sha512_256::digest(text)),
        }
    }
}

async fn answer(auth: &Auth, to: &Subject<'_>, session: &Session, cnonce: &str) -> Result<String> {
    let (algorithm, sess) = Algorithm::parse(session.algorithm.as_deref()).ok_or_else(|| {
        Error::new(
            ErrorCode::Unsupported,
            "this Digest algorithm is not supported",
        )
    })?;
    let hash = |text: String| algorithm.hash(&text);
    let (user, password) = (param(auth, "username"), param(auth, "password"));
    let Session { realm, nonce, .. } = session;
    let uri = &to.target.path;
    let mut a1 = hash(format!("{user}:{realm}:{password}"));
    if sess {
        a1 = hash(format!("{a1}:{nonce}:{cnonce}"));
    }
    let a2 = if session.qop == Some("auth-int") {
        let body = match algorithm {
            Algorithm::Md5 => to_hex(to.payload.hash::<Md5>().await?),
            Algorithm::Sha256 => to_hex(to.payload.hash::<Sha256>().await?),
            Algorithm::Sha512_256 => to_hex(to.payload.hash::<Sha512_256>().await?),
        };
        hash(format!("{}:{uri}:{body}", to.method))
    } else {
        hash(format!("{}:{uri}", to.method))
    };
    let count = format!("{:08x}", session.count.max(1));
    let response = match session.qop {
        Some(qop) => hash(format!("{a1}:{nonce}:{count}:{cnonce}:{qop}:{a2}")),
        None => hash(format!("{a1}:{nonce}:{a2}")),
    };
    let quote = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
    let shown = if session.userhash {
        hash(format!("{user}:{realm}"))
    } else {
        quote(user)
    };
    let mut out = format!(
        "Digest username=\"{shown}\", realm=\"{}\", nonce=\"{}\", uri=\"{uri}\", response=\"{response}\"",
        quote(realm),
        quote(nonce)
    );
    if let Some(name) = &session.algorithm {
        out.push_str(&format!(", algorithm={name}"));
    }
    if let Some(qop) = session.qop {
        out.push_str(&format!(", qop={qop}, nc={count}"));
    }
    if session.qop.is_some() || sess {
        out.push_str(&format!(", cnonce=\"{}\"", quote(cnonce)));
    }
    if let Some(opaque) = &session.opaque {
        out.push_str(&format!(", opaque=\"{}\"", quote(opaque)));
    }
    if session.userhash {
        out.push_str(", userhash=true");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Sample, auth};
    use super::*;

    async fn response(
        challenge: &str,
        user: &str,
        password: &str,
        cnonce: &str,
        url: &str,
    ) -> String {
        let auth = auth(
            ApiAuthKind::Digest,
            &[
                ("username", user),
                ("password", password),
                ("clientNonce", cnonce),
            ],
        );
        let digests = Digests::default();
        let mut s = Sample::new("GET", url, &[], "").await;
        assert!(
            digests
                .challenged(&auth, &s.subject(), [challenge], false)
                .unwrap()
        );
        digests.prepare(&auth, &mut s.subject()).await.unwrap();
        s.header("authorization").to_owned()
    }

    // RFC 7616, 3.9.1, and RFC 2617, 3.5.
    #[tokio::test]
    async fn rfc_examples() {
        let url = "http://www.example.org/dir/index.html";
        let params = r#"realm="http-auth@example.org", qop="auth, auth-int", nonce="7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v", opaque="FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS""#;
        let cnonce = "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ";
        for (algorithm, expected) in [
            ("MD5", "8ca523f5e9506fed4657c9700eebdbec"),
            (
                "SHA-256",
                "753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1",
            ),
        ] {
            let value = response(
                &format!("Digest algorithm={algorithm}, {params}"),
                "Mufasa",
                "Circle of Life",
                cnonce,
                url,
            )
            .await;
            assert!(
                value.contains(&format!("response=\"{expected}\"")),
                "{value}"
            );
            assert!(value.contains("nc=00000001"));
        }
        let value = response(
            r#"Digest realm="testrealm@host.com", qop="auth,auth-int", nonce="dcd98b7102dd2f0e8b11d0f600bfb0c093", opaque="5ccc069c403ebaf9f0171e9517f40e41""#,
            "Mufasa", "Circle Of Life", "0a4f113b", "http://www.nowhere.org/dir/index.html",
        ).await;
        assert!(value.contains("response=\"6629fae49393a05397450978507c4ef1\""));
        assert!(!value.contains("algorithm"));
    }

    #[tokio::test]
    async fn counts_and_gives_up() {
        let auth = auth(ApiAuthKind::Digest, &[("username", "u"), ("password", "p")]);
        let digests = Digests::default();
        let challenge = r#"Digest realm="r", nonce="n1", qop="auth""#;
        let mut s = Sample::new("GET", "http://h/", &[], "").await;
        digests.prepare(&auth, &mut s.subject()).await.unwrap();
        assert_eq!(s.header("authorization"), "");
        assert!(
            digests
                .challenged(&auth, &s.subject(), [challenge], false)
                .unwrap()
        );
        for count in ["nc=00000001", "nc=00000002"] {
            let mut s = Sample::new("GET", "http://h/", &[], "").await;
            digests.prepare(&auth, &mut s.subject()).await.unwrap();
            assert!(s.header("authorization").contains(count));
        }
        // Expired after some use: worth another try, with the new nonce.
        let next = r#"Digest realm="r", nonce="n2", qop="auth", stale=true"#;
        assert!(
            digests
                .challenged(&auth, &s.subject(), [next], true)
                .unwrap()
        );
        digests.prepare(&auth, &mut s.subject()).await.unwrap();
        let last = r#"Digest realm="r", nonce="n3", qop="auth""#;
        assert!(
            !digests
                .challenged(&auth, &s.subject(), [last], true)
                .unwrap()
        );
        let odd = r#"Digest realm="r", nonce="n", algorithm="ROT13""#;
        assert!(
            digests
                .challenged(&auth, &s.subject(), [odd], false)
                .is_err()
        );
    }
}
