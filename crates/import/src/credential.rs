//! Credential being assembled, with what the password managers have in common.
use portopus_core::Secret;
use portopus_core::import::ImportPassword;
use portopus_core::model::Credential;
use portopus_vault::Totp;

/// Codes of what stays behind, translated by the UI.
pub const ATTACHMENTS: &str = "attachments";
pub const PASSKEYS: &str = "passkeys";
pub const PASSWORD_HISTORY: &str = "passwordHistory";

#[derive(Debug, Default)]
pub struct CredentialDraft {
    /// Everything but the secrets and the project.
    pub credential: Credential,
    pub value: Option<Secret>,
    pub fields: Vec<(String, Secret)>,
    pub totp: Option<Secret>,
}

impl CredentialDraft {
    /// Main value; from the second one on, an extra field.
    pub fn main(&mut self, label: &str, value: Option<Secret>) {
        if self.value.is_none() {
            self.value = value;
        } else {
            self.field(label, value);
        }
    }

    pub fn field(&mut self, label: &str, value: Option<Secret>) {
        if let Some(value) = value.filter(|v| !v.is_empty()) {
            self.fields.push((label.to_owned(), value));
        }
    }

    /// Line of the notes, for what is not secret.
    pub fn note(&mut self, label: &str, value: &str) {
        if value.is_empty() {
            return;
        }
        let notes = &mut self.credential.notes;
        if !notes.is_empty() {
            notes.push('\n');
        }
        if !label.is_empty() {
            notes.push_str(label);
            notes.push_str(": ");
        }
        notes.push_str(value);
    }

    /// The first address is the one of the credential; the others go to the notes. An address with a
    /// password inside, such as `postgres://user:pass@host`, is secret.
    pub fn url(&mut self, label: &str, value: &str) {
        let value = value.trim();
        let public = match split_url(value) {
            (scheme, Some(user), rest) if user.contains(':') => {
                self.field(label, Some(Secret::new(value)));
                format!("{scheme}{rest}")
            }
            _ => value.to_owned(),
        };
        if self.credential.url.is_empty() {
            self.credential.url = public;
        } else if self.credential.url != public {
            self.note(label, &public);
        }
    }

    /// A key Portopus cannot generate codes from, such as Steam's, is kept as an extra field.
    pub fn totp(&mut self, label: &str, value: Option<Secret>) {
        let Some(value) = value else { return };
        if self.totp.is_none() && Totp::parse(&value).is_ok() {
            self.totp = Some(value);
        } else {
            self.field(label, Some(value));
        }
    }

    pub fn saved(&self) -> ImportPassword {
        if self.value.is_some() {
            ImportPassword::Saved
        } else {
            ImportPassword::None
        }
    }

    /// User and site. Of the address only the host is shown, because the rest may have a token.
    pub fn label(&self) -> String {
        let (_, _, rest) = split_url(&self.credential.url);
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let parts = [self.credential.username.as_str(), host];
        let parts: Vec<_> = parts.into_iter().filter(|p| !p.is_empty()).collect();
        parts.join(" · ")
    }
}

/// Scheme with `://`, user information and the rest.
fn split_url(url: &str) -> (&str, Option<&str>, &str) {
    let start = url.find("://").map_or(0, |i| i + 3);
    let (scheme, rest) = url.split_at(start);
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    match rest[..end].rfind('@') {
        Some(at) => (scheme, Some(&rest[..at]), &rest[at + 1..]),
        None => (scheme, None, rest),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        let mut draft = CredentialDraft::default();
        draft.credential.username = "ana".into();
        draft.url("site", " https://a.example/login?token=t0k3n ");
        assert_eq!(draft.label(), "ana · a.example");
        draft.url("site", "https://a.example/login?token=t0k3n");
        draft.url("db", "postgres://app:s3cret@db.example/x");
        assert_eq!(draft.credential.notes, "db: postgres://db.example/x");
        assert_eq!(draft.fields.len(), 1);

        let mut draft = CredentialDraft::default();
        draft.url("db", "postgres://app:s3cret@db.example/x");
        assert_eq!(draft.credential.url, "postgres://db.example/x");
        assert!(!format!("{draft:?}").contains("s3cret"));
    }

    #[test]
    fn unknown_code_keys_become_fields() {
        let mut draft = CredentialDraft::default();
        draft.totp("totp", Some(Secret::new("steam://ABCDEF")));
        assert!(draft.totp.is_none());
        assert_eq!(draft.fields[0].1.expose(), "steam://ABCDEF");
        draft.totp("totp", Some(Secret::new("GEZDGNBVGY3TQOJQ")));
        assert!(draft.totp.is_some());
    }
}
