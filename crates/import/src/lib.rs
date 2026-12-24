//! Brings in hosts from WinSCP and databases from DBeaver. Passwords go straight from the file to
//! the vault.
mod apply;
mod dbeaver;
pub mod obsidian;
mod winscp;

use hostdeck_core::import::{
    ImportEntry, ImportPassword, ImportPreview, ImportSource, ImportSummary,
};
use hostdeck_core::model::{DbConnection, HostProtocol};
use hostdeck_core::{Error, Result, Secret};
use hostdeck_store::Store;
use std::path::{Path, PathBuf};

/// A missing `path` searches the program's default location; with nothing there, returns
/// `NotFound`.
pub async fn preview(
    store: &Store,
    source: ImportSource,
    path: Option<PathBuf>,
) -> Result<ImportPreview> {
    let (path, items) = load(source, path).await?;
    let known = apply::Known::load(store).await?;
    let entries = items.iter().map(|i| i.entry(&known)).collect();
    Ok(ImportPreview {
        path: path.display().to_string(),
        entries,
    })
}

/// Creates the chosen records, with their folders, jump hosts and secrets.
pub async fn run(
    store: &Store,
    source: ImportSource,
    path: Option<PathBuf>,
    ids: &[String],
) -> Result<ImportSummary> {
    let (_, mut items) = load(source, path).await?;
    if let Some(missing) = ids.iter().find(|id| !items.iter().any(|i| i.id == **id)) {
        return Err(Error::not_found(missing));
    }
    items.retain(|i| ids.contains(&i.id));
    apply::run(store, items).await
}

async fn load(source: ImportSource, path: Option<PathBuf>) -> Result<(PathBuf, Vec<Item>)> {
    let read = move || match source {
        ImportSource::Winscp => winscp::load(path),
        ImportSource::Dbeaver => dbeaver::load(path),
    };
    tokio::task::spawn_blocking(read)
        .await
        .map_err(|_| Error::internal("reading the import file was interrupted"))?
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
    /// Unsupported protocol or driver.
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
    fn entry(&self, known: &apply::Known) -> ImportEntry {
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
