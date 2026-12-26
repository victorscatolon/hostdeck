//! From the exported file to the vault, with made-up data in the real format of each program.
#![allow(clippy::unwrap_used)]
use aes::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, KeyInit, Mac};
use portopus_core::import::{ImportPassword, ImportPreview, ImportSource, ImportSummary};
use portopus_core::model::{Credential, CredentialKind, Group, GroupScope};
use portopus_core::{ErrorCode, Result, Secret};
use portopus_store::Store;
use portopus_vault::KdfParams;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

struct Bench {
    dir: TempDir,
    store: Store,
}

impl Bench {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("deck.db")).await.unwrap();
        store
            .create_vault_with(Secret::new("master"), KdfParams::INSECURE_FAST)
            .await
            .unwrap();
        Self { dir, store }
    }

    fn file(&self, name: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    async fn preview(
        &self,
        source: ImportSource,
        path: &Path,
        password: Option<&str>,
        project: Option<&str>,
    ) -> Result<ImportPreview> {
        let password = password.map(Secret::new);
        portopus_import::preview(
            &self.store,
            source,
            Some(path.to_path_buf()),
            password,
            project,
        )
        .await
    }

    /// Imports everything that can be.
    async fn run(
        &self,
        source: ImportSource,
        path: &Path,
        password: Option<&str>,
        project: Option<&str>,
    ) -> Result<ImportSummary> {
        let preview = self.preview(source, path, password, project).await?;
        let ids: Vec<_> = preview
            .entries
            .into_iter()
            .filter(|e| e.unsupported.is_none())
            .map(|e| e.id)
            .collect();
        let password = password.map(Secret::new);
        let path = Some(path.to_path_buf());
        portopus_import::run(&self.store, source, path, password, &ids, project).await
    }

    async fn credential(&self, name: &str) -> Credential {
        let list: Vec<Credential> = self.store.list().await.unwrap();
        list.into_iter().find(|c| c.name == name).unwrap()
    }

    async fn secret(&self, id: Option<&String>) -> String {
        let value = self.store.secret_get(id.unwrap()).await.unwrap();
        value.expose().into()
    }

    async fn project(&self, name: &str, scope: GroupScope) -> String {
        let group = Group {
            name: name.into(),
            scope,
            ..Group::default()
        };
        self.store.save(&group).await.unwrap().id
    }

    /// Names from the root.
    async fn path(&self, credential: &Credential) -> Vec<String> {
        let groups: Vec<Group> = self.store.list().await.unwrap();
        let mut path = Vec::new();
        let mut next = credential.group_id.clone();
        while let Some(id) = next {
            let group = groups.iter().find(|g| g.id == id).unwrap();
            assert_eq!(group.scope, GroupScope::Credential);
            path.insert(0, group.name.clone());
            next = group.parent_id.clone();
        }
        path
    }
}

/// No secret in what the interface receives, not even a part.
fn assert_clean(preview: &ImportPreview, secrets: &[&str]) {
    let text = serde_json::to_string(preview).unwrap();
    for secret in secrets {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}

#[tokio::test]
async fn dotenv() {
    let bench = Bench::new().await;
    let source = ImportSource::Dotenv;
    let text = "\u{FEFF}# app\r\nexport API_KEY=\"s3cret-1\"\r\nDB_URL=postgres://u:s3cret-2@h/db # x\r\n\
                KEY='line 1\r\nline 2'\r\nEMPTY=\r\nBROKEN=\"s3cret-3\r\n";
    let file = bench.file(".env", text);
    let shop = bench.project("Shop", GroupScope::Credential).await;

    let preview = bench.preview(source, &file, None, None).await.unwrap();
    assert_clean(&preview, &["s3cret", "line 1"]);
    assert!(preview.plain_text);
    let names: Vec<_> = preview.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["API_KEY", "DB_URL", "KEY", "BROKEN"]);
    assert!(preview.entries[3].unsupported.is_some());

    let made = bench.run(source, &file, None, Some(&shop)).await.unwrap();
    assert_eq!((made.credentials, made.hosts, made.databases), (3, 0, 0));
    let key = bench.credential("API_KEY").await;
    assert_eq!(key.kind, CredentialKind::ApiKey);
    assert_eq!(key.group_id.as_ref(), Some(&shop));
    assert_eq!(bench.secret(key.secret_id.as_ref()).await, "s3cret-1");
    let lines = bench.credential("KEY").await;
    assert_eq!(
        bench.secret(lines.secret_id.as_ref()).await,
        "line 1\nline 2"
    );

    let count = |p: ImportPreview| p.entries.iter().filter(|e| e.exists).count();
    let again = bench.preview(source, &file, None, Some(&shop)).await;
    assert_eq!(count(again.unwrap()), 3);
    let elsewhere = bench.preview(source, &file, None, None).await;
    assert_eq!(count(elsewhere.unwrap()), 0, "another project");

    let hosts = bench.project("Hosts", GroupScope::Host).await;
    for bad in ["gone", &hosts] {
        let error = bench.run(source, &file, None, Some(bad)).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
    }
}

type Key = [u8; 32];

fn mac(key: &[u8], parts: &[&[u8]]) -> Key {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).unwrap();
    parts.iter().for_each(|p| mac.update(p));
    mac.finalize().into_bytes().into()
}

/// The way back from what the importer does, written apart from it.
fn protect(content: &Value, password: &str, kdf: Value) -> Value {
    let salt = "c2FsdCBvZiB0aGUgdGVzdA==";
    let number = |k: &str| u32::try_from(kdf[k].as_u64().unwrap()).unwrap();
    let mut master = Key::default();
    if kdf["kdfType"] == 0 {
        let rounds = number("kdfIterations");
        pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), salt.as_bytes(), rounds, &mut master);
    } else {
        let params = Params::new(
            number("kdfMemory") * 1024,
            number("kdfIterations"),
            number("kdfParallelism"),
            Some(32),
        );
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params.unwrap())
            .hash_password_into(password.as_bytes(), &Sha256::digest(salt), &mut master)
            .unwrap();
    }
    let enc = mac(&master, &[b"enc", &[1]]);
    let auth = mac(&master, &[b"mac", &[1]]);
    let seal = |text: &str, iv: [u8; 16]| {
        let mut buffer = vec![0; text.len() + 16];
        buffer[..text.len()].copy_from_slice(text.as_bytes());
        let body = cbc::Encryptor::<aes::Aes256>::new(&enc.into(), &iv.into())
            .encrypt_padded::<Pkcs7>(&mut buffer, text.len())
            .unwrap();
        let tag = mac(&auth, &[&iv, body]);
        let [iv, body, tag] = [&iv[..], body, &tag].map(|b| STANDARD.encode(b));
        format!("2.{iv}|{body}|{tag}")
    };
    let mut file = json!({
        "encrypted": true,
        "passwordProtected": true,
        "salt": salt,
        "encKeyValidation_DO_NOT_EDIT": seal("5b9f1c5e-0f4c-4c36-9d0c-0d6f7d0c1c11", [3; 16]),
        "data": seal(&content.to_string(), [4; 16]),
    });
    for (key, value) in kdf.as_object().unwrap() {
        file[key] = value.clone();
    }
    file
}

fn bitwarden() -> Value {
    json!({ "encrypted": false,
        "folders": [{ "id": "f1", "name": "Work/Servers" }, { "id": "f2", "name": "Work" }],
        "items": [
            { "id": "1", "folderId": "f1", "name": "Panel", "type": 1, "notes": "s3cret-note",
              "login": { "username": "ana", "password": "s3cret-pass", "totp": "steam://s3cretkey",
                         "uris": [{ "uri": "https://panel.example/?t=s3cret-token" }] },
              "fields": [{ "name": "Recovery", "value": "s3cret-field", "type": 1 }] },
            { "id": "2", "folderId": "f2", "name": "Mail", "type": 1,
              "login": { "username": "ana", "password": "s3cret-mail", "totp": "GEZDGNBVGY3TQOJQ" } },
            { "id": "3", "folderId": null, "name": "Note", "type": 2, "notes": "s3cret-text" }
        ] })
}

#[tokio::test]
async fn bitwarden_plain() {
    let bench = Bench::new().await;
    let source = ImportSource::Bitwarden;
    let work = bench.project("Work", GroupScope::Credential).await;
    // The same name in another tree is not reused.
    bench.project("Servers", GroupScope::Host).await;
    let file = bench.file("bw.json", bitwarden().to_string());
    let preview = bench.preview(source, &file, None, None).await.unwrap();
    assert!(preview.plain_text);
    assert_clean(&preview, &["s3cret", "GEZDGN"]);
    let panel = &preview.entries[0];
    assert_eq!(panel.folder.as_deref(), Some("Work / Servers"));
    assert_eq!(panel.target, "ana · panel.example");
    assert_eq!(panel.password, ImportPassword::Saved);

    let made = bench.run(source, &file, None, None).await.unwrap();
    assert_eq!(made.credentials, 3);
    let panel = bench.credential("Panel").await;
    assert_eq!(bench.path(&panel).await, ["Work", "Servers"]);
    assert_eq!(bench.secret(panel.secret_id.as_ref()).await, "s3cret-pass");
    assert!(panel.totp_secret_id.is_none());
    let mut fields = Vec::new();
    for field in &panel.fields {
        assert!(!field.id.is_empty());
        let value = bench.secret(field.secret_id.as_ref()).await;
        fields.push((field.label.clone(), value));
    }
    let want = [
        ("totp", "steam://s3cretkey"),
        ("notes", "s3cret-note"),
        ("Recovery", "s3cret-field"),
    ];
    assert_eq!(fields, want.map(|(l, v)| (l.to_owned(), v.to_owned())));
    let mail = bench.credential("Mail").await;
    assert_eq!(mail.group_id.as_ref(), Some(&work), "existing project");
    let totp = bench.secret(mail.totp_secret_id.as_ref()).await;
    assert_eq!(totp, "GEZDGNBVGY3TQOJQ");
    assert!(bench.credential("Note").await.group_id.is_none());

    let again = bench.preview(source, &file, None, None).await.unwrap();
    assert!(again.entries.iter().all(|e| e.exists));
}

#[tokio::test]
async fn bitwarden_with_password() {
    let source = ImportSource::Bitwarden;
    for kdf in [
        json!({ "kdfType": 0, "kdfIterations": 10 }),
        json!({ "kdfType": 1, "kdfIterations": 1, "kdfMemory": 1, "kdfParallelism": 2 }),
    ] {
        let bench = Bench::new().await;
        let good = protect(&bitwarden(), "file password", kdf);
        let file = bench.file("bw.json", good.to_string());
        for password in [None, Some(""), Some("wrong")] {
            let error = bench.preview(source, &file, password, None).await;
            assert_eq!(error.unwrap_err().code, ErrorCode::WrongPassword);
        }
        let password = Some("file password");
        let preview = bench.preview(source, &file, password, None).await.unwrap();
        assert!(!preview.plain_text);
        assert_eq!(preview.entries.len(), 3);
        let made = bench.run(source, &file, password, None).await.unwrap();
        assert_eq!(made.credentials, 3);
        let mail = bench.credential("Mail").await;
        assert_eq!(bench.secret(mail.secret_id.as_ref()).await, "s3cret-mail");

        // One bit of the ciphertext, and one of the MAC.
        for part in [1, 2] {
            let mut bad = good.clone();
            let data = bad["data"].as_str().unwrap().to_owned();
            let mut parts: Vec<_> = data.split('|').map(str::to_owned).collect();
            let mut bytes = STANDARD.decode(&parts[part]).unwrap();
            bytes[0] ^= 1;
            parts[part] = STANDARD.encode(bytes);
            bad["data"] = parts.join("|").into();
            let file = bench.file("bad.json", bad.to_string());
            let error = bench.preview(source, &file, password, None).await;
            assert_eq!(error.unwrap_err().code, ErrorCode::Corrupted);
        }
    }
}

#[tokio::test]
async fn bitwarden_refused() {
    let bench = Bench::new().await;
    let source = ImportSource::Bitwarden;
    let kdf = json!({ "kdfType": 1, "kdfIterations": 1, "kdfMemory": 1, "kdfParallelism": 1 });
    let good = protect(&bitwarden(), "p", kdf);
    for (key, value) in [
        ("kdfMemory", json!(4_000_000)),
        ("kdfMemory", json!(null)),
        ("kdfIterations", json!(1_000_000)),
        ("kdfIterations", json!(-1)),
        ("kdfIterations", json!(0)),
        ("kdfParallelism", json!(1000)),
        ("kdfType", json!(7)),
        ("data", json!("2.AAAA|AAAA")),
        ("data", json!("0.AAAA|AAAA|AAAA")),
    ] {
        let mut bad = good.clone();
        bad[key] = value.clone();
        let file = bench.file("bad.json", bad.to_string());
        let error = bench.preview(source, &file, Some("p"), None).await;
        let error = error.unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput, "{key} {value}");
    }
    let mut slow = good;
    slow["kdfType"] = 0.into();
    slow["kdfIterations"] = 4_000_000_000_u32.into();
    let file = bench.file("slow.json", slow.to_string());
    let error = bench.preview(source, &file, Some("p"), None).await;
    assert_eq!(error.unwrap_err().code, ErrorCode::InvalidInput);

    let restricted =
        json!({ "encrypted": true, "encKeyValidation_DO_NOT_EDIT": "2.a|b|c", "items": [] });
    let file = bench.file("restricted.json", restricted.to_string());
    let error = bench.preview(source, &file, None, None).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Unsupported);
    assert!(error.message.contains("Password protected"));
}

/// Export made by Bitwarden itself, published at <https://github.com/xeor/test_files> (Unlicense).
#[tokio::test]
async fn bitwarden_real_file() {
    let bench = Bench::new().await;
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/bitwarden-password-protected.json");
    let source = ImportSource::Bitwarden;
    let error = bench.preview(source, &file, None, None).await;
    assert_eq!(error.unwrap_err().code, ErrorCode::WrongPassword);
    let preview = bench.preview(source, &file, Some("p4ssw0rd"), None).await;
    let preview = preview.unwrap();
    let names: Vec<_> = preview.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(
        names,
        ["test-files.example", "Mail", "API key", "Test card"]
    );
}

#[tokio::test]
async fn onepassword() {
    let bench = Bench::new().await;
    let source = ImportSource::Onepassword;
    let data = json!({ "accounts": [{ "attrs": { "accountName": "Ana" }, "vaults": [
        { "attrs": { "name": "Work/Shop", "type": "U" }, "items": [
            { "uuid": "a", "favIndex": 0, "state": "active", "categoryUuid": "001",
              "overview": { "title": "Panel", "url": "https://panel.example/", "tags": ["infra"] },
              "details": {
                "loginFields": [
                    { "value": "ana", "name": "u", "fieldType": "T", "designation": "username" },
                    { "value": "s3cret-pass", "name": "p", "fieldType": "P", "designation": "password" }
                ],
                "notesPlain": "s3cret-note",
                "sections": [{ "title": "", "fields": [
                    { "title": "one-time password", "id": "TOTP_1", "value": { "totp": "GEZDGNBVGY3TQOJQ" } }
                ] }]
              } },
            { "uuid": "b", "state": "archived", "categoryUuid": "001", "overview": { "title": "Old" } }
        ] }
    ] }] });
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, content) in [
        ("export.attributes", "{\"version\":3}".to_owned()),
        ("export.data", data.to_string()),
        ("files/x___photo.png", "png".to_owned()),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    let file = bench.file("x.1pux", zip.finish().unwrap().into_inner());

    let preview = bench.preview(source, &file, None, None).await.unwrap();
    assert!(preview.plain_text);
    assert_clean(&preview, &["s3cret", "GEZDGN"]);
    assert_eq!(preview.entries.len(), 1);
    let made = bench.run(source, &file, None, None).await.unwrap();
    assert_eq!(made.credentials, 1);
    let panel = bench.credential("Panel").await;
    assert_eq!(bench.path(&panel).await, ["Work/Shop"]);
    assert_eq!(panel.tags, ["infra"]);
    assert_eq!(bench.secret(panel.secret_id.as_ref()).await, "s3cret-pass");
    let totp = bench.secret(panel.totp_secret_id.as_ref()).await;
    assert_eq!(totp, "GEZDGNBVGY3TQOJQ");
    let again = bench.preview(source, &file, None, None).await.unwrap();
    assert!(again.entries[0].exists);

    let other = bench.file("bad.1pux", "not a zip");
    let error = bench.preview(source, &other, None, None).await;
    assert_eq!(error.unwrap_err().code, ErrorCode::InvalidInput);
}
