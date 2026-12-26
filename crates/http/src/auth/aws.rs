//! AWS Signature Version 4, in the header or in the query.
use super::crypto::{Hash, digest, hmac};
use super::{Subject, find, flag, given, has, param};
use crate::address::encode_component;
use crate::pem::to_hex;
use crate::{Auth, date};
use percent_encoding::percent_decode_str;
use portopus_core::{Error, Result};
use sha2::Sha256;

pub(super) async fn apply(auth: &Auth, to: &mut Subject<'_>, now: u64) -> Result<()> {
    let key = given(auth, "accessKey").ok_or_else(|| Error::invalid("AWS needs an access key"))?;
    let host = to.target.host.clone();
    let (guessed_service, guessed_region) = guess(&host);
    let region = given(auth, "region")
        .or(guessed_region)
        .unwrap_or("us-east-1");
    let service = given(auth, "service")
        .or(guessed_service)
        .unwrap_or("execute-api");
    let token = given(auth, "sessionToken");
    let in_query = flag(auth, "addAuthDataToQuery", false);
    let s3 = service == "s3";
    let own_date = find(to.headers, "X-Amz-Date").map(str::to_owned);
    let time = own_date.clone().unwrap_or_else(|| date::compact(now));
    let day = time
        .get(..8)
        .ok_or_else(|| Error::invalid("invalid X-Amz-Date"))?;
    let scope = format!("{day}/{region}/{service}/aws4_request");

    let payload = match find(to.headers, "X-Amz-Content-Sha256") {
        Some(value) => value.to_owned(),
        None if s3 && in_query => "UNSIGNED-PAYLOAD".into(),
        None => to_hex(to.payload.hash::<Sha256>().await?),
    };
    if !in_query {
        if own_date.is_none() {
            to.headers.push(("X-Amz-Date".into(), time.clone()));
        }
        if s3 && !has(to.headers, "X-Amz-Content-Sha256") {
            to.headers
                .push(("X-Amz-Content-Sha256".into(), payload.clone()));
        }
        if let Some(token) = token
            && !has(to.headers, "X-Amz-Security-Token")
        {
            to.headers
                .push(("X-Amz-Security-Token".into(), token.to_owned()));
        }
    }
    let mut signed: Vec<(String, String)> = Vec::new();
    for (name, value) in to.headers.iter() {
        let name = name.to_ascii_lowercase();
        if !(matches!(name.as_str(), "host" | "content-type" | "content-md5")
            || name.starts_with("x-amz-"))
        {
            continue;
        }
        let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
        match signed.iter_mut().find(|(n, _)| *n == name) {
            Some((_, all)) => {
                all.push(',');
                all.push_str(&value);
            }
            None => signed.push((name, value)),
        }
    }
    if !signed.iter().any(|(n, _)| n == "host") {
        signed.push(("host".into(), to.target.authority()));
    }
    signed.sort();
    let names = signed
        .iter()
        .map(|(n, _)| n.as_str())
        .collect::<Vec<_>>()
        .join(";");
    if in_query {
        let mut add = |name: &str, value: &str| to.target.add_query(name, value);
        add("X-Amz-Algorithm", "AWS4-HMAC-SHA256");
        add("X-Amz-Credential", &format!("{key}/{scope}"));
        add("X-Amz-Date", &time);
        if s3 {
            add("X-Amz-Expires", "86400");
        }
        if let Some(token) = token {
            add("X-Amz-Security-Token", token);
        }
        add("X-Amz-SignedHeaders", &names);
    }

    let headers: String = signed.iter().map(|(n, v)| format!("{n}:{v}\n")).collect();
    let canonical = format!(
        "{}\n{}\n{}\n{headers}\n{names}\n{payload}",
        to.method,
        canonical_path(to.target.path_only(), s3),
        canonical_query(to.target.query()),
    );
    let text = format!(
        "AWS4-HMAC-SHA256\n{time}\n{scope}\n{}",
        to_hex(digest(Hash::Sha256, canonical.as_bytes()))
    );
    let mut secret =
        zeroize::Zeroizing::new(format!("AWS4{}", param(auth, "secretKey").trim()).into_bytes());
    for part in [day, region, service, "aws4_request"] {
        secret = zeroize::Zeroizing::new(hmac(Hash::Sha256, &secret, part.as_bytes())?);
    }
    let signature = to_hex(hmac(Hash::Sha256, &secret, text.as_bytes())?);
    to.masks.add(&signature);
    if in_query {
        to.target.add_query("X-Amz-Signature", &signature);
    } else {
        to.authorization(format!(
            "AWS4-HMAC-SHA256 Credential={key}/{scope}, SignedHeaders={names}, Signature={signature}"
        ));
    }
    Ok(())
}

/// "service.region.amazonaws.com", also with something before.
fn guess(host: &str) -> (Option<&str>, Option<&str>) {
    let Some(rest) = host
        .strip_suffix(".amazonaws.com")
        .or_else(|| host.strip_suffix(".amazonaws.com.cn"))
    else {
        return (None, None);
    };
    let parts: Vec<&str> = rest.split('.').collect();
    let is_region =
        |s: &str| s.matches('-').count() >= 2 && s.ends_with(|c: char| c.is_ascii_digit());
    match parts.as_slice() {
        [.., service, region] if is_region(region) => (Some(service), Some(region)),
        [.., service] => (Some(service), None),
        [] => (None, None),
    }
}

/// S3 signs the path as it goes on the wire; the others normalize it and encode it once more.
fn canonical_path(path: &str, s3: bool) -> String {
    let decode = |s: &str| percent_decode_str(s).collect::<Vec<u8>>();
    let encode = |bytes: &[u8]| -> String {
        bytes
            .iter()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    (*b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    if s3 {
        return path
            .split('/')
            .map(|s| encode(&decode(s)))
            .collect::<Vec<_>>()
            .join("/");
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let mut out: String = parts
        .iter()
        .map(|p| format!("/{}", encode(encode(&decode(p)).as_bytes())))
        .collect();
    if out.is_empty() || path.ends_with('/') || path.ends_with("/.") || path.ends_with("/..") {
        out.push('/');
    }
    out
}

fn canonical_query(query: &str) -> String {
    let recode =
        |s: &str| encode_component(&percent_decode_str(&s.replace('+', " ")).decode_utf8_lossy());
    let mut pairs: Vec<(String, String)> = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (key, value) = p.split_once('=').unwrap_or((p, ""));
            (recode(key), recode(value))
        })
        .collect();
    pairs.sort();
    pairs
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Sample, auth};
    use super::*;
    use portopus_core::api::ApiAuthKind;

    const TIME: u64 = 1_440_938_160;

    async fn signature(method: &str, url: &str, headers: &[(&str, &str)], body: &str) -> String {
        let auth = auth(
            ApiAuthKind::AwsV4,
            &[
                ("accessKey", "AKIDEXAMPLE"),
                ("secretKey", "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY"),
                ("region", "us-east-1"),
                ("service", "service"),
            ],
        );
        let mut s = Sample::new(method, url, headers, body).await;
        apply(&auth, &mut s.subject(), TIME).await.unwrap();
        s.header("authorization")
            .rsplit_once('=')
            .unwrap()
            .1
            .to_owned()
    }

    // The suite published by AWS (aws-sig-v4-test-suite).
    #[tokio::test]
    async fn aws_test_suite() {
        let base = "https://example.amazonaws.com";
        for (name, method, path, signed) in [
            (
                "get-vanilla",
                "GET",
                "/",
                "5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31",
            ),
            (
                "get-vanilla-query-order-key-case",
                "GET",
                "/?Param2=value2&Param1=value1",
                "b97d918cfa904a5beff61c982a1b6f458b799221646efd99d3219ec94cdf2500",
            ),
            (
                "get-unreserved",
                "GET",
                "/-._~0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz",
                "07ef7494c76fa4850883e2b006601f940f8a34d404d0cfa977f52a65bbf5f24f",
            ),
            (
                "post-vanilla",
                "POST",
                "/",
                "5da7c1a2acd57cee7505fc6676e4e544621c30862966e37dddb68e92efbe5d6b",
            ),
            (
                "get-slashes",
                "GET",
                "//example//",
                "9a624bd73a37c9a373b5312afbebe7a714a789de108f0bdfe846570885f57e84",
            ),
        ] {
            assert_eq!(
                signature(method, &format!("{base}{path}"), &[], "").await,
                signed,
                "{name}"
            );
        }
        let form = signature(
            "POST",
            base,
            &[("Content-Type", "application/x-www-form-urlencoded")],
            "Param1=value1",
        )
        .await;
        assert_eq!(
            form,
            "ff11897932ad3f4e8b18135d722051e5ac45fc38421b1da7b9d196a0fe09473a"
        );
    }

    // "Authenticating requests: query parameters", in the S3 documentation.
    #[tokio::test]
    async fn presigned_s3() {
        let auth = auth(
            ApiAuthKind::AwsV4,
            &[
                ("accessKey", "AKIAIOSFODNN7EXAMPLE"),
                ("secretKey", "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
                ("addAuthDataToQuery", "true"),
                ("service", "s3"),
            ],
        );
        let mut s = Sample::new(
            "GET",
            "https://examplebucket.s3.amazonaws.com/test.txt",
            &[],
            "",
        )
        .await;
        apply(&auth, &mut s.subject(), 1_369_353_600).await.unwrap();
        assert!(
            s.target.path.ends_with(
                "&X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"
            ),
            "{}",
            s.target.path
        );
    }

    #[test]
    fn guesses_from_the_host() {
        assert_eq!(
            guess("sqs.eu-west-1.amazonaws.com"),
            (Some("sqs"), Some("eu-west-1"))
        );
        assert_eq!(
            guess("x.execute-api.us-east-2.amazonaws.com"),
            (Some("execute-api"), Some("us-east-2"))
        );
        assert_eq!(guess("iam.amazonaws.com"), (Some("iam"), None));
        assert_eq!(guess("example.com"), (None, None));
    }
}
