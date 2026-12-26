//! Address of a request, kept as close to what was typed as the protocol allows.
use percent_encoding::percent_decode_str;
use portopus_core::{Error, ErrorCode, Result, Secret};
use std::borrow::Cow;
use std::fmt::Write as _;
use std::net::IpAddr;
use url::{Host, Url};

const MAX_URL: usize = 1 << 20;

#[derive(Debug, Clone)]
pub(crate) struct Target {
    /// As typed: "http", "https", "ws", "wss", "grpc" or "grpcs".
    pub scheme: String,
    pub tls: bool,
    /// IPv6 without the brackets.
    pub host: String,
    pub port: u16,
    /// Path and query, as they go on the wire.
    pub path: String,
    /// User and password of the address itself.
    pub user: Option<(String, Secret)>,
}

impl Target {
    /// `tls` decides the scheme when there is none.
    pub fn parse(input: &str, encode: bool, tls: Option<bool>) -> Result<Self> {
        let input = input.trim();
        if input.is_empty() {
            return Err(Error::invalid("the address is empty"));
        }
        if input.len() > MAX_URL {
            return Err(Error::invalid("the address is too long"));
        }
        let (scheme, rest) = match split_scheme(input) {
            Some((scheme, rest)) => (Some(scheme.to_ascii_lowercase()), rest),
            None => (None, input.strip_prefix("//").unwrap_or(input)),
        };
        let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        let (user, host_port) = match authority.rsplit_once('@') {
            Some((user, host)) => (Some(user), host),
            None => (None, authority),
        };
        let (host, port) = split_port(host_port)?;
        if host.is_empty() {
            return Err(Error::invalid("the address has no host"));
        }
        let host =
            match Host::parse(host).map_err(|_| Error::invalid("invalid host in the address"))? {
                Host::Domain(name) => name,
                Host::Ipv4(ip) => ip.to_string(),
                Host::Ipv6(ip) => ip.to_string(),
            };
        let scheme = scheme.unwrap_or_else(|| {
            let tls = tls.unwrap_or_else(|| !is_private(&host));
            if tls { "https" } else { "http" }.into()
        });
        let tls = match scheme.as_str() {
            "http" | "ws" | "grpc" => false,
            "https" | "wss" | "grpcs" => true,
            _ => {
                return Err(Error::new(
                    ErrorCode::Unsupported,
                    "only http, https, ws, wss, grpc and grpcs addresses are supported",
                ));
            }
        };
        let tail = tail.split_once('#').map_or(tail, |(before, _)| before);
        let path = match tail.chars().next() {
            Some('/') => tail.to_owned(),
            Some('\\') => format!("/{}", &tail[1..]),
            _ => format!("/{tail}"),
        };
        let user = user.map(|user| {
            let (name, password) = user.split_once(':').unwrap_or((user, ""));
            let decode = |s: &str| percent_decode_str(s).decode_utf8_lossy().into_owned();
            (decode(name), Secret::new(decode(password)))
        });
        Ok(Self {
            tls,
            port: port.unwrap_or(if tls { 443 } else { 80 }),
            path: if encode {
                encode_path(&path)
            } else {
                protect(&path)
            },
            scheme,
            host,
            user,
        })
    }

    /// `location` relative to this address. `None` if it is not for this engine, like "myapp://".
    pub fn join(&self, location: &str) -> Option<Self> {
        let base = Url::parse(&format!("{}{}", self.origin(), self.path)).ok()?;
        let next = base.join(location.trim()).ok()?;
        matches!(next.scheme(), "http" | "https")
            .then(|| Self::parse(next.as_str(), true, None).ok())
            .flatten()
    }

    pub fn is_default_port(&self) -> bool {
        self.port == if self.tls { 443 } else { 80 }
    }

    /// "host", or "host:port" when it is not the one of the scheme.
    pub fn authority(&self) -> String {
        if self.is_default_port() {
            bracketed(&self.host).into_owned()
        } else {
            self.address()
        }
    }

    /// Always with the port. It is the key of the approved certificates.
    pub fn address(&self) -> String {
        address(&self.host, self.port)
    }

    /// Always "http" or "https".
    pub fn origin(&self) -> String {
        let scheme = if self.tls { "https" } else { "http" };
        format!("{scheme}://{}", self.authority())
    }

    pub fn same_origin(&self, other: &Self) -> bool {
        self.tls == other.tls && self.port == other.port && self.host == other.host
    }

    /// Without user and password.
    pub fn url(&self) -> String {
        format!("{}://{}{}", self.scheme, self.authority(), self.path)
    }

    pub fn query(&self) -> &str {
        self.path.split_once('?').map_or("", |(_, query)| query)
    }

    pub fn path_only(&self) -> &str {
        self.path
            .split_once('?')
            .map_or(&self.path, |(path, _)| path)
    }

    pub fn add_query(&mut self, key: &str, value: &str) {
        self.path.push_str(match self.path.split_once('?') {
            None => "?",
            Some((_, "")) => "",
            Some(_) => "&",
        });
        self.path.push_str(&encode_component(key));
        self.path.push('=');
        self.path.push_str(&encode_component(value));
    }

    pub fn is_loopback(&self) -> bool {
        is_loopback(&self.host)
    }
}

pub(crate) fn address(host: &str, port: u16) -> String {
    format!("{}:{port}", bracketed(host))
}

fn bracketed(host: &str) -> Cow<'_, str> {
    if host.contains(':') {
        Cow::Owned(format!("[{host}]"))
    } else {
        Cow::Borrowed(host)
    }
}

fn split_scheme(input: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = input.split_once("://")?;
    let mut chars = scheme.chars();
    (chars.next()?.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)))
    .then_some((scheme, rest))
}

fn split_port(input: &str) -> Result<(&str, Option<u16>)> {
    let after = input.rfind(']').map_or(0, |i| i + 1);
    let Some(colon) = input[after..].find(':').map(|i| i + after) else {
        return Ok((input, None));
    };
    let port = &input[colon + 1..];
    let port = match port {
        "" => None,
        _ => Some(
            port.parse()
                .ok()
                .filter(|p| *p != 0)
                .ok_or_else(|| Error::invalid("invalid port in the address"))?,
        ),
    };
    Ok((&input[..colon], port))
}

fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host.ends_with(".localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn is_private(host: &str) -> bool {
    is_loopback(host)
        || match host.parse::<IpAddr>() {
            Ok(IpAddr::V4(ip)) => ip.is_private() || ip.is_link_local() || ip.is_unspecified(),
            Ok(IpAddr::V6(ip)) => {
                ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_unspecified()
            }
            Err(_) => false,
        }
}

/// Encodes what is not valid in an address and leaves alone what is already encoded.
fn encode_path(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = String::with_capacity(path.len());
    for (i, &b) in bytes.iter().enumerate() {
        let keep = match b {
            b'%' => {
                let hex = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_hexdigit);
                hex(i + 1) && hex(i + 2)
            }
            b'"' | b'<' | b'>' | b'`' | b'{' | b'}' | b'|' | b'\\' | b'^' => false,
            _ => b.is_ascii_graphic(),
        };
        push(&mut out, b, keep);
    }
    out
}

/// Only what would break the request line, or let it carry another request.
fn protect(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if c.is_ascii_control() || c == ' ' {
            push(&mut out, c as u8, false);
        } else {
            out.push(c);
        }
    }
    out
}

/// As `encodeURIComponent`, but also encodes `!'()*`: the strict set of RFC 3986.
pub(crate) fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for &b in value.as_bytes() {
        push(
            &mut out,
            b,
            b.is_ascii_alphanumeric() || b"-._~".contains(&b),
        );
    }
    out
}

fn push(out: &mut String, b: u8, keep: bool) {
    if keep {
        out.push(b as char);
    } else {
        let _ = write!(out, "%{b:02X}");
    }
}

pub(crate) fn encode_form(fields: &[(&str, &str)]) -> String {
    let mut out = url::form_urlencoded::Serializer::new(String::new());
    out.extend_pairs(fields);
    out.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(input: &str) -> Target {
        Target::parse(input, true, None).unwrap()
    }

    #[test]
    fn guesses_the_scheme() {
        for (input, url) in [
            ("localhost:3000/a", "http://localhost:3000/a"),
            ("192.168.0.4", "http://192.168.0.4/"),
            ("[::1]:8080", "http://[::1]:8080/"),
            ("example.com?u=http://x", "https://example.com/?u=http://x"),
            ("8.8.8.8:443", "https://8.8.8.8/"),
            ("HTTP://Example.COM:80/A", "http://example.com/A"),
            ("https://münchen.de", "https://xn--mnchen-3ya.de/"),
        ] {
            assert_eq!(parse(input).url(), url, "{input}");
        }
    }

    #[test]
    fn encodes_only_what_is_missing() {
        assert_eq!(
            parse("http://a/x y/%41/%zz?q=ção&b[]=1&c={d}#frag").path,
            "/x%20y/%41/%25zz?q=%C3%A7%C3%A3o&b[]=1&c=%7Bd%7D"
        );
        let raw = Target::parse("http://a/x y?q={d}|ç\r\nHost: b", false, None).unwrap();
        assert_eq!(raw.path, "/x%20y?q={d}|ç%0D%0AHost:%20b");
        // The path is not normalized.
        assert_eq!(parse("http://a/b/../c//d").path, "/b/../c//d");
    }

    #[test]
    fn refuses_invalid_addresses() {
        for input in [
            "",
            "http://",
            "http://a:99999/",
            "http://a:x/",
            "ftp://a/",
            "http://a b/",
        ] {
            assert!(Target::parse(input, true, None).is_err(), "{input}");
        }
    }

    #[test]
    fn user_stays_out_of_the_url() {
        let target = parse("http://me:p%40ss@host/x");
        assert_eq!(target.url(), "http://host/x");
        let (user, password) = target.user.unwrap();
        assert_eq!((user.as_str(), password.expose()), ("me", "p@ss"));
    }

    #[test]
    fn joins_locations() {
        let base = parse("https://a.example/one/two?x=1");
        for (location, url) in [
            ("three", "https://a.example/one/three"),
            ("/abs?y", "https://a.example/abs?y"),
            ("//b.example/z", "https://b.example/z"),
            ("http://a.example/", "http://a.example/"),
        ] {
            assert_eq!(base.join(location).unwrap().url(), url);
        }
        assert!(base.join("myapp://callback").is_none());
        assert!(!base.same_origin(&parse("http://a.example/")));
        assert!(base.same_origin(&parse("https://A.example:443/")));
    }

    #[test]
    fn adds_to_the_query() {
        let mut target = parse("http://a/?");
        target.add_query("a b", "c&d");
        target.add_query("e", "");
        assert_eq!(target.path, "/?a%20b=c%26d&e=");
    }
}
