//! Turns records into destinations ready to connect, with the secrets in hand.
use crate::state::{AppState, Connector};
use hostdeck_core::db::DbTarget;
use hostdeck_core::model::{
    AuthConfig, AuthMethodKind, DbConnection, DbDriver, Environment, Host, HostProtocol, Identity,
};
use hostdeck_core::ssh::{AuthPrompt, AuthPromptField, SshAuth, SshTarget};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_ssh::LocalTunnel;
use hostdeck_store::Store;
use hostdeck_transfer::{FtpTarget, FtpTls};
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;

const MAX_JUMPS: usize = 8;

pub fn local_user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default()
}

pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(Into::into)
}

fn expand_home(path: &str) -> PathBuf {
    match (
        path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")),
        home(),
    ) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => path.into(),
    }
}

pub async fn ssh_target(c: &Connector, host_id: &str) -> Result<SshTarget> {
    let host: Host = c.store.get(host_id).await?;
    let mut jumps = Vec::new();
    for id in jump_chain(&c.store, &host).await? {
        let jump: Host = c.store.get(&id).await?;
        jumps.push(single(c, &jump).await?);
    }
    let mut target = single(c, &host).await?;
    target.jumps = jumps;
    Ok(target)
}

/// Jumps in connection order. The first one may have its own jumps, which come before it.
async fn jump_chain(store: &Store, host: &Host) -> Result<Vec<String>> {
    let mut chain = host.jump_host_ids.clone();
    while let Some(first) = chain.first().cloned() {
        let before = store.get::<Host>(&first).await?.jump_host_ids;
        if before.is_empty() {
            break;
        }
        chain.splice(0..0, before);
        if chain.len() > MAX_JUMPS {
            break;
        }
    }
    let mut seen = std::collections::HashSet::from([host.id.clone()]);
    if chain.len() > MAX_JUMPS || !chain.iter().all(|id| seen.insert(id.clone())) {
        return Err(Error::invalid(
            "jump hosts form a loop or a chain that is too long",
        ));
    }
    Ok(chain)
}

async fn login(c: &Connector, host: &Host) -> Result<(String, AuthConfig)> {
    Ok(match &host.identity_id {
        Some(id) => {
            let identity: Identity = c.store.get(id).await?;
            (identity.username, identity.auth)
        }
        None => (host.username.clone(), host.auth.clone()),
    })
}

/// `None` for an SSH host.
pub async fn ftp_target(c: &Connector, host_id: &str) -> Result<Option<FtpTarget>> {
    let host: Host = c.store.get(host_id).await?;
    let tls = match host.protocol {
        HostProtocol::Ssh => return Ok(None),
        HostProtocol::Ftp => FtpTls::None,
        HostProtocol::Ftps => FtpTls::Explicit,
        HostProtocol::FtpsImplicit => FtpTls::Implicit,
    };
    let (username, auth) = login(c, &host).await?;
    let password = match secret(&c.store, auth.password_secret_id.as_deref()).await? {
        Some(password) => password,
        None if username.is_empty() => Secret::new(""),
        None => ask_password(c, &host.name, &username).await?,
    };
    Ok(Some(FtpTarget {
        address: host.address,
        port: if host.port == 0 {
            host.protocol.default_port()
        } else {
            host.port
        },
        username,
        password,
        tls,
    }))
}

async fn single(c: &Connector, host: &Host) -> Result<SshTarget> {
    if !host.protocol.is_ssh() {
        return Err(Error::new(
            ErrorCode::Unsupported,
            format!("{} is an FTP host: it only has files", host.name),
        ));
    }
    let (username, auth) = login(c, host).await?;
    let username = if username.is_empty() {
        local_user()
    } else {
        username
    };
    Ok(SshTarget {
        host_id: host.id.clone(),
        label: host.name.clone(),
        address: host.address.clone(),
        port: if host.port == 0 { 22 } else { host.port },
        auth: methods(c, &host.name, &username, &auth).await?,
        username,
        jumps: Vec::new(),
        keepalive_secs: host.keepalive_secs,
        auto_reconnect: host.auto_reconnect,
    })
}

async fn methods(
    c: &Connector,
    label: &str,
    user: &str,
    auth: &AuthConfig,
) -> Result<Vec<SshAuth>> {
    use AuthMethodKind as K;
    let default = [K::Agent, K::PrivateKey, K::Password, K::KeyboardInteractive];
    let explicit = !auth.methods.is_empty();
    let mut out = Vec::new();
    for kind in if explicit {
        &auth.methods[..]
    } else {
        &default[..]
    } {
        match kind {
            K::Agent => out.push(SshAuth::Agent),
            K::KeyboardInteractive => out.push(SshAuth::KeyboardInteractive),
            K::PrivateKey => {
                let pem = match (&auth.key_secret_id, &auth.key_path) {
                    (Some(id), _) => c.store.secret_get(id).await?,
                    (None, Some(path)) => read_key(path).await?,
                    (None, None) => continue,
                };
                let passphrase = secret(&c.store, auth.passphrase_secret_id.as_deref()).await?;
                out.push(SshAuth::PrivateKey { pem, passphrase });
            }
            K::Password => match secret(&c.store, auth.password_secret_id.as_deref()).await? {
                Some(password) => out.push(SshAuth::Password(password)),
                // Password chosen but not saved: ask on every connection.
                None if explicit => {
                    out.push(SshAuth::Password(ask_password(c, label, user).await?))
                }
                None => {}
            },
        }
    }
    Ok(out)
}

async fn ask_password(c: &Connector, label: &str, user: &str) -> Result<Secret> {
    let prompt = AuthPrompt {
        host_label: label.to_owned(),
        name: String::new(),
        instructions: String::new(),
        prompts: vec![AuthPromptField {
            label: format!("{user} · password"),
            echo: false,
        }],
    };
    c.delegate
        .ask(prompt)
        .await?
        .into_iter()
        .next()
        .ok_or_else(Error::cancelled)
}

async fn read_key(path: &str) -> Result<Secret> {
    tokio::fs::read_to_string(expand_home(path))
        .await
        .map(Secret::new)
        .map_err(|e| {
            let e = Error::from(e);
            Error::new(
                e.code,
                format!("could not read the private key {path}: {}", e.message),
            )
        })
}

async fn secret(store: &Store, id: Option<&str>) -> Result<Option<Secret>> {
    match id {
        Some(id) => store.secret_get(id).await.map(Some),
        None => Ok(None),
    }
}

/// Destination of the database. With a host, opens the tunnel, which must live as long as the
/// session.
pub async fn db_target(
    app: &AppState,
    db: &DbConnection,
    typed_password: Option<Secret>,
    cancel: &CancellationToken,
) -> Result<(DbTarget, Option<LocalTunnel>)> {
    let password = match typed_password {
        Some(p) => Some(p),
        None => secret(&app.store, db.password_secret_id.as_deref()).await?,
    };
    let mut target = plain_db_target(db, password);
    let mut tunnel = None;
    if let Some(host_id) = db_host(db) {
        let connection = app.connector.open(host_id, cancel).await?;
        let open = connection
            .open_local_tunnel(&target.address, target.port)
            .await?;
        target.server_name = Some(std::mem::replace(&mut target.address, "127.0.0.1".into()));
        target.port = open.port();
        tunnel = Some(open);
    }
    Ok((target, tunnel))
}

/// SSH host of the database; SQLite is always a local file.
pub fn db_host(db: &DbConnection) -> Option<&str> {
    db.host_id
        .as_deref()
        .filter(|_| db.driver != DbDriver::Sqlite)
}

/// Destination as the server sees it, without a tunnel.
pub async fn direct_db_target(store: &Store, db: &DbConnection) -> Result<DbTarget> {
    let password = secret(store, db.password_secret_id.as_deref()).await?;
    Ok(plain_db_target(db, password))
}

fn plain_db_target(db: &DbConnection, password: Option<Secret>) -> DbTarget {
    let default_port = match db.driver {
        DbDriver::Mysql => 3306,
        DbDriver::Postgres => 5432,
        DbDriver::Sqlite => 0,
    };
    DbTarget {
        connection_id: db.id.clone(),
        driver: db.driver,
        address: if db.address.is_empty() {
            "127.0.0.1".into()
        } else {
            db.address.clone()
        },
        port: if db.port == 0 { default_port } else { db.port },
        server_name: None,
        username: db.username.clone(),
        password,
        database: db.database.clone().filter(|d| !d.is_empty()),
        file_path: db.file_path.clone(),
        tls: db.tls,
        ca_cert_path: db.ca_cert_path.clone(),
        read_only: db.read_only,
    }
}

/// A database is production if it or the server it is on is.
pub async fn is_production(store: &Store, db: &DbConnection) -> Result<bool> {
    if db.environment == Environment::Production {
        return Ok(true);
    }
    match db_host(db) {
        Some(id) => match store.get::<Host>(id).await {
            Ok(host) => Ok(host.environment == Environment::Production),
            Err(e) if e.code == ErrorCode::NotFound => Ok(false),
            Err(e) => Err(e),
        },
        None => Ok(false),
    }
}
