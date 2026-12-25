//! Reads `WWW-Authenticate` (RFC 9110, 11.6.1).

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Challenge {
    /// Lowercase.
    pub scheme: String,
    /// NTLM and Negotiate.
    pub token: String,
    params: Vec<(String, String)>,
}

impl Challenge {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// One header may have several challenges, separated by the same comma as their parameters.
pub(super) fn parse<'a>(headers: impl IntoIterator<Item = &'a str>) -> Vec<Challenge> {
    let mut out: Vec<Challenge> = Vec::new();
    for header in headers {
        for item in split(header) {
            let item = item.trim();
            let word = item.find([' ', '=']).unwrap_or(item.len());
            let rest = item[word..].trim_start();
            // "name = value" goes with the current challenge; anything else starts one.
            let start = !rest.starts_with('=');
            let params = if start {
                out.push(Challenge {
                    scheme: item[..word].to_ascii_lowercase(),
                    ..Challenge::default()
                });
                rest
            } else {
                item
            };
            let Some(challenge) = out.last_mut() else {
                continue;
            };
            match params.split_once('=') {
                Some((name, value))
                    if !name.is_empty()
                        && !name.trim().contains(['/', '+'])
                        && !value.trim().is_empty()
                        && !value.trim_matches('=').is_empty() =>
                {
                    challenge
                        .params
                        .push((name.trim().to_ascii_lowercase(), unquote(value.trim())));
                }
                _ if start => challenge.token = params.to_owned(),
                _ => {}
            }
        }
    }
    out
}

fn split(header: &str) -> Vec<&str> {
    let (mut quoted, mut escaped, mut from) = (false, false, 0);
    let mut out = Vec::new();
    for (i, c) in header.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ',' if !quoted => {
                out.push(&header[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&header[from..]);
    out.retain(|s| !s.trim().is_empty());
    out
}

fn unquote(value: &str) -> String {
    let Some(inner) = value.strip_prefix('"') else {
        return value.to_owned();
    };
    let inner = inner.strip_suffix('"').unwrap_or(inner);
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        out.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_in_one_header() {
        let found = parse([
            r#"Newauth realm="a, \"b\"", type=1, title="x", Basic realm="simple""#,
            "Negotiate",
            "NTLM TlRMTVNTUAACAAA==",
        ]);
        let names: Vec<_> = found.iter().map(|c| c.scheme.as_str()).collect();
        assert_eq!(names, ["newauth", "basic", "negotiate", "ntlm"]);
        assert_eq!(found[0].get("realm"), Some("a, \"b\""));
        assert_eq!(found[0].get("type"), Some("1"));
        assert_eq!(found[1].get("realm"), Some("simple"));
        assert_eq!(found[3].token, "TlRMTVNTUAACAAA==");
    }
}
