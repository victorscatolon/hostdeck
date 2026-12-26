//! Turns the output of a job into plain text, and a diff into the patches of its files.
use std::collections::HashMap;

/// Enough to find a failure without weighing on the interface.
const MAX_LOG: usize = 1024 * 1024;

/// The end of the log, without terminal colours nor what a carriage return overwrote, and whether the
/// beginning was left out.
pub fn job_log(raw: &str) -> (String, bool) {
    let mut start = raw.len().saturating_sub(MAX_LOG);
    let truncated = start > 0;
    if truncated {
        // From the next whole line.
        while !raw.is_char_boundary(start) {
            start += 1;
        }
        start += raw[start..].find('\n').map_or(0, |at| at + 1);
    }
    let mut out = String::with_capacity(raw.len() - start);
    for line in raw[start..].split_inclusive('\n') {
        let (content, end) = match line.strip_suffix('\n') {
            Some(content) => (content.trim_end_matches('\r'), "\n"),
            None => (line, ""),
        };
        let clean = without_escapes(content);
        let shown = clean.rsplit('\r').find(|part| !part.is_empty());
        let shown = shown.unwrap_or_default();
        // GitLab marks the sections it can fold with lines of their own.
        if shown.starts_with("section_start:") || shown.starts_with("section_end:") {
            continue;
        }
        out.push_str(shown);
        out.push_str(end);
    }
    (out, truncated)
}

fn without_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            if c == '\t' || c == '\r' || !c.is_control() {
                out.push(c);
            }
            continue;
        }
        match chars.next() {
            Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
            // Title or link: ends with BEL or ESC \.
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' {
                        chars.next_if_eq(&'\\');
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Lines added and removed in a patch without the names of the files.
pub fn changed_lines(patch: &str) -> (u32, u32) {
    patch.lines().fold((0, 0), |(added, removed), line| {
        (
            added + u32::from(line.starts_with('+')),
            removed + u32::from(line.starts_with('-')),
        )
    })
}

/// A file of a diff.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Changed {
    /// `None` in what is not text, or only changed its name or permissions.
    pub patch: Option<String>,
    /// When it was renamed.
    pub old_path: Option<String>,
}

/// The files of `git diff`, by the name after the change, or the one it had when it was removed. Left
/// out: what has neither text nor another name.
pub fn split_diff(diff: &str) -> HashMap<String, Changed> {
    let mut out = HashMap::new();
    // Inside a patch every line starts with a space, a sign or a backslash.
    for part in diff.split("\ndiff --git ") {
        let start = part.find("\n@@ ").map(|at| at + 1);
        let head = part.get(..start.unwrap_or(part.len())).unwrap_or(part);
        let named = |mark: &str| {
            head.lines()
                .find_map(|l| l.strip_prefix(mark))
                .map(|name| unquote(name.trim_end_matches(['\t', '\r'])))
        };
        let own = |mark: &str, side: &str| {
            named(mark).and_then(|name| name.strip_prefix(side).map(ToOwned::to_owned))
        };
        let name = own("+++ ", "b/")
            .or_else(|| own("--- ", "a/"))
            .or_else(|| named("rename to "));
        if let Some(name) = name {
            let patch = start.and_then(|at| part.get(at..));
            let changed = Changed {
                patch: patch.map(|p| p.trim_end_matches('\n').to_owned()),
                old_path: named("rename from "),
            };
            out.insert(name, changed);
        }
    }
    out
}

/// Git puts between quotes, with the bytes in octal, a name that is not plain ASCII.
fn unquote(name: &str) -> String {
    let Some(inside) = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')) else {
        return name.to_owned();
    };
    let mut out = Vec::with_capacity(inside.len());
    let mut bytes = inside.bytes().peekable();
    while let Some(b) = bytes.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        match bytes.next() {
            Some(first @ b'0'..=b'7') => {
                let mut value = u32::from(first - b'0');
                for _ in 0..2 {
                    if let Some(digit) = bytes.next_if(|d| (b'0'..=b'7').contains(d)) {
                        value = value * 8 + u32::from(digit - b'0');
                    }
                }
                out.push(value.to_le_bytes()[0]);
            }
            Some(b'n') => out.push(b'\n'),
            Some(b't') => out.push(b'\t'),
            Some(b'r') => out.push(b'\r'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diff_is_split_by_file() {
        let diff = concat!(
            "diff --git a/a.txt b/a.txt\nindex 1..2 100644\n--- a/a.txt\n+++ b/a.txt\n",
            "@@ -1,2 +1,2 @@\n-diff --git a/x b/x\n+one\n two\n@@ -9 +9 @@\n-x\n+y\n",
            "diff --git a/gone file b/gone file\ndeleted file mode 100644\n--- a/gone file\t\n+++ /dev/null\n",
            "@@ -1 +0,0 @@\n-bye\n\\ No newline at end of file\n",
            "diff --git \"a/a\\303\\247\\\"o.md\" \"b/a\\303\\247\\\"o.md\"\nnew file mode 100644\n--- /dev/null\n",
            "+++ \"b/a\\303\\247\\\"o.md\"\n@@ -0,0 +1 @@\n+x\n",
            "diff --git a/old b/new\nsimilarity index 100%\nrename from old\nrename to new\n",
            "diff --git a/logo.png b/logo.png\nBinary files a/logo.png and b/logo.png differ\n",
        );
        let found = split_diff(diff);
        assert_eq!(
            found["a.txt"].patch.as_deref(),
            Some("@@ -1,2 +1,2 @@\n-diff --git a/x b/x\n+one\n two\n@@ -9 +9 @@\n-x\n+y")
        );
        assert!(
            found["gone file"]
                .patch
                .as_deref()
                .unwrap()
                .starts_with("@@ -1 +0,0 @@\n-bye")
        );
        assert_eq!(
            found["aç\"o.md"].patch.as_deref(),
            Some("@@ -0,0 +1 @@\n+x")
        );
        let renamed = Changed {
            patch: None,
            old_path: Some("old".into()),
        };
        assert_eq!(found["new"], renamed);
        assert!(!found.contains_key("logo.png"));
    }

    #[test]
    fn colours_sections_and_progress_are_removed() {
        let raw = "section_start:1700000000:build\r\u{1b}[0K\u{1b}[36;1mBuilding\u{1b}[0;m\r\n\
                   section_end:1700000001:build\r\u{1b}[0K\n10%\r50%\r100%\n\u{1b}[31mfailed\u{1b}[0m";
        assert_eq!(job_log(raw), ("Building\n100%\nfailed".to_owned(), false));
    }

    #[test]
    fn links_lose_only_the_address() {
        let raw = "\u{1b}]8;;https://example.com\u{7}report\u{1b}]8;;\u{1b}\\ ready";
        assert_eq!(job_log(raw).0, "report ready");
    }

    #[test]
    fn a_long_log_keeps_whole_lines_of_the_end() {
        let raw = "ação número um\n".repeat(120_000);
        let (text, truncated) = job_log(&raw);
        assert!(truncated && text.len() <= MAX_LOG);
        assert!(text.lines().all(|l| l == "ação número um"));
    }

    #[test]
    fn broken_escapes_do_not_panic() {
        for raw in ["\u{1b}", "\u{1b}[", "\u{1b}]8;;x", "\r", "\r\n", ""] {
            job_log(raw);
        }
    }
}
