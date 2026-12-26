//! `WinSCP.ini`: sections `[Sessions\Folder/Name]`, with names and values escaped as `%XX`.
use crate::{Draft, HostDraft, Item, Login, filled, read_file};
use portopus_core::import::ImportPassword;
use portopus_core::model::HostProtocol;
use portopus_core::{Error, ErrorCode, Result, Secret};
use std::collections::HashMap;
use std::path::PathBuf;
use zeroize::Zeroizing;

const BOM: &[u8] = b"\xEF\xBB\xBF";
const PREFIX: &str = r"Sessions\";

pub fn load(path: Option<PathBuf>) -> Result<(PathBuf, Vec<Item>)> {
    // On Windows the default is the registry; the file only exists in portable mode or when
    // exported.
    let path = path
        .or_else(|| std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("WinSCP.ini")))
        .ok_or_else(|| Error::not_found("WinSCP.ini"))?;
    let bytes = Zeroizing::new(read_file(&path)?);
    let text = Zeroizing::new(decode(&bytes));
    let sections = sections(&text);
    if !text.contains("[Configuration") && sections.is_empty() {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "the file is not a WinSCP configuration",
        ));
    }
    Ok((path, sections.iter().filter_map(item).collect()))
}

/// Windows text: UTF-8 (with or without BOM), UTF-16 with BOM or, failing that, one byte per
/// letter.
fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
        let units = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c));
        return char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect();
    }
    let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => bytes.iter().map(|b| char::from(*b)).collect(),
    }
}

struct Section<'a> {
    id: &'a str,
    values: HashMap<&'a str, &'a str>,
}

impl Section<'_> {
    fn text(&self, key: &str) -> String {
        self.values
            .get(key)
            .map(|v| unescape(v))
            .unwrap_or_default()
    }
    fn number(&self, key: &str) -> Option<i64> {
        self.values.get(key)?.trim().parse().ok()
    }
    fn port(&self, key: &str) -> u16 {
        self.number(key)
            .and_then(|p| u16::try_from(p).ok())
            .filter(|p| *p != 0)
            .unwrap_or(22)
    }

    /// Access described by `<prefix>HostName`, `<prefix>UserName` and company.
    fn login(&self, prefix: &str) -> (Login, ImportPassword) {
        let key = |name: &str| format!("{prefix}{name}");
        let (address, username) = (self.text(&key("HostName")), self.text(&key("UserName")));
        let (password, state) = self.password(&key("Password"), &format!("{username}{address}"));
        // Old configurations keep `user@host` in the address.
        let (address, username) = match address.rsplit_once('@') {
            Some((user, host)) if username.is_empty() => (host.to_owned(), user.to_owned()),
            _ => (address, username),
        };
        let login = Login {
            address,
            port: self.port(&key("PortNumber")),
            username,
            password,
            key_path: Some(self.text(&key("PublicKeyFile"))).filter(|p| !p.is_empty()),
            ..Login::default()
        };
        (login, state)
    }

    fn password(&self, name: &str, key: &str) -> (Option<Secret>, ImportPassword) {
        if let Some(plain) = self.values.get(format!("{name}Plain").as_str()) {
            return saved(Some(Secret::new(unescape(plain))));
        }
        match self.values.get(name).filter(|v| !v.is_empty()) {
            None => (None, ImportPassword::None),
            Some(hidden) => match reveal(hidden, key) {
                Some(password) => saved(Some(password)),
                None => (None, ImportPassword::Unreadable),
            },
        }
    }
}

fn saved(password: Option<Secret>) -> (Option<Secret>, ImportPassword) {
    match filled(password) {
        Some(p) => (Some(p), ImportPassword::Saved),
        None => (None, ImportPassword::None),
    }
}

fn sections(text: &str) -> Vec<Section<'_>> {
    let mut out: Vec<Section<'_>> = Vec::new();
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let id = name.strip_prefix(PREFIX);
            inside = id.is_some();
            out.extend(id.map(|id| Section {
                id,
                values: HashMap::new(),
            }));
        } else if inside
            && let Some((key, value)) = line.split_once('=')
            && let Some(section) = out.last_mut()
        {
            section.values.insert(key, value);
        }
    }
    out
}

fn item(s: &Section<'_>) -> Option<Item> {
    let (login, password) = s.login("");
    // Template for new sessions, or a workspace tab that only points to another session.
    if login.address.is_empty() || s.number("IsWorkspace") == Some(1) {
        return None;
    }
    let path = unescape(s.id);
    let mut folder: Vec<String> = path
        .split('/')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect();
    let name = folder.pop()?;
    let protocol = protocol(s);
    let mut jumps = Vec::new();
    let mut ignored = Vec::new();
    if s.number("Tunnel") == Some(1) {
        match protocol {
            Ok(HostProtocol::Ssh) => jumps.push(s.login("Tunnel").0),
            _ => ignored.push("Tunnel".to_owned()),
        }
    }
    if s.number("ProxyMethod").is_some_and(|m| m != 0) {
        ignored.push("Proxy".to_owned());
    }
    let draft = match protocol {
        Ok(protocol) => Draft::Host(HostDraft {
            protocol,
            login: Login {
                key_path: login.key_path.filter(|_| protocol.is_ssh()),
                ..login
            },
            notes: s.text("Note"),
        }),
        Err(kind) => Draft::Unsupported {
            kind,
            target: login.label(),
        },
    };
    Some(Item {
        id: s.id.to_owned(),
        name,
        folder,
        jumps,
        password,
        ignored,
        draft,
    })
}

/// SFTP and SCP run over SSH. `Err` carries the name of what is not supported.
fn protocol(s: &Section<'_>) -> Result<HostProtocol, String> {
    let name = match s.number("FSProtocol").unwrap_or(1) {
        0..=2 => return Ok(HostProtocol::Ssh),
        5 => {
            return Ok(match s.number("Ftps").unwrap_or(0) {
                0 => HostProtocol::Ftp,
                1 => HostProtocol::FtpsImplicit,
                _ => HostProtocol::Ftps,
            });
        }
        6 => "WebDAV",
        7 => "S3",
        n => return Err(format!("#{n}")),
    };
    Err(name.to_owned())
}

/// `%XX` becomes a byte; with a BOM at the start the text is UTF-8, without one each byte is a
/// letter.
fn unescape(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let mut rest = s.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        let code = match (b, tail) {
            (b'%', [a, b, ..]) => hex(*a).zip(hex(*b)).map(|(a, b)| a << 4 | b),
            _ => None,
        };
        out.push(code.unwrap_or(b));
        rest = if code.is_some() { &tail[2..] } else { tail };
    }
    decode(&out)
}

fn hex(c: u8) -> Option<u8> {
    char::from(c)
        .to_digit(16)
        .and_then(|d| u8::try_from(d).ok())
}

/// Undoes WinSCP's scrambling, which uses no secret at all. `None` when the password is encrypted
/// with the master password or does not belong to this user and server.
fn reveal(hidden: &str, key: &str) -> Option<Secret> {
    const FLAG: u8 = 0xFF;
    let mut bytes = hidden
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[a, b]| Some(!((hex(*a)? << 4 | hex(*b)?) ^ 0xA3)));
    let mut next = || bytes.next().flatten();
    let flag = next()?;
    let len = match flag {
        FLAG => match next()? {
            0 => usize::from(next()?),
            2 => usize::from(next()?) << 8 | usize::from(next()?),
            _ => return None,
        },
        old => usize::from(old),
    };
    for _ in 0..next()? {
        next()?;
    }
    let mut plain = Zeroizing::new(Vec::with_capacity(len));
    for _ in 0..len {
        plain.push(next()?);
    }
    let text = std::str::from_utf8(&plain).ok()?;
    let password = if flag == FLAG {
        text.strip_prefix(key)?
    } else {
        text
    };
    Some(Secret::new(password))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn hide(version: &[u8], text: &str) -> String {
        // Three padding bytes before the text, as WinSCP does with a random number.
        let head = [&[0xFF], version, &[3, 9, 9, 9]].concat();
        head.iter()
            .chain(text.as_bytes())
            .map(|b| format!("{:02X}", !b ^ 0xA3))
            .collect()
    }

    #[test]
    fn passwords() {
        let len = u8::try_from("bobhostpässword".len()).unwrap();
        let hidden = hide(&[0, len], "bobhostpässword");
        assert_eq!(reveal(&hidden, "bobhost").unwrap().expose(), "pässword");
        assert!(reveal(&hidden, "anahost").is_none());
        assert!(reveal(&hidden[..hidden.len() - 2], "bobhost").is_none());
        let long = "x".repeat(300);
        let hidden = hide(&[2, 1, 44], &long);
        assert_eq!(reveal(&hidden, "").unwrap().expose(), long);
        assert!(
            reveal(&hide(&[1], "encrypted"), "").is_none(),
            "master password"
        );
        assert!(reveal("zz", "").is_none());
    }

    #[test]
    fn escapes() {
        assert_eq!(unescape("My%20folder"), "My folder");
        assert_eq!(unescape("%EF%BB%BFcaf%C3%A9"), "café");
        assert_eq!(unescape("a%E7%E3o"), "ação");
        assert_eq!(unescape("100%"), "100%");
        assert_eq!(unescape("%zz%4"), "%zz%4");
        assert_eq!(decode(b"\xFF\xFEa\0\xE7\0"), "aç");
    }

    #[test]
    fn sessions() {
        let text = format!(
            "[Configuration\\Security]\nUseMasterPassword=0\n\
             [Sessions\\Default%20Settings]\nPortNumber=22\n\
             [Sessions\\Clients/Shop%20A/web]\nHostName=10.0.0.1\nUserName=bob\nPortNumber=2200\n\
             PublicKeyFile=C:%5Ckeys%5Cbob.ppk\nTunnel=1\nTunnelHostName=gw\nTunnelUserName=ana\n\
             TunnelPassword={}\nProxyMethod=2\nNote=hi\n\
             [Sessions\\site]\nHostName=ftp.example\nUserName=u\nFSProtocol=5\nPortNumber=21\nTunnel=1\nTunnelHostName=gw\n\
             [Sessions\\Tab/0000]\nLink=site\nIsWorkspace=1\n\
             [SshHostKeys]\nssh-ed25519@22:gw=x\n",
            hide(&[0, 7], "anagwpw")
        );
        let items: Vec<_> = sections(&text).iter().filter_map(item).collect();
        assert_eq!(items.len(), 2);
        let web = &items[0];
        assert_eq!(
            (web.name.as_str(), web.folder.join("|")),
            ("web", "Clients|Shop A".into())
        );
        assert_eq!(web.ignored, ["Proxy"]);
        assert_eq!(web.jumps[0].label(), "ana@gw:22");
        assert_eq!(web.jumps[0].password.as_ref().unwrap().expose(), "pw");
        let Draft::Host(h) = &web.draft else {
            unreachable!()
        };
        assert_eq!(h.login.label(), "bob@10.0.0.1:2200");
        assert_eq!(h.login.key_path.as_deref(), Some(r"C:\keys\bob.ppk"));
        assert_eq!(h.notes, "hi");
        let Draft::Host(h) = &items[1].draft else {
            unreachable!()
        };
        assert_eq!(h.protocol, HostProtocol::Ftp);
        assert_eq!(h.login.label(), "u@ftp.example:21");
        assert!(items[1].jumps.is_empty());
        assert_eq!(items[1].ignored, ["Tunnel"]);
        let kind = |values: &str| {
            let text = format!("[Sessions\\x]\nHostName=h\n{values}");
            protocol(&sections(&text)[0])
        };
        assert_eq!(kind(""), Ok(HostProtocol::Ssh));
        assert_eq!(kind("FSProtocol=5\nFtps=1"), Ok(HostProtocol::FtpsImplicit));
        assert_eq!(kind("FSProtocol=5\nFtps=3"), Ok(HostProtocol::Ftps));
        assert_eq!(kind("FSProtocol=7"), Err("S3".into()));
    }
}
