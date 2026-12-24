//! Conexões do DBeaver: `<workspace>/<projeto>/.dbeaver/data-sources*.json`, com as credenciais em
//! `credentials-config*.json`, ao lado.
use crate::{DbDraft, Draft, Item, Login, database_label, filled, read_file};
use aes::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
use hostdeck_core::import::ImportPassword;
use hostdeck_core::model::{DbConnection, DbDriver, Environment, TlsMode};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// Chave fixa do DBeaver, publicada no código dele. Só muda quando o projeto tem senha mestra.
const KEY: [u8; 16] = [
    0xba, 0xbb, 0x4a, 0x9f, 0x77, 0x4a, 0xb8, 0x53, 0xc9, 0x6c, 0x2d, 0x65, 0x3d, 0xfe, 0x54, 0x4a,
];

/// Conexão → seção (`#connection`, `network/ssh_tunnel`) → propriedade.
type Credentials = HashMap<String, HashMap<String, HashMap<String, Option<Secret>>>>;

pub fn load(path: Option<PathBuf>) -> Result<(PathBuf, Vec<Item>)> {
    let (shown, files) = match path {
        Some(file) => (file.clone(), vec![file]),
        None => {
            let base = data_dir().ok_or_else(|| Error::not_found("DBeaverData"))?;
            let files = installed(&base);
            if files.is_empty() {
                return Err(
                    Error::not_found("data-sources.json").with_detail(base.display().to_string())
                );
            }
            (base, files)
        }
    };
    let mut items = Vec::new();
    for file in &files {
        items.extend(read(file)?);
    }
    Ok((shown, items))
}

fn data_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA")?)
    } else if cfg!(target_os = "macos") {
        std::env::home_dir()?.join("Library")
    } else {
        match std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()) {
            Some(dir) => PathBuf::from(dir),
            None => std::env::home_dir()?.join(".local/share"),
        }
    };
    Some(base.join("DBeaverData"))
}

/// Arquivos de conexões de todos os projetos dos workspaces conhecidos.
fn installed(base: &Path) -> Vec<PathBuf> {
    let listed = std::fs::read_to_string(base.join(".workspaces")).unwrap_or_default();
    let mut workspaces: BTreeSet<PathBuf> = listed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect();
    workspaces.insert(base.join("workspace6"));
    let children = |dir: PathBuf| {
        let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
        entries.map(|e| e.path())
    };
    let mut files: Vec<PathBuf> = workspaces
        .into_iter()
        .flat_map(children)
        .flat_map(|project| children(project.join(".dbeaver")))
        .filter(|file| {
            let name = file
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            name.starts_with("data-sources") && name.ends_with(".json")
        })
        .collect();
    files.sort();
    files
}

fn read(file: &Path) -> Result<Vec<Item>> {
    let wrong = || {
        Error::new(
            ErrorCode::InvalidInput,
            "the file is not a DBeaver data-sources.json",
        )
        .with_detail(file.display().to_string())
    };
    // Arquivos antigos podem trazer senhas em texto puro.
    let bytes = Zeroizing::new(read_file(file)?);
    let root: Value = serde_json::from_slice(&bytes).map_err(|_| wrong())?;
    let connections = root["connections"].as_object().ok_or_else(wrong)?;
    let credentials = credentials(file)?;
    let source = Source {
        profiles: &root["network-profiles"],
        credentials: credentials.as_ref(),
    };
    Ok(connections
        .iter()
        .map(|(id, value)| source.item(file, id, value))
        .collect())
}

/// `None` quando existem, mas estão cifradas com a senha mestra do projeto.
fn credentials(data_sources: &Path) -> Result<Option<Credentials>> {
    let name = data_sources.file_name().and_then(|n| n.to_str());
    let suffix = name
        .and_then(|n| n.strip_prefix("data-sources"))
        .unwrap_or(".json");
    let path = data_sources.with_file_name(format!("credentials-config{suffix}"));
    match read_file(&path) {
        Ok(bytes) => Ok(decrypt(&Zeroizing::new(bytes))),
        Err(e) if e.code == ErrorCode::NotFound => Ok(Some(Credentials::new())),
        Err(e) => Err(e),
    }
}

fn decrypt(bytes: &[u8]) -> Option<Credentials> {
    let (iv, body) = bytes.split_first_chunk::<16>()?;
    let mut buffer = Zeroizing::new(body.to_vec());
    let plain = cbc::Decryptor::<aes::Aes128>::new(&KEY.into(), &(*iv).into())
        .decrypt_padded::<Pkcs7>(&mut buffer)
        .ok()?;
    serde_json::from_slice(plain).ok()
}

struct Source<'a> {
    profiles: &'a Value,
    /// `None` quando ilegíveis.
    credentials: Option<&'a Credentials>,
}

/// Túnel, proxy ou TLS ligado à conexão, com o lugar das credenciais dele.
struct Handler<'a> {
    name: &'a str,
    config: &'a Value,
    owner: String,
    section: String,
}

impl Source<'_> {
    fn secret(&self, owner: &str, section: &str, key: &str) -> Option<Secret> {
        let value = self.credentials?.get(owner)?.get(section)?.get(key)?;
        filled(value.clone())
    }

    /// Versões antigas gravavam usuário e senha no próprio JSON, e o DBeaver ainda os aceita.
    fn credential(&self, owner: &str, section: &str, config: &Value, key: &str) -> Option<Secret> {
        filled(config[key].as_str().map(Secret::new)).or_else(|| self.secret(owner, section, key))
    }

    fn item(&self, file: &Path, id: &str, value: &Value) -> Item {
        let config = &value["configuration"];
        let handlers = self.handlers(id, config);
        let mut ignored = Vec::new();
        let mut connection = connection(value);
        let mut jumps = Vec::new();
        for h in &handlers {
            let p = &h.config["properties"];
            match h.name {
                "ssh_tunnel" => {
                    jumps = self.tunnel(h, &mut ignored);
                    // Endereço do banco visto do servidor SSH, quando difere do principal.
                    if let Some(host) = text(&p["remoteHost"]) {
                        connection.address = host;
                    }
                    if let Some(port) = port(&p["remotePort"]) {
                        connection.port = port;
                    }
                }
                "mysql_ssl" | "postgre_ssl" => {
                    connection.tls = tls(h.name, p);
                    connection.ca_cert_path = text(&p["ssl.ca.cert"]);
                    if text(&p["ssl.client.cert"]).is_some() {
                        ignored.push("SSL client certificate".to_owned());
                    }
                }
                other => ignored.push(other.to_owned()),
            }
        }
        if let Some(model) = text(&config["auth-model"]).filter(|m| m != "native") {
            ignored.push(model);
        }
        let main = |key| self.credential(id, "#connection", config, key);
        connection.username = main("user")
            .map(|u| u.expose().to_owned())
            .unwrap_or_default();
        let password = main("password");
        let state = match (&password, self.credentials) {
            (Some(_), _) => ImportPassword::Saved,
            (None, None) if value["save-password"] == true && connection.file_path.is_none() => {
                ImportPassword::Unreadable
            }
            _ => ImportPassword::None,
        };
        let name = connection.name.clone();
        let draft = match driver(value) {
            Some(_) => Draft::Database(Box::new(DbDraft {
                connection,
                password,
            })),
            None => Draft::Unsupported {
                kind: text(&value["driver"])
                    .or_else(|| text(&value["provider"]))
                    .unwrap_or_else(|| "?".into()),
                target: database_label(&connection),
            },
        };
        Item {
            // O mesmo id pode aparecer em dois projetos.
            id: format!("{}#{id}", file.display()),
            name,
            folder: text(&value["folder"])
                .map(|f| f.split('/').map(str::to_owned).collect())
                .unwrap_or_default(),
            jumps,
            password: state,
            ignored,
            draft,
        }
    }

    /// Os do perfil de rede compartilhado, quando a conexão usa um, e os próprios dela.
    fn handlers<'v>(&'v self, id: &str, config: &'v Value) -> Vec<Handler<'v>> {
        let own = config["handlers"].as_object().into_iter().flatten();
        let mut out: Vec<Handler<'v>> = own
            .map(|(name, config)| Handler {
                name,
                config,
                owner: id.to_owned(),
                section: format!("network/{name}"),
            })
            .collect();
        if let Some(profile) = text(&config["config-profile"]) {
            let shared = self.profiles[&profile]["handlers"].as_object();
            for (name, config) in shared.into_iter().flatten() {
                out.retain(|h| h.name != name);
                out.push(Handler {
                    name,
                    config,
                    owner: format!("profile:{profile}"),
                    section: format!("network/{name}/profile/{profile}"),
                });
            }
        }
        out.retain(|h| h.config["enabled"] == true);
        out
    }

    /// Saltos e, por último, o host do túnel.
    fn tunnel(&self, h: &Handler<'_>, ignored: &mut Vec<String>) -> Vec<Login> {
        const MAX_JUMPS: usize = 5;
        let p = &h.config["properties"];
        let prefixes = (0..MAX_JUMPS)
            .map(|i| format!("jumpServer{i}."))
            .take_while(|prefix| truthy(&p[format!("{prefix}enabled")]))
            .chain([String::new()]);
        let mut out = Vec::new();
        for prefix in prefixes {
            let key = |name: &str| format!("{prefix}{name}");
            let Some(address) = text(&p[key("host")]) else {
                ignored.push(h.name.to_owned());
                return Vec::new();
            };
            let secret = |name: &str| self.secret(&h.owner, &h.section, &key(name));
            let (username, password) = if prefix.is_empty() {
                let main = |k| self.credential(&h.owner, &h.section, h.config, k);
                (
                    main("user").map(|u| u.expose().to_owned()),
                    main("password"),
                )
            } else {
                (text(&p[key("name")]), secret("password"))
            };
            let mut login = Login {
                address,
                port: port(&p[key("port")]).unwrap_or(22),
                username: username.unwrap_or_default(),
                ..Login::default()
            };
            match p[key("authType")].as_str() {
                Some("PUBLIC_KEY") => {
                    login.key_path = text(&p[key("keyPath")]);
                    if login.key_path.is_none() {
                        login.key = secret("keyValue");
                    }
                    login.passphrase = password;
                }
                Some("AGENT") => login.agent = true,
                _ => login.password = password,
            }
            out.push(login);
        }
        out
    }
}

fn driver(value: &Value) -> Option<DbDriver> {
    match (value["provider"].as_str()?, value["driver"].as_str()) {
        ("mysql", _) => Some(DbDriver::Mysql),
        ("postgresql", _) => Some(DbDriver::Postgres),
        ("sqlite", _) | (_, Some("sqlite_jdbc")) => Some(DbDriver::Sqlite),
        _ => None,
    }
}

/// Tudo o que não depende de credenciais nem de rede.
fn connection(value: &Value) -> DbConnection {
    let config = &value["configuration"];
    let kind = driver(value).unwrap_or_default();
    let url = text(&config["url"]).unwrap_or_default();
    let mut out = DbConnection {
        name: text(&value["name"]).unwrap_or_default(),
        driver: kind,
        read_only: value["read-only"] == true,
        // "dev" é o tipo que o DBeaver dá a toda conexão nova, então não diz nada.
        environment: match config["type"].as_str() {
            Some("prod") => Environment::Production,
            Some("test") => Environment::Staging,
            _ => Environment::None,
        },
        ..DbConnection::default()
    };
    if kind == DbDriver::Sqlite {
        out.tls = TlsMode::Disabled;
        out.file_path = text(&config["database"])
            .or_else(|| url.strip_prefix("jdbc:sqlite:").map(str::to_owned));
        return out;
    }
    let from_url = parse_url(&url);
    // Conexão descrita só pela URL: os outros campos podem ser restos de uma edição anterior.
    let by_url = config["configurationType"] == "URL" || text(&config["host"]).is_none();
    let (address, port_number, database) = match from_url {
        Some(parts) if by_url => parts,
        _ => (
            text(&config["host"]).unwrap_or_default(),
            port(&config["port"]),
            text(&config["database"]),
        ),
    };
    out.address = address;
    out.port = port_number.unwrap_or(if kind == DbDriver::Postgres {
        5432
    } else {
        3306
    });
    out.database = database;
    out
}

/// `jdbc:<driver>://host[:porta][/banco][?opções]`
fn parse_url(url: &str) -> Option<(String, Option<u16>, Option<String>)> {
    let rest = url.strip_prefix("jdbc:")?.split_once("://")?.1;
    let rest = rest.split(['?', ';']).next()?;
    let (server, database) = rest.split_once('/').unwrap_or((rest, ""));
    let (host, port) = match server.strip_prefix('[').and_then(|s| s.split_once(']')) {
        Some((v6, port)) => (v6, port.strip_prefix(':')),
        None => match server.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (server, None),
        },
    };
    (!host.is_empty()).then(|| {
        (
            host.to_owned(),
            port.and_then(|p| p.parse().ok()),
            Some(database.to_owned()).filter(|d| !d.is_empty()),
        )
    })
}

fn tls(handler: &str, p: &Value) -> TlsMode {
    if handler == "mysql_ssl" {
        // O driver do MySQL confere a autoridade, mas não o nome do servidor.
        return match (truthy(&p["ssl.verify.server"]), truthy(&p["ssl.require"])) {
            (true, _) => TlsMode::VerifyCa,
            (false, true) => TlsMode::Required,
            (false, false) => TlsMode::Preferred,
        };
    }
    match p["sslMode"].as_str().unwrap_or_default() {
        "disable" => TlsMode::Disabled,
        "allow" | "prefer" => TlsMode::Preferred,
        "require" => TlsMode::Required,
        "verify-ca" => TlsMode::VerifyCa,
        // Sem modo escolhido, o driver do PostgreSQL faz a verificação completa.
        _ => TlsMode::VerifyFull,
    }
}

/// O DBeaver grava números e booleanos ora como tais, ora como texto.
fn port(v: &Value) -> Option<u16> {
    let n = match v {
        Value::String(s) => s.trim().parse().ok(),
        v => v.as_u64().and_then(|n| u16::try_from(n).ok()),
    };
    n.filter(|n| *n != 0)
}

fn truthy(v: &Value) -> bool {
    *v == true || *v == "true"
}

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn urls() {
        let parse = |u| parse_url(u).unwrap();
        assert_eq!(
            parse("jdbc:mysql://db.exemplo:3307/loja?useSSL=false"),
            ("db.exemplo".into(), Some(3307), Some("loja".into()))
        );
        assert_eq!(
            parse("jdbc:postgresql://[::1]:5433/"),
            ("::1".into(), Some(5433), None)
        );
        assert_eq!(parse("jdbc:mariadb://h"), ("h".into(), None, None));
        assert!(parse_url("jdbc:sqlite:C:/x.db").is_none());
    }

    #[test]
    fn network_profile_and_jumps() {
        let profiles = json!({ "rede": { "handlers": {
            "ssh_tunnel": { "enabled": true, "properties": {
                "host": "gw", "port": "2200", "authType": "PUBLIC_KEY", "keyPath": "/k",
                "remoteHost": "interno", "remotePort": 3310,
                "jumpServer0.enabled": "true", "jumpServer0.host": "salto",
                "jumpServer0.name": "ana", "jumpServer1.enabled": false
            } },
            "socks_proxy": { "enabled": true },
            "http_proxy": { "enabled": false }
        } } });
        let credentials: Credentials = serde_json::from_value(json!({ "profile:rede": {
            "network/ssh_tunnel/profile/rede": {
                "user": "bob", "password": "frase", "jumpServer0.password": "pulo"
            }
        } }))
        .unwrap();
        let source = Source {
            profiles: &profiles,
            credentials: Some(&credentials),
        };
        let value = json!({ "provider": "mysql", "driver": "mysql8", "name": "loja", "configuration": {
            "host": "x", "port": "3306", "type": "prod", "config-profile": "rede"
        } });
        let item = source.item(Path::new("f"), "id", &value);
        assert_eq!(item.jumps[0].label(), "ana@salto:22");
        assert_eq!(item.jumps[0].password.as_ref().unwrap().expose(), "pulo");
        assert_eq!(item.jumps[1].label(), "bob@gw:2200");
        assert_eq!(item.jumps[1].passphrase.as_ref().unwrap().expose(), "frase");
        assert!(item.jumps[1].password.is_none());
        assert_eq!(item.ignored, ["socks_proxy"]);
        let Draft::Database(d) = &item.draft else {
            unreachable!()
        };
        assert_eq!(
            (d.connection.address.as_str(), d.connection.port),
            ("interno", 3310)
        );
        assert_eq!(d.connection.environment, Environment::Production);
    }

    #[test]
    fn tls_modes() {
        let pg = |m: &str| tls("postgre_ssl", &json!({ "sslMode": m }));
        assert_eq!(pg("require"), TlsMode::Required);
        assert_eq!(pg(""), TlsMode::VerifyFull);
        let my = |v: &str, r: bool| {
            tls(
                "mysql_ssl",
                &json!({ "ssl.verify.server": v, "ssl.require": r }),
            )
        };
        assert_eq!(my("true", false), TlsMode::VerifyCa);
        assert_eq!(my("false", true), TlsMode::Required);
    }
}
