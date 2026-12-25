//! Connections saved by the Windows client in `.rdp` files: one `name:type:value` per line.
use hostdeck_core::model::{DesktopProtocol, RemoteDesktop};
use hostdeck_core::{Error, ErrorCode, Result};
use std::io::Read;
use std::path::Path;

const MAX_SIZE: u64 = 1024 * 1024;

/// Reads the connection. The rest of the file is ignored, including a password, which only the
/// account that saved it can decrypt.
pub fn read_rdp_file(path: &Path) -> Result<RemoteDesktop> {
    let io = |e: std::io::Error| Error::new(ErrorCode::Io, format!("could not read the file: {e}"));
    let mut data = Vec::new();
    std::fs::File::open(path)
        .map_err(io)?
        .take(MAX_SIZE + 1)
        .read_to_end(&mut data)
        .map_err(io)?;
    if data.len() as u64 > MAX_SIZE {
        return Err(Error::invalid("the file is too large to be a connection"));
    }
    let mut connection = parse(&text(&data))?;
    connection.name = path
        .file_stem()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    Ok(connection)
}

/// The Windows client writes UTF-16 with a BOM; other programs write UTF-8.
fn text(data: &[u8]) -> String {
    match data.strip_prefix(&[0xFF, 0xFE]) {
        Some(utf16) => {
            let (units, _) = utf16.as_chunks::<2>();
            let units: Vec<u16> = units.iter().map(|b| u16::from_le_bytes(*b)).collect();
            String::from_utf16_lossy(&units)
        }
        None => {
            let utf8 = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
            String::from_utf8_lossy(utf8).into_owned()
        }
    }
}

fn parse(text: &str) -> Result<RemoteDesktop> {
    let mut connection = RemoteDesktop {
        protocol: DesktopProtocol::Rdp,
        ..Default::default()
    };
    let mut port = 0;
    for line in text.lines() {
        let mut parts = line.trim().splitn(3, ':');
        let (Some(name), Some(_), Some(value)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "full address" => (connection.address, connection.port) = address(value),
            "server port" => port = value.parse().unwrap_or(0),
            "username" => connection.username = value.to_owned(),
            "domain" => connection.domain = value.to_owned(),
            // 0 plays here, 1 plays there and 2 does not play.
            "audiomode" => connection.audio = value == "0",
            "redirectclipboard" => connection.clipboard = value != "0",
            _ => {}
        }
    }
    if connection.address.is_empty() {
        return Err(Error::invalid(
            "the file does not have the address of a computer",
        ));
    }
    if connection.port == 0 {
        connection.port = port;
    }
    let (user, domain) = split_account(&connection.username, &connection.domain);
    (connection.username, connection.domain) = (user, domain);
    Ok(connection)
}

/// Separates `host:port`. An IPv6 address only has a port when it comes in brackets.
fn address(value: &str) -> (String, u16) {
    if let Some((host, rest)) = value.strip_prefix('[').and_then(|v| v.split_once(']')) {
        let port = rest.strip_prefix(':').and_then(|p| p.parse().ok());
        return (host.to_owned(), port.unwrap_or(0));
    }
    match value.split_once(':') {
        Some((host, port)) if !port.contains(':') => {
            (host.trim().to_owned(), port.trim().parse().unwrap_or(0))
        }
        _ => (value.to_owned(), 0),
    }
}

/// `DOMAIN\user` is separated, unless there is already a domain; `user@domain` is understood by the
/// servers as it is.
pub(crate) fn split_account(username: &str, domain: &str) -> (String, String) {
    let (username, domain) = (username.trim(), domain.trim());
    match username.split_once('\\') {
        Some((before, user)) if domain.is_empty() => (user.to_owned(), before.to_owned()),
        Some((_, user)) => (user.to_owned(), domain.to_owned()),
        None => (username.to_owned(), domain.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "screen mode id:i:2\r\nfull address:s:servidor.exemplo.com:3390\r\n\
        audiomode:i:0\r\nredirectclipboard:i:0\r\nusername:s:EMPRESA\\joão\r\n\
        password 51:b:01000000D08C9DDF\r\nalternate shell:s:\r\n";

    fn save(name: &str, data: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("hostdeck-rdp-{}", hostdeck_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, data).unwrap();
        path
    }
    fn read(name: &str, data: &[u8]) -> Result<RemoteDesktop> {
        let path = save(name, data);
        let result = read_rdp_file(&path);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        result
    }

    #[test]
    fn reads_the_file_of_the_windows_client() {
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(FILE.encode_utf16().flat_map(u16::to_le_bytes));
        let expected = RemoteDesktop {
            name: "Contabilidade".into(),
            protocol: DesktopProtocol::Rdp,
            address: "servidor.exemplo.com".into(),
            port: 3390,
            username: "joão".into(),
            domain: "EMPRESA".into(),
            clipboard: false,
            audio: true,
            ..Default::default()
        };
        assert_eq!(read("Contabilidade.rdp", &utf16).unwrap(), expected);
        assert_eq!(
            read("Contabilidade.rdp", FILE.as_bytes()).unwrap(),
            expected
        );
        let bom = [&[0xEF, 0xBB, 0xBF], FILE.as_bytes()].concat();
        assert_eq!(read("Contabilidade.rdp", &bom).unwrap(), expected);
    }

    #[test]
    fn reads_every_form_of_address() {
        for (line, host, port) in [
            ("full address:s:10.0.0.5", "10.0.0.5", 0),
            (
                "server port:i:3391\nfull address:s:10.0.0.5",
                "10.0.0.5",
                3391,
            ),
            ("Full Address:s: [::1]:3390 ", "::1", 3390),
            ("full address:s:fe80::1", "fe80::1", 0),
            ("full address:s:pc:abc", "pc", 0),
            ("full address:s:pc:99999", "pc", 0),
        ] {
            let c = parse(line).unwrap();
            assert_eq!((c.address.as_str(), c.port), (host, port), "{line}");
        }
    }

    #[test]
    fn what_is_missing_keeps_the_defaults() {
        let c = parse("full address:s:pc\ndomain:s:CORP\nusername:s:ana@corp.com").unwrap();
        assert!(c.clipboard && !c.audio);
        assert_eq!(
            (c.username.as_str(), c.domain.as_str()),
            ("ana@corp.com", "CORP")
        );
    }

    #[test]
    fn refuses_what_is_not_a_connection() {
        for data in [&b""[..], b"\xFF\xFE\x00", b"\x89PNG\r\n", b"username:s:ana"] {
            assert_eq!(
                read("x.rdp", data).unwrap_err().code,
                ErrorCode::InvalidInput
            );
        }
        let huge = vec![b'a'; MAX_SIZE as usize + 1];
        assert_eq!(
            read("x.rdp", &huge).unwrap_err().code,
            ErrorCode::InvalidInput
        );
        let missing = read_rdp_file(Path::new("does-not-exist.rdp"));
        assert_eq!(missing.unwrap_err().code, ErrorCode::Io);
    }
}
