//! Respostas do servidor: listagens (`MLSD` e `LIST`), datas e portas. Nada aqui é confiável.
use crate::endpoint::{Listed, Meta};
use crate::names::{self, Style, is_plain_name};
use hostdeck_core::files::{FileEntry, FileKind};
use std::time::{SystemTime, UNIX_EPOCH};

const MINUTE: i64 = 60;
const DAY: i64 = 86_400;

/// Item com o que só o FTP informa.
#[derive(Debug, Clone)]
pub struct Item {
    pub listed: Listed,
    /// Destino do symlink, como o servidor o escreve.
    pub link: Option<String>,
}

impl Item {
    pub fn meta(&self) -> Meta {
        let e = &self.listed.entry;
        Meta {
            kind: e.kind,
            size: e.size,
            modified: e.modified,
            mode: e.mode,
            owner: None,
        }
    }
}

struct Parts {
    name: String,
    kind: FileKind,
    size: u64,
    /// Segundos desde 1970.
    modified: Option<i64>,
    mode: Option<u32>,
    owner: Option<String>,
    group: Option<String>,
    link: Option<String>,
}

fn item(dir: &str, p: Parts) -> Option<Item> {
    if !is_plain_name(&p.name) {
        if p.name != "." && p.name != ".." {
            tracing::warn!("server sent an invalid file name; ignored");
        }
        return None;
    }
    Some(Item {
        listed: Listed {
            entry: FileEntry {
                path: Style::Posix.join(dir, &p.name),
                hidden: p.name.starts_with('.'),
                name: p.name,
                kind: p.kind,
                target_is_dir: false,
                size: p.size,
                modified: p
                    .modified
                    .and_then(|s| u64::try_from(s).ok()?.checked_mul(1000)),
                mode: p.mode,
                owner: p.owner,
                group: p.group,
            },
            target: None,
        },
        link: p.link,
    })
}

/// Linha de `MLSD` ou `MLST`: `type=file;size=10;modify=20240102030405; nome`.
pub fn mlsx(dir: &str, line: &[u8], name: Option<&str>) -> Option<Item> {
    let line = line.strip_prefix(b" ").unwrap_or(line);
    let cut = line.iter().position(|b| *b == b' ')?;
    let facts = std::str::from_utf8(&line[..cut]).ok()?;
    let mut p = Parts {
        name: name.map_or_else(|| names::decode(&line[cut + 1..]), str::to_owned),
        kind: FileKind::Other,
        size: 0,
        modified: None,
        mode: None,
        owner: None,
        group: None,
        link: None,
    };
    let mut typed = false;
    for (key, value) in facts.split(';').filter_map(|f| f.split_once('=')) {
        let text = || Some(value.to_owned()).filter(|v| !v.is_empty());
        match key.to_ascii_lowercase().as_str() {
            "type" => {
                typed = true;
                let kind = value.to_ascii_lowercase();
                p.kind = match kind.as_str() {
                    "file" => FileKind::File,
                    "dir" => FileKind::Dir,
                    // A própria pasta e a de cima vêm na mesma lista. Em MLST, é o item pedido.
                    "cdir" | "pdir" if name.is_none() => return None,
                    "cdir" | "pdir" => FileKind::Dir,
                    k if k.starts_with("os.unix=slink") || k.starts_with("os.unix=symlink") => {
                        p.link = value.split_once(':').map(|(_, to)| to.to_owned());
                        FileKind::Symlink
                    }
                    _ => FileKind::Other,
                };
            }
            "size" => p.size = value.parse().unwrap_or(0),
            "modify" => p.modified = timestamp(value),
            "unix.mode" => p.mode = u32::from_str_radix(value, 8).ok().map(|m| m & 0o7777),
            "unix.ownername" => p.owner = text(),
            "unix.groupname" => p.group = text(),
            "unix.owner" | "unix.uid" => p.owner = p.owner.take().or_else(text),
            "unix.group" | "unix.gid" => p.group = p.group.take().or_else(text),
            _ => {}
        }
    }
    typed.then(|| item(dir, p)).flatten()
}

/// Linha de `LIST`, no formato do `ls -l` ou do IIS. `None` para o que não é um item.
/// As datas vêm no fuso do servidor; `now` resolve o ano que o `ls` omite.
pub fn list(dir: &str, line: &[u8], now: i64) -> Option<Item> {
    let text = names::decode(line);
    let text = text.trim_end_matches('\r');
    let parts = match text.bytes().next()? {
        b'0'..=b'9' => dos(text),
        _ => unix(text, now),
    }?;
    item(dir, parts)
}

/// Próxima coluna e o que vem depois dela.
fn column(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start_matches(' ');
    let end = s.find(' ').unwrap_or(s.len());
    (end > 0).then(|| s.split_at(end))
}

fn unix(line: &str, now: i64) -> Option<Parts> {
    let (perms, rest) = column(line)?;
    if perms.len() < 10 || !perms.is_ascii() {
        return None;
    }
    let kind = match perms.as_bytes()[0] {
        b'-' => FileKind::File,
        b'd' => FileKind::Dir,
        b'l' => FileKind::Symlink,
        b'b' | b'c' | b'p' | b's' => FileKind::Other,
        _ => return None,
    };
    // As colunas antes da data variam (sem grupo, sem contagem de links): a data é a âncora.
    let mut before = Vec::new();
    let mut at = rest;
    let (modified, name) = loop {
        if let Some(found) = unix_date(at, now) {
            break found;
        }
        let (col, next) = column(at)?;
        before.push(col);
        if before.len() > 6 {
            return None;
        }
        at = next;
    };
    // Exatamente um espaço separa a data do nome, que pode começar com espaço.
    let name = name.strip_prefix(' ')?;
    let size = before.pop().and_then(|s| s.parse().ok()).unwrap_or(0);
    let names_at = usize::from(before.first().is_some_and(|c| c.parse::<u64>().is_ok()));
    let who = |i: usize| before.get(names_at + i).map(|s| (*s).to_owned());
    let (name, link) = match (kind, name.split_once(" -> ")) {
        (FileKind::Symlink, Some((name, to))) => (name, Some(to.to_owned())),
        _ => (name, None),
    };
    Some(Parts {
        name: name.to_owned(),
        kind,
        size,
        modified: Some(modified),
        mode: Some(mode(&perms.as_bytes()[1..10])),
        owner: who(0),
        group: who(1),
        link,
    })
}

fn mode(p: &[u8]) -> u32 {
    let mut out = 0;
    for (i, c) in p.iter().enumerate() {
        let bit = 0o400 >> i;
        let special = 0o4000 >> (i / 3);
        out |= match c {
            b'-' => 0,
            b's' | b't' => bit | special,
            b'S' | b'T' => special,
            _ => bit,
        };
    }
    out
}

/// `Jan  2 03:04`, `Jan  2  2024` ou `2024-01-02 03:04`.
fn unix_date(s: &str, now: i64) -> Option<(i64, &str)> {
    let (first, rest) = column(s)?;
    if let Some((y, m, d)) = dashed(first) {
        let (time, rest) = column(rest)?;
        return Some((date(y, m, d)? + clock(time)?, rest));
    }
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let first = first.to_ascii_lowercase();
    let month = MONTHS.iter().position(|m| *m == first)? as i64 + 1;
    let (day, rest) = column(rest)?;
    let day: i64 = day.parse().ok()?;
    let (last, rest) = column(rest)?;
    let Some(time) = clock(last) else {
        let year: i64 = last.parse().ok().filter(|y| (1970..10_000).contains(y))?;
        return Some((date(year, month, day)?, rest));
    };
    // Sem ano é dos últimos meses. A folga de um dia cobre a diferença de fuso.
    let year = civil(now.div_euclid(DAY)).0;
    let this = date(year, month, day).map(|d| d + time);
    match this.filter(|t| *t <= now + DAY) {
        Some(t) => Some((t, rest)),
        None => Some((date(year - 1, month, day)? + time, rest)),
    }
}

/// IIS: `01-02-24  03:04PM       <DIR>          nome`.
fn dos(line: &str) -> Option<Parts> {
    let (day, rest) = column(line)?;
    let mut parts = day.split('-').map(|p| p.parse::<i64>().ok());
    let (a, b, c) = (parts.next()??, parts.next()??, parts.next()??);
    let (year, month, day) = match (a, c) {
        (1000.., _) => (a, b, c),
        (_, 0..70) => (2000 + c, a, b),
        (_, 70..100) => (1900 + c, a, b),
        _ => (c, a, b),
    };
    let (time, rest) = column(rest)?;
    let upper = time.to_ascii_uppercase();
    let time = match (upper.strip_suffix("AM"), upper.strip_suffix("PM")) {
        (Some(t), _) => clock(t)? % (DAY / 2),
        (_, Some(t)) => clock(t)? % (DAY / 2) + DAY / 2,
        _ => clock(&upper)?,
    };
    let (size, rest) = column(rest)?;
    let is_dir = size.eq_ignore_ascii_case("<DIR>");
    // As colunas do IIS são alinhadas: sobra um espaço após o tamanho e vários após `<DIR>`.
    let name = if is_dir {
        rest.trim_start_matches(' ')
    } else {
        rest.strip_prefix(' ')?
    };
    Some(Parts {
        name: name.to_owned(),
        kind: if is_dir {
            FileKind::Dir
        } else {
            FileKind::File
        },
        size: if is_dir { 0 } else { size.parse().ok()? },
        modified: Some(date(year, month, day)? + time),
        mode: None,
        owner: None,
        group: None,
        link: None,
    })
}

fn dashed(s: &str) -> Option<(i64, i64, i64)> {
    let mut p = s.split('-').map(|p| p.parse::<i64>().ok());
    let out = (p.next()??, p.next()??, p.next()??);
    (p.next().is_none() && out.0 >= 1970).then_some(out)
}

fn clock(s: &str) -> Option<i64> {
    let mut p = s.splitn(3, ':');
    let h: i64 = p.next()?.parse().ok()?;
    let m: i64 = p.next()?.parse().ok()?;
    let sec: i64 = match p.next() {
        Some(s) => s.split('.').next()?.parse().ok()?,
        None => 0,
    };
    let valid = (0..24).contains(&h) && (0..60).contains(&m) && (0..=60).contains(&sec);
    valid.then_some(h * 3600 + m * MINUTE + sec)
}

/// `20240102030405[.123]`, em UTC, de `MDTM` e `MLSD`.
pub fn timestamp(s: &str) -> Option<i64> {
    let s = s.trim().split('.').next()?;
    if s.len() != 14 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = |a: usize, b: usize| s[a..b].parse::<i64>().ok();
    let time = n(8, 10)? * 3600 + n(10, 12)? * MINUTE + n(12, 14)?;
    Some(date(n(0, 4)?, n(4, 6)?, n(6, 8)?)? + time)
}

pub fn format_timestamp(ms: u64) -> String {
    let secs = i64::try_from(ms / 1000).unwrap_or(0);
    let (y, m, d) = civil(secs.div_euclid(DAY));
    let t = secs.rem_euclid(DAY);
    let (h, min, s) = (t / 3600, t / MINUTE % 60, t % 60);
    format!("{y:04}{m:02}{d:02}{h:02}{min:02}{s:02}")
}

pub fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX / 2))
}

/// Segundos de 1970 até a meia-noite do dia (calendário gregoriano, algoritmo de Hinnant).
fn date(y: i64, m: i64, d: i64) -> Option<i64> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || !(0..10_000).contains(&y) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * DAY)
}

fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        yoe + era * 400 + i64::from(m <= 2),
        m,
        doy - (153 * mp + 2) / 5 + 1,
    )
}

/// Porta de `229 ... (|||6446|)`.
pub fn epsv_port(text: &str) -> Option<u16> {
    let inside = text.rsplit_once('(')?.1.split_once(')')?.0;
    let sep = inside.chars().next()?;
    inside.split(sep).nth(3)?.parse().ok().filter(|p| *p != 0)
}

/// Porta de `227 ... (h1,h2,h3,h4,p1,p2)`. O endereço é ignorado: atrás de NAT costuma estar
/// errado, e segui-lo deixaria o servidor apontar a conexão para outra máquina.
pub fn pasv_port(text: &str) -> Option<u16> {
    let numbers: Vec<u8> = text
        .split(|c: char| !c.is_ascii_digit() && c != ',')
        .find(|s| s.matches(',').count() == 5)?
        .split(',')
        .map(|n| n.parse().ok())
        .collect::<Option<_>>()?;
    match numbers[..] {
        [_, _, _, _, a, b] => Some(u16::from_be_bytes([a, b])).filter(|p| *p != 0),
        _ => None,
    }
}

/// Caminho de `257 "/pasta ""x""" ...`, com aspas dobradas.
pub fn quoted(text: &str) -> Option<String> {
    let mut chars = text.split_once('"')?.1.chars().peekable();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c != '"' {
            out.push(c);
        } else if chars.next_if_eq(&'"').is_some() {
            out.push('"');
        } else {
            return Some(out);
        }
    }
    None
}

/// Resolve `.` e `..` sem consultar o servidor.
pub fn normalize(base: &str, path: &str) -> String {
    let full = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("{base}/{path}")
    };
    let mut out: Vec<&str> = Vec::new();
    for part in full.split('/') {
        match part {
            "" | "." => {}
            ".." => drop(out.pop()),
            p => out.push(p),
        }
    }
    format!("/{}", out.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2024-03-01 12:00 UTC
    const NOW: i64 = 1_709_294_400;

    fn unix_item(line: &str) -> Item {
        list("/d", line.as_bytes(), NOW).unwrap()
    }

    #[test]
    fn dates() {
        assert_eq!(timestamp("20240301120000"), Some(NOW));
        assert_eq!(timestamp("20240301120000.25"), Some(NOW));
        assert_eq!(timestamp("19700101000001"), Some(1));
        assert_eq!(timestamp("2024030112"), None);
        for ms in [0, 951_782_399_000, 951_868_800_000, NOW as u64 * 1000] {
            let back = timestamp(&format_timestamp(ms)).unwrap();
            assert_eq!(back as u64 * 1000, ms);
        }
    }

    #[test]
    fn unix_listing() {
        let i = unix_item("-rw-r--r--    1 deck     staff        1234 Feb 29 10:05  com espaço ");
        let e = &i.listed.entry;
        assert_eq!(
            (e.name.as_str(), e.size, e.mode),
            (" com espaço ", 1234, Some(0o644))
        );
        assert_eq!(e.path, "/d/ com espaço ");
        assert_eq!(
            (e.owner.as_deref(), e.group.as_deref()),
            (Some("deck"), Some("staff"))
        );
        assert_eq!(format_timestamp(e.modified.unwrap()), "20240229100500");
        // Mês à frente de hoje, sem ano: é do ano passado.
        let old = unix_item("drwxrwsr-t 2 0 0 4096 Dec 31 23:59 pasta");
        assert_eq!(
            format_timestamp(old.listed.entry.modified.unwrap()),
            "20231231235900"
        );
        assert_eq!(old.listed.entry.mode, Some(0o3775));
        assert_eq!(old.listed.entry.kind, FileKind::Dir);
        let year = unix_item("-rw------- 1 u g 5 Jan  2  2020 a");
        assert_eq!(
            format_timestamp(year.listed.entry.modified.unwrap()),
            "20200102000000"
        );
        let link = unix_item("lrwxrwxrwx 1 u g 5 Jan  2  2020 a -> ../b c");
        assert_eq!(
            (link.listed.entry.name.as_str(), link.link.as_deref()),
            ("a", Some("../b c"))
        );
        // Sem grupo, e usuário com nome de mês.
        let short = unix_item("-rw-r--r-- 1 may 77 Jan 02 2020 x");
        assert_eq!(
            (short.listed.entry.size, short.listed.entry.owner.as_deref()),
            (77, Some("may"))
        );
        let iso = unix_item("-rw-r--r-- 1 u g 7 2020-01-02 03:04 x");
        assert_eq!(
            format_timestamp(iso.listed.entry.modified.unwrap()),
            "20200102030400"
        );
        for bad in [
            "total 12",
            "",
            "drwxr-xr-x 1 u g 5 Jan 2 2020 ..",
            "-rw-r--r-- 1 u g 5 Jan 2 2020 a/b",
        ] {
            assert!(list("/d", bad.as_bytes(), NOW).is_none(), "{bad}");
        }
    }

    #[test]
    fn dos_listing() {
        let i = unix_item("01-02-24  12:04AM       <DIR>          Meus dados");
        assert_eq!(
            (i.listed.entry.name.as_str(), i.listed.entry.kind),
            ("Meus dados", FileKind::Dir)
        );
        assert_eq!(
            format_timestamp(i.listed.entry.modified.unwrap()),
            "20240102000400"
        );
        let f = unix_item("01-02-2024  03:04PM             99 a b.txt");
        assert_eq!(
            (f.listed.entry.name.as_str(), f.listed.entry.size),
            ("a b.txt", 99)
        );
        assert_eq!(
            format_timestamp(f.listed.entry.modified.unwrap()),
            "20240102150400"
        );
    }

    #[test]
    fn mlsd_listing() {
        let line =
            b"modify=20240301120000;size=9;type=file;UNIX.mode=0640;UNIX.ownername=deck; a b";
        let i = mlsx("/d", line, None).unwrap();
        assert_eq!(
            (i.listed.entry.name.as_str(), i.listed.entry.mode),
            ("a b", Some(0o640))
        );
        assert_eq!(i.listed.entry.modified, Some(NOW as u64 * 1000));
        assert!(mlsx("/d", b"type=cdir; /d", None).is_none());
        assert_eq!(
            mlsx("/", b" type=cdir; /d", Some("d")).unwrap().meta().kind,
            FileKind::Dir
        );
        let link = mlsx("/d", b"type=OS.unix=slink:/x; l", None).unwrap();
        assert_eq!(
            (link.meta().kind, link.link.as_deref()),
            (FileKind::Symlink, Some("/x"))
        );
        assert!(mlsx("/d", b"type=file; ../fora", None).is_none());
        assert!(mlsx("/d", b"lixo", None).is_none());
    }

    #[test]
    fn replies() {
        assert_eq!(
            epsv_port("Entering Extended Passive Mode (|||6446|)"),
            Some(6446)
        );
        assert_eq!(epsv_port("nada"), None);
        assert_eq!(
            pasv_port("Entering Passive Mode (10,0,0,1,164,146)."),
            Some(42130)
        );
        assert_eq!(pasv_port("=10,0,0,1,1,2"), Some(258));
        assert_eq!(pasv_port("(10,0,0,1,999,2)"), None);
        assert_eq!(
            quoted("\"/a \"\"b\"\"\" is current").as_deref(),
            Some("/a \"b\"")
        );
        assert_eq!(normalize("/home/u", "../x/./y/"), "/home/x/y");
        assert_eq!(normalize("/home", "/../.."), "/");
    }
}
