//! Hides the secrets of what is shown to the user.
use crate::address::encode_component;
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use portopus_core::api::ApiHeader;
use portopus_core::{Error, Secret};
use zeroize::Zeroizing;

pub(crate) const HIDDEN: &str = "***";
/// Hiding a shorter text would erase half of the request and still give it away.
const MIN: usize = 3;

#[derive(Default, Clone)]
pub(crate) struct Masks {
    /// Longest first, so that a secret inside another does not leave the rest of it.
    needles: Vec<Zeroizing<String>>,
}

impl Masks {
    pub fn add(&mut self, secret: &str) {
        let secret = secret.trim();
        if secret.len() < MIN {
            return;
        }
        let json = serde_json::to_string(secret).unwrap_or_default();
        let json = json.trim_matches('"').to_owned();
        let form: String = url::form_urlencoded::byte_serialize(secret.as_bytes()).collect();
        // The set of the address bar, narrower than the one of a component.
        let path = crate::address::Target::parse(&format!("http://h/{secret}"), true, None)
            .map(|t| t.path[1..].to_owned())
            .unwrap_or_default();
        for form in [
            secret.to_owned(),
            encode_component(secret),
            form,
            path,
            json,
            STANDARD.encode(secret),
            STANDARD_NO_PAD.encode(secret),
            URL_SAFE.encode(secret),
            URL_SAFE_NO_PAD.encode(secret),
        ] {
            if form.len() >= MIN && !self.needles.iter().any(|n| **n == form) {
                self.needles.push(Zeroizing::new(form));
            }
        }
        self.needles.sort_by_key(|n| std::cmp::Reverse(n.len()));
    }

    pub fn add_all<'a>(&mut self, secrets: impl IntoIterator<Item = &'a Secret>) {
        for secret in secrets {
            self.add(secret.expose());
        }
    }

    pub fn found_in(&self, text: &str) -> bool {
        self.needles.iter().any(|n| text.contains(n.as_str()))
    }

    pub fn text(&self, text: &str) -> String {
        self.needles.iter().fold(text.to_owned(), |text, n| {
            if text.contains(n.as_str()) {
                text.replace(n.as_str(), HIDDEN)
            } else {
                text
            }
        })
    }

    pub fn header(&self, name: &str, value: &str) -> ApiHeader {
        let value = match name.to_ascii_lowercase().as_str() {
            "authorization" | "proxy-authorization" => match value.split_once(' ') {
                Some((scheme, _)) => format!("{} {HIDDEN}", self.text(scheme)),
                None => HIDDEN.into(),
            },
            "cookie" => value
                .split(';')
                .map(|pair| {
                    let name = pair.split_once('=').map_or("", |(name, _)| name.trim());
                    format!("{name}={HIDDEN}")
                })
                .collect::<Vec<_>>()
                .join("; "),
            _ => self.text(value),
        };
        ApiHeader {
            name: name.to_owned(),
            value,
        }
    }

    pub fn error(&self, mut error: Error) -> Error {
        error.message = self.text(&error.message);
        error.detail = error.detail.map(|d| self.text(&d));
        error
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_every_form() {
        let mut masks = Masks::default();
        masks.add("p@ss w/rd\"+?");
        masks.add("p@ss");
        for text in [
            "x=p@ss w/rd\"+?&",
            "x=p%40ss%20w%2Frd%22%2B%3F&",
            "x=p%40ss+w%2Frd%22%2B%3F&",
            "x=p@ss%20w/rd%22+?&",
            "x=p@ss w/rd\\\"+?&",
        ] {
            assert_eq!(masks.text(text), "x=***&", "{text}");
        }
        let encoded = STANDARD.encode("p@ss w/rd\"+?");
        assert_eq!(masks.text(&format!("[{encoded}]")), "[***]");
    }

    #[test]
    fn headers_with_credentials() {
        let masks = Masks::default();
        assert_eq!(
            masks.header("authorization", "Bearer abc").value,
            "Bearer ***"
        );
        assert_eq!(masks.header("Authorization", "abc").value, "***");
        assert_eq!(masks.header("Cookie", "a=1; b=2").value, "a=***; b=***");
        assert_eq!(masks.header("X", "a").value, "a");
    }
}
