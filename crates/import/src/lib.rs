//! Brings in hosts from WinSCP, databases from DBeaver and credentials from `.env` files, Bitwarden
//! and 1Password. Secrets go straight from the file to the vault.
mod apply;
mod bitwarden;
mod credential;
mod dbeaver;
mod dotenv;
mod json;
pub mod obsidian;
mod onepassword;
mod winscp;

use credential::CredentialDraft;

use hostdeck_core::import::{
    ImportEntry, ImportPassword, ImportPreview, ImportSource, ImportSummary,
};
use hostdeck_core::model::{DbConnection, HostProtocol};
use hostdeck_core::{Error, Result, Secret};
use hostdeck_store::Store;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// A missing `path` searches the program's default location; with nothing there, returns
/// `NotFound`. A file that needs a `password` and got none, or the wrong one, returns
/// `WrongPassword`. `project` is where credentials without a folder of their own will go.
pub async fn preview(
    store: &Store,
    source: ImportSource,
    path: Option<PathBuf>,
    password: Option<Secret>,
    project: Option<&str>,
) -> Result<ImportPreview> {
    let loaded = load(source, path, password).await?;
    let known = apply::Known::load(store).await?;
    known.check_project(project)?;
    let entries = loaded.items.iter().map(|i| i.entry(&known, project));
    Ok(ImportPreview {
        path: loaded.path.display().to_string(),
        entries: entries.collect(),
        plain_text: loaded.plain_text,
    })
}

/// Creates the chosen records, with their folders, jump hosts and secrets. The parameters are those
/// of `preview`.
pub async fn run(
    store: &Store,
    source: ImportSource,
    path: Option<PathBuf>,
    password: Option<Secret>,
    ids: &[String],
    project: Option<&str>,
) -> Result<ImportSummary> {
    let mut items = load(source, path, password).await?.items;
    if let Some(missing) = ids.iter().find(|id| !items.iter().any(|i| i.id == **id)) {
        return Err(Error::not_found(missing));
    }
    items.retain(|i| ids.contains(&i.id));
    apply::run(store, items, project).await
}

struct Loaded {
    path: PathBuf,
    items: Vec<Item>,
    plain_text: bool,
}

async fn load(
    source: ImportSource,
    path: Option<PathBuf>,
    password: Option<Secret>,
) -> Result<Loaded> {
    let read = move || {
        let (path, items, plain_text) = match source {
            ImportSource::Winscp => {
                let (path, items) = winscp::load(path)?;
                (path, items, false)
            }
            ImportSource::Dbeaver => {
                let (path, items) = dbeaver::load(path)?;
                (path, items, false)
            }
            ImportSource::Dotenv => {
                let path = chosen(path)?;
                let items = dotenv::load(&path)?;
                (path, items, true)
            }
            ImportSource::Bitwarden => {
                let path = chosen(path)?;
                let (items, plain_text) = bitwarden::load(&path, password.as_ref())?;
                (path, items, plain_text)
            }
            ImportSource::Onepassword => {
                let path = chosen(path)?;
                let items = onepassword::load(&path)?;
                (path, items, true)
            }
        };
        Ok(Loaded {
            path,
            items,
            plain_text,
        })
    };
    tokio::task::spawn_blocking(read)
        .await
        .map_err(|_| Error::internal("reading the import file was interrupted"))?
}

/// Exports have no default location.
fn chosen(path: Option<PathBuf>) -> Result<PathBuf> {
    path.ok_or_else(|| Error::not_found("import file"))
}

/// Far above any real export, attachments aside, and small enough to keep in memory.
const MAX_TEXT: u64 = 64 << 20;

fn too_large() -> Error {
    Error::invalid("the file is too large to be an export")
}

fn read_text(path: &Path) -> Result<Zeroizing<Vec<u8>>> {
    let size = std::fs::metadata(path)
        .map_err(|e| Error::from(e).with_detail(path.display().to_string()))?
        .len();
    if size > MAX_TEXT {
        return Err(too_large());
    }
    read_file(path).map(Zeroizing::new)
}

fn read_file(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| Error::from(e).with_detail(path.display().to_string()))
}

/// Access to an SSH server, whether destination, jump or tunnel.
#[derive(Debug, Default)]
struct Login {
    address: String,
    port: u16,
    username: String,
    password: Option<Secret>,
    key_path: Option<String>,
    key: Option<Secret>,
    passphrase: Option<Secret>,
    agent: bool,
}

impl Login {
    fn label(&self) -> String {
        let user = match self.username.as_str() {
            "" => String::new(),
            user => format!("{user}@"),
        };
        format!("{user}{}:{}", self.address, self.port)
    }
}

#[derive(Debug)]
struct HostDraft {
    protocol: HostProtocol,
    login: Login,
    notes: String,
}

#[derive(Debug)]
struct DbDraft {
    connection: DbConnection,
    password: Option<Secret>,
}

#[derive(Debug)]
enum Draft {
    Host(HostDraft),
    Database(Box<DbDraft>),
    Credential(Box<CredentialDraft>),
    /// Unsupported protocol, driver or kind of item.
    Unsupported {
        kind: String,
        target: String,
    },
}

#[derive(Debug)]
struct Item {
    id: String,
    name: String,
    folder: Vec<String>,
    /// From the nearest to the farthest. For a database, the last one is the tunnel's host.
    jumps: Vec<Login>,
    password: ImportPassword,
    ignored: Vec<String>,
    draft: Draft,
}

impl Item {
    fn entry(&self, known: &apply::Known, project: Option<&str>) -> ImportEntry {
        let (target, unsupported, exists) = match &self.draft {
            Draft::Host(h) => {
                let scheme = match h.protocol {
                    HostProtocol::Ssh => "",
                    HostProtocol::Ftp => "ftp://",
                    HostProtocol::Ftps | HostProtocol::FtpsImplicit => "ftps://",
                };
                let target = format!("{scheme}{}", h.login.label());
                (target, None, known.host(&h.login).is_some())
            }
            Draft::Database(d) => (
                database_label(&d.connection),
                None,
                known.has_database(self, &d.connection),
            ),
            Draft::Credential(c) => (
                c.label(),
                None,
                known.has_credential(self, &c.credential, project),
            ),
            Draft::Unsupported { kind, target } => (target.clone(), Some(kind.clone()), false),
        };
        ImportEntry {
            id: self.id.clone(),
            name: self.name.clone(),
            folder: (!self.folder.is_empty()).then(|| self.folder.join(" / ")),
            target,
            via: self.jumps.iter().map(Login::label).collect(),
            password: self.password,
            unsupported,
            ignored: self.ignored.clone(),
            exists,
        }
    }
}

fn database_label(c: &DbConnection) -> String {
    if let Some(file) = &c.file_path {
        return file.clone();
    }
    let user = match c.username.as_str() {
        "" => String::new(),
        user => format!("{user}@"),
    };
    let database = c
        .database
        .iter()
        .map(|d| format!("/{d}"))
        .collect::<String>();
    format!("{user}{}:{}{database}", c.address, c.port)
}

/// Missing and empty mean the same in both programs.
fn filled(secret: Option<Secret>) -> Option<Secret> {
    secret.filter(|s| !s.is_empty())
}
