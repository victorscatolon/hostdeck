//! Text encodings and addresses, as browsers understand them.
use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};
use url::{Url, quirks};

/// Canonical name, in lower case.
pub(super) fn charset(name: &str) -> Option<String> {
    find(name).map(|e| e.name().to_ascii_lowercase())
}

fn find(name: &str) -> Option<&'static Encoding> {
    // Names of Node and of `iconv-lite`.
    let name = match name.to_ascii_lowercase().as_str() {
        "binary" => return Some(WINDOWS_1252),
        "utf8" | "utf-8" => return Some(UTF_8),
        "ucs2" | "ucs-2" | "utf16le" => "utf-16le".to_owned(),
        name => name.to_owned(),
    };
    Encoding::for_label(name.as_bytes())
}

pub(super) fn decode(bytes: &[u8], name: &str, fatal: bool, keep_bom: bool) -> Option<String> {
    let encoding = find(name).unwrap_or(UTF_8);
    let (text, bad) = if keep_bom {
        encoding.decode_without_bom_handling(bytes)
    } else {
        encoding.decode_with_bom_removal(bytes)
    };
    (!fatal || !bad).then(|| text.into_owned())
}

/// Body of a response. The mark of byte order stays, as in Postman: `json()` takes it out.
pub(super) fn decode_lossy(bytes: &[u8], name: &str) -> String {
    decode(bytes, name, false, true).unwrap_or_default()
}

fn parts(url: &Url) -> Vec<String> {
    [
        quirks::href(url),
        &quirks::origin(url),
        quirks::protocol(url),
        quirks::username(url),
        quirks::password(url),
        quirks::host(url),
        quirks::hostname(url),
        quirks::port(url),
        quirks::pathname(url),
        quirks::search(url),
        quirks::hash(url),
    ]
    .map(str::to_owned)
    .to_vec()
}

pub(super) fn parse(input: &str, base: Option<&str>) -> Option<Vec<String>> {
    let base = match base {
        Some(base) => Some(Url::parse(base).ok()?),
        None => None,
    };
    let url = Url::options().base_url(base.as_ref()).parse(input).ok()?;
    Some(parts(&url))
}

/// An invalid value leaves the address as it was, as the standard says.
pub(super) fn set(href: &str, part: &str, value: &str) -> Option<Vec<String>> {
    let mut url = Url::parse(href).ok()?;
    match part {
        "href" => url = Url::parse(value).ok()?,
        "protocol" => drop(quirks::set_protocol(&mut url, value)),
        "username" => drop(quirks::set_username(&mut url, value)),
        "password" => drop(quirks::set_password(&mut url, value)),
        "host" => drop(quirks::set_host(&mut url, value)),
        "hostname" => drop(quirks::set_hostname(&mut url, value)),
        "port" => drop(quirks::set_port(&mut url, value)),
        "pathname" => quirks::set_pathname(&mut url, value),
        "search" => quirks::set_search(&mut url, value),
        "hash" => quirks::set_hash(&mut url, value),
        _ => return None,
    }
    Some(parts(&url))
}

pub(super) fn domain(name: &str, unicode: bool) -> String {
    if unicode {
        quirks::domain_to_unicode(name)
    } else {
        quirks::domain_to_ascii(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charsets_by_the_names_servers_and_node_use() {
        assert_eq!(charset("ISO-8859-1").as_deref(), Some("windows-1252"));
        assert_eq!(charset("binary").as_deref(), Some("windows-1252"));
        assert_eq!(charset("nope"), None);
        assert_eq!(decode_lossy(b"caf\xe9", "latin1"), "caf\u{e9}");
        assert_eq!(decode(b"\xff", "utf-8", true, false), None);
    }

    #[test]
    fn an_invalid_part_changes_nothing() {
        let set = set("http://a.com:81/x", "port", "none").unwrap();
        assert_eq!(set[0], "http://a.com:81/x");
    }
}
