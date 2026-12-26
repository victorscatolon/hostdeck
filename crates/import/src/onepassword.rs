//! 1Password exports: a zip with the items in `export.data`, described in
//! <https://support.1password.com/1pux-format/>. What that page leaves out, such as the codes of the
//! categories, comes from the importer in `bitwarden/clients`.
use crate::credential::{ATTACHMENTS, CredentialDraft, PASSKEYS, PASSWORD_HISTORY};
use crate::json::Json;
use crate::{Draft, Item, MAX_TEXT, too_large};
use portopus_core::model::{Credential, CredentialKind};
use portopus_core::{Error, Result, Secret};
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;
use zeroize::Zeroizing;

const LINKED_ITEMS: &str = "linkedItems";

fn wrong() -> Error {
    Error::invalid("the file is not a 1Password .1pux export")
}

pub fn load(path: &Path) -> Result<Vec<Item>> {
    let file =
        File::open(path).map_err(|e| Error::from(e).with_detail(path.display().to_string()))?;
    let bytes = data(BufReader::new(file), MAX_TEXT)?;
    let root: Json = serde_json::from_slice(&bytes).map_err(|_| wrong())?;
    items(&root)
}

/// Only `export.data` is read: the other entries are attachments.
fn data(file: impl Read + Seek, limit: u64) -> Result<Zeroizing<Vec<u8>>> {
    let mut archive = zip::ZipArchive::new(file).map_err(|_| wrong())?;
    let entry = archive.by_name("export.data").map_err(|_| wrong())?;
    // The declared size only avoids copies while growing; the limit is on what really comes out.
    let expected = entry.size();
    if expected > limit {
        return Err(too_large());
    }
    let capacity = usize::try_from(expected + 1).map_err(|_| too_large())?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(capacity));
    entry
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| wrong())?;
    if bytes.len() as u64 > limit {
        return Err(too_large());
    }
    Ok(bytes)
}

fn items(root: &Json) -> Result<Vec<Item>> {
    let Json::List(accounts) = root.get("accounts") else {
        return Err(wrong());
    };
    let mut out = Vec::new();
    for (a, account) in accounts.iter().enumerate() {
        for (v, vault) in account.get("vaults").items().iter().enumerate() {
            let mut folder = vec![vault.get("attrs").get("name").text().to_owned()];
            // Every account has a "Personal" vault.
            if accounts.len() > 1 {
                folder.insert(0, account.get("attrs").get("accountName").text().to_owned());
            }
            folder.retain(|f| !f.is_empty());
            for (i, source) in vault.get("items").items().iter().enumerate() {
                // Besides "active", the documentation only has "archived".
                if matches!(source.get("state").text(), "" | "active") {
                    // The ids of the items are only unique within a vault.
                    let id = format!("{a}/{v}/{i}/{}", source.get("uuid").text());
                    out.push(item(id, folder.clone(), source));
                }
            }
        }
    }
    Ok(out)
}

struct Category {
    kind: CredentialKind,
    /// Personal data, all of it kept as secret.
    personal: bool,
}

fn category(code: &str) -> Category {
    use CredentialKind as K;
    let kind = match code {
        // Login, password, database, wireless router, server and e-mail account.
        "001" | "005" | "102" | "109" | "110" | "111" => K::Password,
        "112" => K::ApiKey,
        "114" => K::PrivateKey,
        _ => K::Other,
    };
    Category {
        kind,
        personal: kind == K::Other && code != "003",
    }
}

fn item(id: String, folder: Vec<String>, source: &Json) -> Item {
    let code = source.get("categoryUuid").text();
    let (overview, details) = (source.get("overview"), source.get("details"));
    let mut found = Found {
        code,
        category: category(code),
        draft: CredentialDraft {
            credential: Credential {
                name: overview.get("title").text().to_owned(),
                favorite: !matches!(source.get("favIndex").text(), "" | "0"),
                tags: overview
                    .get("tags")
                    .items()
                    .iter()
                    .map(|t| t.text().to_owned())
                    .filter(|t| !t.is_empty())
                    .collect(),
                ..Credential::default()
            },
            ..CredentialDraft::default()
        },
        ignored: Vec::new(),
    };
    found.draft.credential.kind = found.category.kind;
    found.draft.url("url", overview.get("url").text());
    for url in overview.get("urls").items() {
        let label = Some(url.get("label").text()).filter(|l| !l.is_empty());
        found
            .draft
            .url(label.unwrap_or("url"), url.get("url").text());
    }
    found
        .draft
        .main("password", details.get("password").secret());
    for field in details.get("loginFields").items() {
        found.login_field(field);
    }
    let notes = details.get("notesPlain").secret();
    if code == "003" {
        found.draft.main("notes", notes);
    } else {
        found.draft.field("notes", notes);
    }
    for section in details.get("sections").items() {
        for field in section.get("fields").items() {
            found.field(section.get("title").text(), field);
        }
    }
    let document = !details.get("documentAttributes").is_empty();
    if document || !source.get("file").is_empty() {
        found.ignore(ATTACHMENTS);
    }
    if !details.get("passkey").is_empty() {
        found.ignore(PASSKEYS);
    }
    if !details.get("passwordHistory").is_empty() {
        found.ignore(PASSWORD_HISTORY);
    }
    let Found { draft, ignored, .. } = found;
    Item {
        id,
        name: draft.credential.name.clone(),
        folder,
        jumps: Vec::new(),
        password: draft.saved(),
        ignored,
        draft: if code == "006" {
            Draft::Unsupported {
                kind: "document".into(),
                target: String::new(),
            }
        } else {
            Draft::Credential(Box::new(draft))
        },
    }
}

struct Found<'a> {
    code: &'a str,
    category: Category,
    draft: CredentialDraft,
    ignored: Vec<String>,
}

impl Found<'_> {
    fn ignore(&mut self, what: &str) {
        if !self.ignored.iter().any(|i| i == what) {
            self.ignored.push(what.to_owned());
        }
    }

    /// What the browser extension saw in the form of the site.
    fn login_field(&mut self, field: &Json) {
        let (name, value) = (field.get("name").text(), field.get("value"));
        match (
            field.get("designation").text(),
            field.get("fieldType").text(),
        ) {
            ("username", _) => value.text().clone_into(&mut self.draft.credential.username),
            ("password", _) => self.draft.main("password", value.secret()),
            (_, "P") => self.draft.field(name, value.secret()),
            _ if self.category.personal => self.draft.field(name, value.secret()),
            _ => self.draft.note(name, value.text()),
        }
    }

    fn field(&mut self, section: &str, field: &Json) {
        // `{"concealed": "..."}`: the key is the type.
        let Some((kind, value)) = field.get("value").entries().first() else {
            return;
        };
        if value.is_empty() {
            return;
        }
        let id = field.get("id").text();
        let title = Some(field.get("title").text()).filter(|t| !t.is_empty());
        let label = match (section, title.unwrap_or(id)) {
            ("", title) => title.to_owned(),
            (section, title) => format!("{section} / {title}"),
        };
        match kind.as_str() {
            "totp" => return self.draft.totp(&label, value.secret()),
            "file" => return self.ignore(ATTACHMENTS),
            "passkey" => return self.ignore(PASSKEYS),
            "reference" => return self.ignore(LINKED_ITEMS),
            "sshKey" => return self.ssh_key(&label, value),
            _ => {}
        }
        let text = readable(kind, value);
        if text.is_empty() {
            return;
        }
        if self.category.personal {
            return self.draft.field(&label, Some(text));
        }
        match (kind.as_str(), id) {
            ("concealed", "password" | "credential" | "pop_password" | "wireless_password") => {
                self.draft.main(&label, Some(text));
            }
            ("string" | "email", "username" | "pop_username")
                if self.draft.credential.username.is_empty() =>
            {
                text.expose()
                    .clone_into(&mut self.draft.credential.username);
            }
            ("date", "expires") if self.code == "112" => {
                self.draft.credential.expires_at = Some(text.expose().to_owned());
            }
            ("string", "url") | ("url", _) => self.draft.url(&label, text.expose()),
            ("string", "hostname") if self.code == "112" => self.draft.url(&label, text.expose()),
            (
                "string" | "email" | "phone" | "date" | "monthYear" | "menu" | "gender" | "address"
                | "creditCardType",
                _,
            ) => self.draft.note(&label, text.expose()),
            // Concealed, card numbers and types that did not exist when this was written.
            _ => self.draft.field(&label, Some(text)),
        }
    }

    fn ssh_key(&mut self, label: &str, value: &Json) {
        // The outer key does not always have the same format.
        let metadata = value.get("metadata");
        let key = metadata.get("privateKey").secret();
        self.draft
            .main(label, key.or_else(|| value.get("privateKey").secret()));
        self.draft
            .note("public key", metadata.get("publicKey").text());
        self.draft
            .note("fingerprint", metadata.get("fingerprint").text());
    }
}

/// One line of text; the parts of an address or e-mail are joined.
fn readable(kind: &str, value: &Json) -> Secret {
    let text = value.text();
    let formatted = match kind {
        "date" => text.parse().ok().and_then(date),
        "monthYear" => text
            .parse::<u32>()
            .ok()
            .map(|n| format!("{:04}-{:02}", n / 100, n % 100)),
        _ => None,
    };
    if let Some(text) = formatted {
        return Secret::new(text);
    }
    if !text.is_empty() {
        return Secret::new(text);
    }
    let parts = value.entries().iter().map(|(_, v)| v.text());
    let parts: Vec<_> = parts.filter(|p| !p.is_empty()).collect();
    Secret::new(parts.join(", "))
}

/// `YYYY-MM-DD` in UTC: 1Password keeps dates at noon. The algorithm is `civil_from_days`, from
/// <https://howardhinnant.github.io/date_algorithms.html>.
fn date(unix_secs: i64) -> Option<String> {
    let days = unix_secs.div_euclid(86_400).checked_add(719_468)?;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (1..=9999)
        .contains(&year)
        .then(|| format!("{year:04}-{month:02}-{day:02}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use portopus_core::ErrorCode;
    use serde_json::{Value, json};
    use std::io::{Cursor, Write};

    fn zipped(name: &str, content: &[u8]) -> Cursor<Vec<u8>> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file(name, options).unwrap();
        zip.write_all(content).unwrap();
        let mut file = zip.finish().unwrap();
        file.set_position(0);
        file
    }

    fn read(items: Value) -> Vec<Item> {
        let root = json!({ "accounts": [{ "attrs": { "accountName": "Ana" }, "vaults": [
            { "attrs": { "name": "Private" }, "items": items }
        ] }] });
        super::items(&serde_json::from_value(root).unwrap()).unwrap()
    }

    fn draft(item: &Item) -> &CredentialDraft {
        match &item.draft {
            Draft::Credential(c) => c,
            other => panic!("{other:?}"),
        }
    }

    fn fields(d: &CredentialDraft) -> Vec<(&str, &str)> {
        d.fields
            .iter()
            .map(|(l, v)| (l.as_str(), v.expose()))
            .collect()
    }

    fn field(id: &str, value: Value) -> Value {
        json!({ "title": id, "id": id, "value": value })
    }

    #[test]
    fn archive() {
        let ok = data(zipped("export.data", b"{}"), 100).unwrap();
        assert_eq!(*ok, b"{}");
        for (file, limit) in [
            (zipped("other", b"{}"), 100),
            (Cursor::new(b"not a zip".to_vec()), 100),
            (zipped("export.data", &[b' '; 101]), 100),
        ] {
            assert_eq!(data(file, limit).unwrap_err().code, ErrorCode::InvalidInput);
        }
    }

    /// An entry that declares less than it has.
    #[test]
    fn lying_size() {
        let mut file = zipped("export.data", &[b' '; 5000]).into_inner();
        let real = 5000_u32.to_le_bytes();
        let places: Vec<usize> = file
            .windows(4)
            .enumerate()
            .filter(|(_, w)| *w == real)
            .map(|(i, _)| i)
            .collect();
        assert!(!places.is_empty());
        for at in places {
            file[at..at + 4].copy_from_slice(&10_u32.to_le_bytes());
        }
        assert_eq!(
            data(Cursor::new(file), 100).unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    #[test]
    fn login() {
        let list = read(json!([
            { "uuid": "a", "favIndex": 1, "state": "active", "categoryUuid": "001",
              "overview": { "title": "Site", "url": "https://a.example",
                "urls": [{ "label": "", "url": "https://a.example" }, { "label": "admin", "url": "https://b.example" }],
                "tags": ["work"] },
              "details": {
                "loginFields": [
                    { "value": "ana", "name": "user", "fieldType": "T", "designation": "username" },
                    { "value": "s3cret", "name": "pass", "fieldType": "P", "designation": "password" },
                    { "value": "9999", "name": "pin", "fieldType": "P" }
                ],
                "notesPlain": "recovery 1234",
                "sections": [{ "title": "Security", "fields": [
                    field("PIN", json!({ "concealed": "12345" })),
                    field("code", json!({ "totp": "otpauth://totp/x?secret=GEZDGNBVGY3TQOJQ" })),
                    field("plan", json!({ "string": "pro" })),
                    field("empty", json!({ "string": "" })),
                    field("mail", json!({ "email": { "email_address": "a@b.example", "provider": null } })),
                    field("other", json!({ "reference": "uuid" })),
                    field("new", json!({ "somethingNew": "maybe secret" }))
                ] }],
                "passwordHistory": [{ "value": "old", "time": 1 }]
              } },
            { "uuid": "b", "state": "archived", "categoryUuid": "001", "overview": { "title": "Old" } }
        ]));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].folder, ["Private"]);
        assert_eq!(list[0].ignored, [LINKED_ITEMS, PASSWORD_HISTORY]);
        let d = draft(&list[0]);
        assert_eq!(d.credential.username, "ana");
        assert_eq!(d.credential.url, "https://a.example");
        assert_eq!(d.credential.tags, ["work"]);
        assert!(d.credential.favorite);
        assert_eq!(
            d.credential.notes,
            "admin: https://b.example\nSecurity / plan: pro\nSecurity / mail: a@b.example"
        );
        assert_eq!(d.value.as_ref().unwrap().expose(), "s3cret");
        assert!(d.totp.is_some());
        assert_eq!(
            fields(d),
            [
                ("pin", "9999"),
                ("notes", "recovery 1234"),
                ("Security / PIN", "12345"),
                ("Security / new", "maybe secret")
            ]
        );
    }

    #[test]
    fn other_kinds() {
        let section = |fields: Value| json!({ "sections": [{ "title": "", "fields": fields }] });
        let list = read(json!([
            { "categoryUuid": "112", "overview": { "title": "API" }, "details": section(json!([
                field("username", json!({ "string": "bot" })),
                field("credential", json!({ "concealed": "k3y" })),
                field("expires", json!({ "date": 1_932_811_260 })),
                field("validFrom", json!({ "date": 1_301_918_460 })),
                field("hostname", json!({ "string": "api.example" }))
            ])) },
            { "categoryUuid": "114", "overview": { "title": "Key" }, "details": section(json!([
                field("private_key", json!({ "sshKey": { "privateKey": "OTHER",
                    "metadata": { "privateKey": "PRIV", "publicKey": "PUB", "fingerprint": "FP" } } }))
            ])) },
            { "categoryUuid": "003", "overview": { "title": "Note" }, "details": { "notesPlain": "text" } },
            { "categoryUuid": "002", "overview": { "title": "Card" }, "details": section(json!([
                field("cardholder", json!({ "string": "A" })),
                field("expiry", json!({ "monthYear": 202_512 }))
            ])) },
            { "categoryUuid": "005", "overview": { "title": "Pass" }, "details": { "password": "p" } },
            { "categoryUuid": "006", "overview": { "title": "Doc" },
              "details": { "documentAttributes": { "fileName": "a.pdf" } } }
        ]));
        let api = draft(&list[0]);
        assert_eq!(api.credential.kind, CredentialKind::ApiKey);
        assert_eq!(api.credential.username, "bot");
        assert_eq!(api.credential.url, "api.example");
        assert_eq!(api.credential.expires_at.as_deref(), Some("2031-04-01"));
        assert_eq!(api.credential.notes, "validFrom: 2011-04-04");
        assert_eq!(api.value.as_ref().unwrap().expose(), "k3y");
        let key = draft(&list[1]);
        assert_eq!(key.credential.kind, CredentialKind::PrivateKey);
        assert_eq!(key.value.as_ref().unwrap().expose(), "PRIV");
        assert_eq!(key.credential.notes, "public key: PUB\nfingerprint: FP");
        assert_eq!(draft(&list[2]).value.as_ref().unwrap().expose(), "text");
        let card = draft(&list[3]);
        assert_eq!(fields(card), [("cardholder", "A"), ("expiry", "2025-12")]);
        assert!(card.credential.notes.is_empty());
        assert_eq!(draft(&list[4]).value.as_ref().unwrap().expose(), "p");
        assert!(matches!(list[5].draft, Draft::Unsupported { .. }));
        assert_eq!(list[5].ignored, [ATTACHMENTS]);
    }

    #[test]
    fn dates() {
        assert_eq!(date(0).as_deref(), Some("1970-01-01"));
        assert_eq!(date(951_782_400).as_deref(), Some("2000-02-29"));
        assert_eq!(date(-1).as_deref(), Some("1969-12-31"));
        assert_eq!(date(i64::MAX), None);
    }
}
