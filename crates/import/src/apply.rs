//! Writing the chosen items.
use crate::{Draft, HostDraft, Item, Login};
use hostdeck_core::import::ImportSummary;
use hostdeck_core::model::{
    AuthConfig, AuthMethodKind, DbConnection, DbDriver, Group, GroupScope, Host, Identity,
};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_store::Store;

/// What already exists in the vault, to reuse and to warn about duplicates.
pub struct Known {
    groups: Vec<Group>,
    hosts: Vec<Host>,
    identities: Vec<Identity>,
    databases: Vec<DbConnection>,
}

impl Known {
    pub async fn load(store: &Store) -> Result<Self> {
        Ok(Self {
            groups: store.list().await?,
            hosts: store.list().await?,
            identities: store.list().await?,
            databases: store.list().await?,
        })
    }

    /// Host with the same address, port and user.
    pub fn host(&self, login: &Login) -> Option<&Host> {
        self.hosts.iter().find(|h| {
            h.address.eq_ignore_ascii_case(&login.address)
                && h.port == login.port
                && self.username(h) == login.username
        })
    }

    fn username<'a>(&'a self, host: &'a Host) -> &'a str {
        let id = host.identity_id.as_ref();
        id.and_then(|id| self.identities.iter().find(|i| i.id == *id))
            .map_or(&host.username, |i| &i.username)
    }

    pub fn has_database(&self, item: &Item, new: &DbConnection) -> bool {
        self.databases.iter().any(|d| {
            d.driver == new.driver
                && d.file_path == new.file_path
                && d.address.eq_ignore_ascii_case(&new.address)
                && d.port == new.port
                && d.username == new.username
                && d.database == new.database
                // "localhost" through different tunnels means different databases; the host
                // decides.
                && d.host_id.as_deref()
                    == item.jumps.last().map(|j| self.host(j).map_or("", |h| &h.id))
        })
    }
}

pub async fn run(store: &Store, mut items: Vec<Item>) -> Result<ImportSummary> {
    let mut to = Target {
        store,
        known: Known::load(store).await?,
        made: ImportSummary::default(),
    };
    // A jump that was also chosen goes in first, with its own name and folder.
    items.sort_by_key(|i| !i.jumps.is_empty());
    for item in items {
        to.add(item).await?;
    }
    Ok(to.made)
}

struct Target<'a> {
    store: &'a Store,
    known: Known,
    made: ImportSummary,
}

impl Target<'_> {
    async fn add(&mut self, item: Item) -> Result<()> {
        match item.draft {
            Draft::Unsupported { kind, .. } => Err(Error::new(
                ErrorCode::Unsupported,
                format!("{kind} is not supported"),
            )),
            Draft::Host(HostDraft {
                protocol,
                login,
                notes,
            }) => {
                let jump_host_ids = self.jumps(item.jumps).await?;
                let group_id = self.group(&item.folder, GroupScope::Host).await?;
                let host = Host {
                    name: item.name,
                    protocol,
                    group_id,
                    jump_host_ids,
                    notes,
                    ..Host::default()
                };
                self.host(host, login).await?;
                Ok(())
            }
            Draft::Database(draft) => {
                let mut connection = draft.connection;
                // The list of jumps belongs to the tunnel's host, not to the database.
                connection.host_id = self.jumps(item.jumps).await?.into_iter().next();
                let folder: Vec<_> = item.folder.into_iter().filter(|f| !f.is_empty()).collect();
                connection.group_id = self.group(&folder, GroupScope::Database).await?;
                if connection.driver != DbDriver::Sqlite {
                    connection.password_secret_id = self.secret(draft.password).await?;
                }
                let saved = self.store.save(&connection).await?;
                self.known.databases.push(saved);
                self.made.databases += 1;
                Ok(())
            }
        }
    }

    /// Creates the missing hosts along the way. Returns the id of the last one, which already
    /// points to the others, or nothing when the connection is direct.
    async fn jumps(&mut self, path: Vec<Login>) -> Result<Vec<String>> {
        let mut last = Vec::new();
        for login in path {
            let id = match self.known.host(&login) {
                Some(host) => host.id.clone(),
                None => {
                    let host = Host {
                        name: login.address.clone(),
                        jump_host_ids: last,
                        ..Host::default()
                    };
                    self.host(host, login).await?
                }
            };
            last = vec![id];
        }
        Ok(last)
    }

    async fn host(&mut self, base: Host, login: Login) -> Result<String> {
        use AuthMethodKind as K;
        let has_key = login.key_path.is_some() || login.key.is_some();
        // There are no jumps or keys in FTP.
        let ssh = base.protocol.is_ssh();
        let methods = [
            (has_key, K::PrivateKey),
            (login.agent, K::Agent),
            // With nothing saved, the password is asked on every connection, as in the source
            // programs.
            (
                !ssh || login.password.is_some() || !(has_key || login.agent),
                K::Password,
            ),
            (ssh, K::KeyboardInteractive),
        ];
        let host = Host {
            address: login.address,
            port: login.port,
            username: login.username,
            auth: AuthConfig {
                methods: methods.into_iter().filter(|m| m.0).map(|m| m.1).collect(),
                password_secret_id: self.secret(login.password).await?,
                key_secret_id: self.secret(login.key).await?,
                key_path: login.key_path,
                passphrase_secret_id: self.secret(login.passphrase).await?,
            },
            keepalive_secs: 30,
            auto_reconnect: true,
            ..base
        };
        let saved = self.store.save(&host).await?;
        let id = saved.id.clone();
        self.known.hosts.push(saved);
        self.made.hosts += 1;
        Ok(id)
    }

    async fn secret(&self, value: Option<Secret>) -> Result<Option<String>> {
        match value {
            Some(v) => self.store.secret_set(None, &v).await.map(Some),
            None => Ok(None),
        }
    }

    /// Group for the path, creating the missing levels.
    async fn group(&mut self, path: &[String], scope: GroupScope) -> Result<Option<String>> {
        let mut parent: Option<String> = None;
        for name in path {
            let found = self
                .known
                .groups
                .iter()
                .find(|g| g.name == *name && g.parent_id == parent && g.scope == scope);
            let id = match found {
                Some(g) => g.id.clone(),
                None => {
                    let group = Group {
                        name: name.clone(),
                        parent_id: parent,
                        scope,
                        ..Group::default()
                    };
                    let saved = self.store.save(&group).await?;
                    let id = saved.id.clone();
                    self.known.groups.push(saved);
                    id
                }
            };
            parent = Some(id);
        }
        Ok(parent)
    }
}
