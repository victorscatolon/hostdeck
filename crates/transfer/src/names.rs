//! Names and paths. The server is not trusted: a name coming from it can never change the
//! destination folder or gain a special meaning on the local system.
use portopus_core::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Style {
    Posix,
    Windows,
}

impl Style {
    pub const LOCAL: Style = if cfg!(windows) {
        Style::Windows
    } else {
        Style::Posix
    };

    fn is_sep(self, c: char) -> bool {
        c == '/' || (self == Style::Windows && c == '\\')
    }

    fn sep(self) -> char {
        match self {
            Style::Posix => '/',
            Style::Windows => '\\',
        }
    }

    pub fn join(self, dir: &str, name: &str) -> String {
        let mut out = String::with_capacity(dir.len() + name.len() + 1);
        out.push_str(dir);
        if !dir.is_empty() && !dir.ends_with(|c| self.is_sep(c)) {
            out.push(self.sep());
        }
        out.push_str(name);
        out
    }

    /// Joins a relative path written with `/`.
    pub fn join_relative(self, dir: &str, relative: &str) -> String {
        relative
            .split('/')
            .filter(|p| !p.is_empty())
            .fold(dir.to_owned(), |acc, part| self.join(&acc, part))
    }

    /// Length of the prefix that has no parent: `/`, `C:\` or `\\server\share`.
    fn root_len(self, path: &str) -> usize {
        let b = path.as_bytes();
        if self == Style::Windows {
            if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
                return if b.len() > 2 && self.is_sep(b[2] as char) {
                    3
                } else {
                    2
                };
            }
            if let Some(rest) = path.strip_prefix("\\\\") {
                let mut seps = rest
                    .char_indices()
                    .filter(|(_, c)| self.is_sep(*c))
                    .map(|(i, _)| i + 2);
                seps.next();
                return seps.next().unwrap_or(path.len());
            }
        }
        usize::from(path.starts_with(|c| self.is_sep(c)))
    }

    fn trimmed(self, path: &str) -> &str {
        let root = self.root_len(path);
        let end = path.trim_end_matches(|c| self.is_sep(c)).len();
        &path[..end.max(root)]
    }

    /// Above the root of a Windows drive is "/", which lists the drives.
    pub fn parent(self, path: &str) -> Option<String> {
        let path = self.trimmed(path);
        let root = self.root_len(path);
        if path.len() <= root {
            return (self == Style::Windows && path != "/").then(|| "/".to_owned());
        }
        let cut = path
            .rfind(|c| self.is_sep(c))
            .map_or(0, |i| if i < root { root } else { i });
        (cut > 0).then(|| path[..cut].to_owned())
    }

    pub fn file_name(self, path: &str) -> &str {
        let path = self.trimmed(path);
        let root = self.root_len(path);
        path[root..]
            .rsplit(|c| self.is_sep(c))
            .next()
            .unwrap_or_default()
    }

    pub fn is_root(self, path: &str) -> bool {
        let path = self.trimmed(path);
        path.is_empty() || path.len() <= self.root_len(path)
    }

    fn parts(self, path: &str) -> impl Iterator<Item = &str> {
        path.split(move |c| self.is_sep(c))
            .filter(|p| !p.is_empty() && *p != ".")
    }

    /// `path` is inside `root` (or is it), without going through "..".
    pub fn contains(self, root: &str, path: &str) -> bool {
        if self.parts(path).any(|p| p == "..") {
            return false;
        }
        let mut path = self.parts(path);
        self.parts(root)
            .all(|r| path.next().is_some_and(|p| self.key(p) == self.key(r)))
    }

    /// Key for comparing names: Windows ignores case.
    pub fn key(self, name: &str) -> String {
        match self {
            Style::Posix => name.to_owned(),
            Style::Windows => name.to_lowercase(),
        }
    }

    /// Refuses destinations the system would interpret differently: "..", NTFS alternate streams
    /// ("a:b"), devices ("NUL") and names Windows silently alters ("a.").
    pub fn check_target(self, path: &str) -> Result<()> {
        let bad = |why: &str| Err(Error::invalid(format!("invalid path ({why}): {path}")));
        if path.is_empty() || path.contains('\0') {
            return bad("empty or with NUL");
        }
        let root = self.root_len(path);
        if root == 0 || (self == Style::Windows && root < 3) {
            return bad("not absolute");
        }
        if self.is_root(path) {
            return bad("root folder");
        }
        for part in path[root..].split(|c| self.is_sep(c)) {
            if part == ".." {
                return bad("contains \"..\"");
            }
            if self == Style::Windows
                && !part.is_empty()
                && part != "."
                && windows_name(part) != part
            {
                return bad("name not allowed on Windows");
            }
        }
        Ok(())
    }
}

/// Partial or backup created by this crate.
pub(crate) fn is_own_temp(name: &str) -> bool {
    // Before the app was renamed, the prefix was another.
    let ours = [".portopus-", ".hostdeck-"]
        .iter()
        .any(|p| name.starts_with(p));
    ours && (name.ends_with(".part") || name.ends_with(".bak"))
}

/// Name that may appear in an honest folder listing.
pub(crate) fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

/// Safe local name for a file from the server. On Windows, whatever is invalid becomes `%XX`.
pub fn local_name(name: &str) -> String {
    match Style::LOCAL {
        Style::Posix => name.replace(['/', '\0'], "_"),
        Style::Windows => windows_name(name),
    }
}

pub(crate) fn windows_name(name: &str) -> String {
    const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    let escape = |c: char| format!("%{:02X}", c as u32);
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c < ' ' || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            out.push_str(&escape(c));
        } else {
            out.push(c);
        }
    }
    if let Some(last @ ('.' | ' ')) = out.chars().last() {
        out.pop();
        out.push_str(&escape(last));
    }
    let stem = out
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_uppercase();
    let numbered = (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.chars().count() == 4
        && stem
            .chars()
            .last()
            .is_some_and(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'));
    if (numbered || DEVICES.contains(&stem.as_str()))
        && let Some(first) = out.chars().next()
    {
        out.replace_range(..first.len_utf8(), &escape(first));
    }
    out
}

/// "résumé.pdf" -> "résumé (2).pdf".
pub(crate) fn numbered(name: &str, n: u32) -> String {
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{} ({n}){}", &name[..dot], &name[dot..]),
        _ => format!("{name} ({n})"),
    }
}

// POSIX names are bytes. Whatever is not UTF-8 becomes one private-use character per byte
// (U+EF80..U+EFFF), reversibly: that way the file can be opened, copied and deleted.
const RAW: u32 = 0xEF00;

fn is_raw(c: char) -> bool {
    (RAW + 0x80..=RAW + 0xFF).contains(&(c as u32))
}

pub(crate) fn decode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    let push_raw = |out: &mut String, bytes: &[u8]| {
        out.extend(
            bytes
                .iter()
                .filter_map(|b| char::from_u32(RAW + u32::from(*b))),
        );
    };
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if is_raw(c) {
                push_raw(&mut out, c.encode_utf8(&mut [0; 4]).as_bytes());
            } else {
                out.push(c);
            }
        }
        push_raw(&mut out, chunk.invalid());
    }
    out
}

pub(crate) fn encode(name: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(name.len());
    for c in name.chars() {
        if is_raw(c) {
            out.push((c as u32 - RAW) as u8);
        } else {
            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_files_include_those_from_before_the_rename() {
        assert!(is_own_temp(".portopus-1.part") && is_own_temp(".hostdeck-1.bak"));
        assert!(!is_own_temp(".other-1.part") && !is_own_temp(".portopus-1.txt"));
    }

    #[test]
    fn raw_bytes_round_trip() {
        for name in [
            &b"abc"[..],
            b"caf\xe9.txt",
            b"\xff\xfe",
            "ação 日本.txt".as_bytes(),
            "\u{efab}x".as_bytes(),
        ] {
            assert_eq!(encode(&decode(name)), name);
        }
        assert_eq!(decode("ação".as_bytes()), "ação");
    }

    #[test]
    fn hostile_names_become_plain_on_windows() {
        for (name, expected) in [
            ("..\\..\\evil.exe", "..%5C..%5Cevil.exe"),
            ("C:\\x", "C%3A%5Cx"),
            ("a:stream", "a%3Astream"),
            ("nul", "%6Eul"),
            ("COM1.txt", "%43OM1.txt"),
            ("con .txt", "%63on .txt"),
            ("end.", "end%2E"),
            ("..", ".%2E"),
            ("end ", "end%20"),
            ("com10", "com10"),
            ("normal ação.txt", "normal ação.txt"),
        ] {
            let safe = windows_name(name);
            assert_eq!(safe, expected);
            assert_eq!(windows_name(&safe), safe);
        }
    }

    #[test]
    fn plain_names() {
        for bad in ["", ".", "..", "../x", "a/b", "/etc", "a\0b"] {
            assert!(!is_plain_name(bad), "{bad:?}");
        }
        assert!(is_plain_name("..."));
        assert!(is_plain_name("a\\b"));
    }

    #[test]
    fn windows_paths() {
        let w = Style::Windows;
        assert_eq!(w.join("C:\\", "a"), "C:\\a");
        assert_eq!(w.join("C:\\a", "b"), "C:\\a\\b");
        assert_eq!(w.parent("C:\\a\\b").as_deref(), Some("C:\\a"));
        assert_eq!(w.parent("C:\\a").as_deref(), Some("C:\\"));
        assert_eq!(w.parent("C:\\").as_deref(), Some("/"));
        assert_eq!(w.parent("/"), None);
        assert_eq!(w.parent("\\\\srv\\pub\\x").as_deref(), Some("\\\\srv\\pub"));
        assert_eq!(w.file_name("C:\\a\\b.txt"), "b.txt");
        assert_eq!(w.file_name("C:/a/"), "a");
        assert!(w.is_root("C:\\") && w.is_root("C:") && w.is_root("/"));
        assert!(w.contains("C:\\Data", "c:\\data\\x"));
        assert!(!w.contains("C:\\data", "C:\\data2"));
        assert!(!w.contains("C:\\data", "C:\\data\\..\\x"));
    }

    #[test]
    fn posix_paths() {
        let p = Style::Posix;
        assert_eq!(p.parent("/a/b/").as_deref(), Some("/a"));
        assert_eq!(p.parent("/a").as_deref(), Some("/"));
        assert_eq!(p.parent("/"), None);
        assert_eq!(p.file_name("/a/b\\c"), "b\\c");
        assert!(p.is_root("/") && p.is_root("") && p.is_root("//"));
        assert_eq!(p.join_relative("/r", "a/b"), "/r/a/b");
        assert!(p.contains("/a", "/a/b") && !p.contains("/a", "/ab") && p.contains("/", "/x"));
    }

    #[test]
    fn target_validation() {
        let w = Style::Windows;
        for bad in [
            "",
            "x",
            "C:x",
            "C:\\",
            "C:\\a\\..\\b",
            "C:\\a\\..\\..\\Windows\\x",
            "C:\\a:b",
            "C:\\nul",
            "C:\\a.",
        ] {
            assert!(w.check_target(bad).is_err(), "{bad}");
        }
        assert!(w.check_target("C:\\a\\b.txt").is_ok());
        assert!(Style::Posix.check_target("/a/../b").is_err());
        assert!(Style::Posix.check_target("/a/b:c").is_ok());
    }

    #[test]
    fn numbering() {
        assert_eq!(numbered("a.tar.gz", 2), "a.tar (2).gz");
        assert_eq!(numbered(".bashrc", 3), ".bashrc (3)");
        assert_eq!(numbered("name", 2), "name (2)");
    }
}
