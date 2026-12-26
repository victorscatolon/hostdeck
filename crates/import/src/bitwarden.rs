//! Bitwarden JSON exports, plain or protected by a password. The account-restricted ones can only be
//! opened by the account that made them.
//!
//! The format follows Bitwarden's own code: `libs/tools/export-vault-core`, `libs/common/src/models/
//! export` and `libs/importer` in `bitwarden/clients`, and `bitwarden-crypto` in
//! `bitwarden/sdk-internal`.
use crate::credential::{ATTACHMENTS, CredentialDraft, PASSKEYS, PASSWORD_HISTORY};
use crate::json::Json;
use crate::{Draft, Item, read_text};
use aes::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, KeyInit, Mac};
use portopus_core::model::{Credential, CredentialKind};
use portopus_core::{Error, ErrorCode, Result, Secret};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use std::path::Path;
use zeroize::Zeroizing;

/// The limits Bitwarden accepts in its settings. The file may come from anyone, and each of these
/// costs time or memory. There is no minimum worth enforcing on a file that already exists.
const PBKDF2_ROUNDS: RangeInclusive<u32> = 1..=2_000_000;
const ARGON2_PASSES: RangeInclusive<u32> = 1..=10;
const ARGON2_MEMORY_MIB: RangeInclusive<u32> = 1..=1024;
const ARGON2_LANES: RangeInclusive<u32> = 1..=16;

type Key = Zeroizing<[u8; 32]>;

fn wrong() -> Error {
    Error::invalid("the file is not a Bitwarden JSON export")
}

/// The items, and whether the file was in plain text.
pub fn load(path: &Path, password: Option<&Secret>) -> Result<(Vec<Item>, bool)> {
    let root = parse(&read_text(path)?)?;
    if !root.get("encrypted").is_true() {
        return Ok((items(&root)?, true));
    }
    let plain = decrypt(&root, password)?;
    Ok((items(&parse(&plain)?)?, false))
}

fn parse(bytes: &[u8]) -> Result<Json> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    serde_json::from_slice(bytes).map_err(|_| wrong())
}

fn decrypt(root: &Json, password: Option<&Secret>) -> Result<Zeroizing<Vec<u8>>> {
    if !root.get("passwordProtected").is_true() {
        return Err(Error::new(
            ErrorCode::Unsupported,
            "this export is restricted to the Bitwarden account that made it: export again as \
             .json, or as .json (Encrypted) with the \"Password protected\" type",
        ));
    }
    let validation = EncString::parse(root.get("encKeyValidation_DO_NOT_EDIT").text())?;
    let data = EncString::parse(root.get("data").text())?;
    let kdf = Kdf::parse(root)?;
    let password = password
        .filter(|p| !p.is_empty())
        .ok_or_else(|| Error::new(ErrorCode::WrongPassword, "the export needs its password"))?;
    let keys = Keys::derive(password, root.get("salt").text(), &kdf)?;
    if !keys.matches(&validation) {
        return Err(Error::new(
            ErrorCode::WrongPassword,
            "wrong password for the export",
        ));
    }
    if !keys.matches(&data) {
        return Err(Error::new(
            ErrorCode::Corrupted,
            "the export was changed or is damaged",
        ));
    }
    keys.open(data)
}

enum Kdf {
    Pbkdf2 {
        rounds: u32,
    },
    Argon2id {
        passes: u32,
        memory_mib: u32,
        lanes: u32,
    },
}

impl Kdf {
    fn parse(root: &Json) -> Result<Self> {
        let number = |key: &str, allowed: RangeInclusive<u32>| {
            let value = root.get(key).text().parse().ok();
            value.filter(|n| allowed.contains(n)).ok_or_else(|| {
                Error::invalid(format!("the export has an unsupported value in {key}"))
            })
        };
        match root.get("kdfType").text() {
            "0" => Ok(Self::Pbkdf2 {
                rounds: number("kdfIterations", PBKDF2_ROUNDS)?,
            }),
            "1" => Ok(Self::Argon2id {
                passes: number("kdfIterations", ARGON2_PASSES)?,
                memory_mib: number("kdfMemory", ARGON2_MEMORY_MIB)?,
                lanes: number("kdfParallelism", ARGON2_LANES)?,
            }),
            _ => Err(Error::invalid("the export uses an unknown key derivation")),
        }
    }

    /// The salt is the text of the file, not the bytes it encodes.
    fn derive(&self, password: &Secret, salt: &str) -> Result<Key> {
        let password = password.expose().as_bytes();
        let mut key = Key::default();
        match *self {
            Self::Pbkdf2 { rounds } => {
                pbkdf2::pbkdf2_hmac::<Sha256>(password, salt.as_bytes(), rounds, key.as_mut());
            }
            Self::Argon2id {
                passes,
                memory_mib,
                lanes,
            } => {
                let failed = |_| Error::internal("could not derive the key of the export");
                let params =
                    Params::new(memory_mib * 1024, passes, lanes, Some(32)).map_err(failed)?;
                Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
                    .hash_password_into(password, &Sha256::digest(salt), key.as_mut())
                    .map_err(failed)?;
            }
        }
        Ok(key)
    }
}

/// `2.iv|ciphertext|mac`: AES-256-CBC with HMAC-SHA256 over the IV and the ciphertext.
struct EncString {
    iv: [u8; 16],
    body: Vec<u8>,
    mac: Vec<u8>,
}

impl EncString {
    fn parse(text: &str) -> Result<Self> {
        let mut parts = text.strip_prefix("2.").ok_or_else(wrong)?.split('|');
        let mut next = || {
            let part = parts.next().ok_or_else(wrong)?;
            STANDARD.decode(part).map_err(|_| wrong())
        };
        let (iv, body, mac) = (next()?, next()?, next()?);
        let iv = iv.try_into().map_err(|_| wrong())?;
        Ok(Self { iv, body, mac })
    }
}

struct Keys {
    enc: Key,
    mac: Key,
}

impl Keys {
    fn derive(password: &Secret, salt: &str, kdf: &Kdf) -> Result<Self> {
        let master = kdf.derive(password, salt)?;
        Ok(Self {
            enc: expand(&master, b"enc")?,
            mac: expand(&master, b"mac")?,
        })
    }

    /// In constant time.
    fn matches(&self, value: &EncString) -> bool {
        let Ok(mut mac) = hmac(&self.mac) else {
            return false;
        };
        mac.update(&value.iv);
        mac.update(&value.body);
        mac.verify_slice(&value.mac).is_ok()
    }

    /// Only after `matches`.
    fn open(&self, value: EncString) -> Result<Zeroizing<Vec<u8>>> {
        let mut buffer = Zeroizing::new(value.body);
        let size = cbc::Decryptor::<aes::Aes256>::new(&(*self.enc).into(), &value.iv.into())
            .decrypt_padded::<Pkcs7>(&mut buffer)
            .map_err(|_| wrong())?
            .len();
        buffer.truncate(size);
        Ok(buffer)
    }
}

/// HKDF-Expand (RFC 5869) for the only size used here, a single block.
fn expand(master: &Key, info: &[u8]) -> Result<Key> {
    let mut mac = hmac(master)?;
    mac.update(info);
    mac.update(&[1]);
    Ok(Zeroizing::new(mac.finalize().into_bytes().into()))
}

fn hmac(key: &Key) -> Result<Hmac<Sha256>> {
    <Hmac<Sha256> as KeyInit>::new_from_slice(key.as_ref())
        .map_err(|_| Error::internal("invalid key size"))
}

fn items(root: &Json) -> Result<Vec<Item>> {
    let Json::List(list) = root.get("items") else {
        return Err(wrong());
    };
    // Exports of an organization have collections instead of folders.
    let folders: HashMap<&str, &str> = ["folders", "collections"]
        .into_iter()
        .flat_map(|k| root.get(k).items())
        .map(|f| (f.get("id").text(), f.get("name").text()))
        .collect();
    let mut seen = HashSet::new();
    Ok(list
        .iter()
        .enumerate()
        .filter(|(_, i)| i.get("deletedDate").is_empty() && i.get("archivedDate").is_empty())
        .map(|(n, source)| {
            let own = source.get("folderId").text();
            let shared = source.get("collectionIds").items().first();
            let folder = folders
                .get(own)
                .or_else(|| folders.get(shared.map_or("", Json::text)));
            let id = source.get("id").text();
            let id = if id.is_empty() || !seen.insert(id) {
                format!("#{n}")
            } else {
                id.to_owned()
            };
            item(id, folder.copied().unwrap_or_default(), source)
        })
        .collect())
}

fn item(id: String, folder: &str, source: &Json) -> Item {
    use CredentialKind as K;
    let mut ignored = Vec::new();
    let mut ignore = |present: bool, what: &str| {
        if present {
            ignored.push(what.to_owned());
        }
    };
    let login = source.get("login");
    ignore(!source.get("attachments").is_empty(), ATTACHMENTS);
    ignore(!login.get("fido2Credentials").is_empty(), PASSKEYS);
    ignore(!source.get("passwordHistory").is_empty(), PASSWORD_HISTORY);

    let mut draft = CredentialDraft {
        credential: Credential {
            name: source.get("name").text().to_owned(),
            favorite: source.get("favorite").is_true(),
            ..Credential::default()
        },
        ..CredentialDraft::default()
    };
    let notes = source.get("notes").secret();
    let mut unsupported = None;
    let kind = match source.get("type").text() {
        "1" => {
            draft.credential.username = login.get("username").text().to_owned();
            draft.value = login.get("password").secret();
            draft.totp("totp", login.get("totp").secret());
            for uri in login.get("uris").items() {
                draft.url("url", uri.get("uri").text());
            }
            K::Password
        }
        "2" => {
            draft.value = notes.clone();
            K::Other
        }
        "5" => {
            let key = source.get("sshKey");
            draft.value = key.get("privateKey").secret();
            draft.note("public key", key.get("publicKey").text());
            draft.note("fingerprint", key.get("keyFingerprint").text());
            K::PrivateKey
        }
        other => {
            let section = match other {
                "3" => "card",
                "4" => "identity",
                "6" => "bankAccount",
                "7" => "driversLicense",
                "8" => "passport",
                _ => "",
            };
            if section.is_empty() {
                unsupported = Some(format!("type {other}"));
            }
            for (name, value) in source.get(section).entries() {
                draft.field(&words(name), value.secret());
            }
            K::Other
        }
    };
    draft.credential.kind = kind;
    if source.get("type").text() != "2" {
        draft.field("notes", notes);
    }
    for field in source.get("fields").items() {
        let (name, value) = (field.get("name").text(), field.get("value"));
        match field.get("type").text() {
            "0" | "2" => draft.note(name, value.text()),
            // Points to the username or the password, which are already here.
            "3" => {}
            _ => draft.field(name, value.secret()),
        }
    }
    let folder = folder.split('/').map(str::trim).filter(|f| !f.is_empty());
    Item {
        id,
        name: draft.credential.name.clone(),
        folder: folder.map(str::to_owned).collect(),
        jumps: Vec::new(),
        password: draft.saved(),
        ignored,
        draft: match unsupported {
            Some(kind) => Draft::Unsupported {
                kind,
                target: String::new(),
            },
            None => Draft::Credential(Box::new(draft)),
        },
    }
}

/// `cardholderName` as `cardholder name`.
fn words(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push(' ');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(value: &serde_json::Value) -> Vec<Item> {
        items(&parse(value.to_string().as_bytes()).unwrap()).unwrap()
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

    /// Vectors of `bitwarden-crypto`, `keys/kdf.rs`.
    #[test]
    fn key_derivation() {
        let password = Secret::new("67t9b5g67$%Dh89n");
        let pbkdf2 = Kdf::Pbkdf2 { rounds: 10_000 };
        assert_eq!(
            *pbkdf2.derive(&password, "test_key").unwrap(),
            [
                31, 79, 104, 226, 150, 71, 177, 90, 194, 80, 172, 209, 17, 129, 132, 81, 138, 167,
                69, 167, 254, 149, 2, 27, 39, 197, 64, 42, 22, 195, 86, 75
            ]
        );
        let argon2 = Kdf::Argon2id {
            passes: 4,
            memory_mib: 32,
            lanes: 2,
        };
        assert_eq!(
            *argon2.derive(&password, "test_key").unwrap(),
            [
                207, 240, 225, 177, 162, 19, 163, 76, 98, 106, 179, 175, 224, 9, 17, 240, 20, 147,
                237, 47, 246, 150, 141, 184, 62, 225, 131, 242, 51, 53, 225, 242
            ]
        );
    }

    #[test]
    fn login() {
        let list = read(&json!({ "encrypted": false,
            "folders": [{ "id": "f", "name": "Work/ Servers" }],
            "items": [
                { "id": "1", "folderId": "f", "name": "Site", "notes": "recovery 1234", "type": 1,
                  "favorite": true,
                  "login": { "username": "ana", "password": "s3cret", "totp": "GEZDGNBVGY3TQOJQ",
                    "uris": [{ "uri": "https://a.example" }, { "uri": "https://b.example" }],
                    "fido2Credentials": [{ "credentialId": "x" }] },
                  "fields": [
                    { "name": "Plan", "value": "pro", "type": 0 },
                    { "name": "PIN", "value": "9876", "type": 1 },
                    { "name": "Admin", "value": "true", "type": 2 },
                    { "name": "Link", "value": null, "type": 3, "linkedId": 100 }
                  ],
                  "passwordHistory": [{ "password": "old", "lastUsedDate": "2024-01-01" }] },
                { "id": "2", "name": "Trash", "type": 1, "deletedDate": "2024-01-01T00:00:00Z" },
                { "id": "3", "name": "Archive", "type": 1, "archivedDate": "2024-01-01T00:00:00Z" }
            ] }));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].folder, ["Work", "Servers"]);
        assert_eq!(list[0].ignored, [PASSKEYS, PASSWORD_HISTORY]);
        let d = draft(&list[0]);
        assert_eq!(d.credential.kind, CredentialKind::Password);
        assert_eq!(d.credential.username, "ana");
        assert_eq!(d.credential.url, "https://a.example");
        assert_eq!(
            d.credential.notes,
            "url: https://b.example\nPlan: pro\nAdmin: true"
        );
        assert!(d.credential.favorite);
        assert_eq!(d.value.as_ref().unwrap().expose(), "s3cret");
        assert!(d.totp.is_some());
        assert_eq!(fields(d), [("notes", "recovery 1234"), ("PIN", "9876")]);
    }

    #[test]
    fn other_kinds() {
        let list = read(
            &json!({ "collections": [{ "id": "c", "name": "Team" }], "items": [
            { "name": "Note", "notes": "text", "type": 2, "collectionIds": ["c"] },
            { "name": "Key", "type": 5, "notes": "n",
              "sshKey": { "privateKey": "PRIV", "publicKey": "PUB", "keyFingerprint": "FP" } },
            { "name": "Card", "type": 3, "card": { "cardholderName": "A", "number": "4242", "code": null } },
            { "name": "New", "type": 42 }
        ] }),
        );
        let note = draft(&list[0]);
        assert_eq!(list[0].folder, ["Team"]);
        assert_eq!(note.value.as_ref().unwrap().expose(), "text");
        assert!(note.fields.is_empty());
        let key = draft(&list[1]);
        assert_eq!(key.credential.kind, CredentialKind::PrivateKey);
        assert_eq!(key.credential.notes, "public key: PUB\nfingerprint: FP");
        assert_eq!(fields(key), [("notes", "n")]);
        assert_eq!(
            fields(draft(&list[2])),
            [("cardholder name", "A"), ("number", "4242")]
        );
        assert!(matches!(&list[3].draft, Draft::Unsupported { kind, .. } if kind == "type 42"));
        let ids: HashSet<_> = list.iter().map(|i| &i.id).collect();
        assert_eq!(ids.len(), 4);
    }

    #[test]
    fn not_an_export() {
        for bad in ["", "[]", "{}", "{\"items\": 1}", "s3cret"] {
            let error = parse(bad.as_bytes())
                .and_then(|j| items(&j))
                .map(|_| ())
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::InvalidInput, "{bad}");
            assert!(!error.message.contains("s3cret"));
        }
    }
}
