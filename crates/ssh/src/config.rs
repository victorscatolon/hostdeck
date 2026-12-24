//! Reading `~/.ssh/config` with OpenSSH semantics (`ssh_config(5)`).
use hostdeck_core::ssh::SshConfigEntry;
use hostdeck_core::{Error, ErrorCode, Result};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_INCLUDE_DEPTH: usize = 16;

/// `None` reads the user's `~/.ssh/config`. Without a file, returns `NotFound`.
pub async fn read_ssh_config(path: Option<PathBuf>) -> Result<Vec<SshConfigEntry>> {
    let home = std::env::home_dir()
        .ok_or_else(|| Error::new(ErrorCode::NotFound, "home directory not found"))?;
    let path = path.unwrap_or_else(|| home.join(".ssh").join("config"));
    tokio::task::spawn_blocking(move || parse_ssh_config(&path, &home))
        .await
        .map_err(|_| Error::internal("reading the SSH config was interrupted"))?
}

/// One entry per concrete alias (no wildcards), with the options of every block that matches it.
pub fn parse_ssh_config(path: &Path, home: &Path) -> Result<Vec<SshConfigEntry>> {
    let mut parser = Parser {
        home,
        aliases: Vec::new(),
        lines: Vec::new(),
    };
    let text =
        std::fs::read(path).map_err(|e| Error::from(e).with_detail(path.display().to_string()))?;
    parser.file(&String::from_utf8_lossy(&text), &[], 0);
    Ok(parser.aliases.iter().map(|a| parser.resolve(a)).collect())
}

enum Condition {
    Host(Vec<String>),
    /// `Match` with criteria that depend on the connection: not evaluated, so it never matches.
    Never,
}

impl Condition {
    fn matches(&self, alias: &str) -> bool {
        let Self::Host(patterns) = self else {
            return false;
        };
        let mut matched = false;
        for p in patterns {
            match p.strip_prefix('!') {
                // A matching negation beats any positive pattern on the line.
                Some(p) if glob(p, alias) => return false,
                Some(_) => {}
                None => matched |= glob(p, alias),
            }
        }
        matched
    }
}

struct Line {
    /// All must match: an `Include` inside a block inherits its condition.
    conditions: Vec<Arc<Condition>>,
    keyword: String,
    args: Vec<String>,
}

struct Parser<'a> {
    home: &'a Path,
    aliases: Vec<String>,
    lines: Vec<Line>,
}

impl Parser<'_> {
    fn file(&mut self, text: &str, outer: &[Arc<Condition>], depth: usize) {
        let mut conditions = outer.to_vec();
        for line in text.trim_start_matches('\u{feff}').lines() {
            let Some((keyword, args)) = tokenize(line) else {
                continue;
            };
            let block = match keyword.to_ascii_lowercase().as_str() {
                "host" => {
                    for alias in &args {
                        if !alias.contains(['*', '?', '!']) && !self.aliases.contains(alias) {
                            self.aliases.push(alias.clone());
                        }
                    }
                    Some(Condition::Host(args))
                }
                "match" => {
                    let all = matches!(args.as_slice(), [a] if a.eq_ignore_ascii_case("all"));
                    // Kept with the outer conditions so that it appears among the ignored ones.
                    if !all {
                        self.push(outer, "Match", Vec::new());
                    }
                    Some(if all {
                        Condition::Host(vec!["*".into()])
                    } else {
                        Condition::Never
                    })
                }
                "include" => {
                    for pattern in &args {
                        self.include(pattern, &conditions, depth);
                    }
                    None
                }
                _ => {
                    self.push(&conditions, &keyword, args);
                    None
                }
            };
            if let Some(block) = block {
                conditions = outer.to_vec();
                conditions.push(Arc::new(block));
            }
        }
    }

    fn push(&mut self, conditions: &[Arc<Condition>], keyword: &str, args: Vec<String>) {
        self.lines.push(Line {
            conditions: conditions.to_vec(),
            keyword: keyword.to_owned(),
            args,
        });
    }

    fn include(&mut self, pattern: &str, conditions: &[Arc<Condition>], depth: usize) {
        let path = expand_tilde(pattern, self.home);
        let path = if path.is_absolute() {
            path
        } else {
            self.home.join(".ssh").join(path)
        };
        if depth >= MAX_INCLUDE_DEPTH {
            self.push(conditions, "Include", Vec::new());
            return;
        }
        // As in OpenSSH, a pattern without files is not an error.
        for file in expand_paths(&path) {
            match std::fs::read(&file) {
                Ok(text) => self.file(&String::from_utf8_lossy(&text), conditions, depth + 1),
                Err(_) => self.push(conditions, "Include", Vec::new()),
            }
        }
    }

    fn resolve(&self, alias: &str) -> SshConfigEntry {
        let mut host_name: Option<&str> = None;
        let mut port: Option<u16> = None;
        let mut user: Option<&str> = None;
        let mut identity: Option<&str> = None;
        let mut jump: Option<String> = None;
        let mut ignored: Vec<String> = Vec::new();
        for line in &self.lines {
            if !line.conditions.iter().all(|c| c.matches(alias)) {
                continue;
            }
            let value = line.args.first().map(String::as_str);
            // The first value wins; repetitions are normal and do not count as ignored.
            let used = match (line.keyword.to_ascii_lowercase().as_str(), value) {
                ("hostname", Some(v)) => {
                    host_name.get_or_insert(v);
                    true
                }
                ("user", Some(v)) => {
                    user.get_or_insert(v);
                    true
                }
                ("port", Some(v)) => match v.parse() {
                    Ok(v) if v != 0 => {
                        port.get_or_insert(v);
                        true
                    }
                    _ => false,
                },
                // OpenSSH accumulates keys; our record holds one, so the others are reported.
                ("identityfile", Some(v)) => identity.get_or_insert(v) == &v,
                // Accepts spaces in the list, which the argument splitter has already broken up.
                ("proxyjump", Some(_)) => {
                    jump.get_or_insert_with(|| line.args.concat());
                    true
                }
                _ => false,
            };
            if !used
                && !ignored
                    .iter()
                    .any(|i| i.eq_ignore_ascii_case(&line.keyword))
            {
                ignored.push(line.keyword.clone());
            }
        }
        let host_name = expand_tokens(host_name.unwrap_or(alias), &[('h', alias)]);
        let port = port.unwrap_or(22);
        let port_text = port.to_string();
        let home = self.home.to_string_lossy();
        let mut tokens = vec![
            ('h', host_name.as_str()),
            ('n', alias),
            ('p', port_text.as_str()),
            ('d', home.as_ref()),
        ];
        if let Some(user) = user {
            tokens.push(('r', user));
        }
        let identity_file = identity
            .filter(|v| !v.eq_ignore_ascii_case("none"))
            .map(|v| expand_tokens(&expand_tilde(v, self.home).to_string_lossy(), &tokens));
        let proxy_jump = jump
            .filter(|v| !v.eq_ignore_ascii_case("none"))
            .map(|v| {
                v.split(',')
                    .filter(|j| !j.is_empty())
                    .map(|j| expand_tokens(j.strip_prefix("ssh://").unwrap_or(j), &tokens))
                    .collect()
            })
            .unwrap_or_default();
        SshConfigEntry {
            alias: alias.to_owned(),
            port,
            user: user.map(str::to_owned),
            identity_file,
            proxy_jump,
            ignored,
            host_name,
        }
    }
}

/// `Word value`, `Word=value`, quotes and comments, including at the end of the line.
fn tokenize(line: &str) -> Option<(String, Vec<String>)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let end = line
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(line.len());
    let (keyword, rest) = line.split_at(end);
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest);
    let mut args = Vec::new();
    let mut chars = rest.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        match chars.peek() {
            None | Some('#') => break,
            Some(_) => {}
        }
        let mut arg = String::new();
        let mut quote = None;
        while let Some(c) = chars.next_if(|c| quote.is_some() || !c.is_whitespace()) {
            match (c, quote) {
                (c, Some(q)) if c == q => quote = None,
                ('"' | '\'', None) => quote = Some(c),
                // Only quotes and backslash are escaped: Windows paths keep their backslashes.
                ('\\', _) => match chars.next_if(|n| matches!(n, '"' | '\'' | '\\')) {
                    Some(next) => arg.push(next),
                    None => arg.push('\\'),
                },
                (c, _) => arg.push(c),
            }
        }
        args.push(arg);
    }
    Some((keyword.to_owned(), args))
}

fn expand_tilde(path: &str, home: &Path) -> PathBuf {
    match path.strip_prefix('~') {
        Some("") => home.to_owned(),
        Some(rest) if rest.starts_with(['/', '\\']) => home.join(&rest[1..]),
        _ => path.into(),
    }
}

/// Unknown tokens stay as they are.
fn expand_tokens(value: &str, tokens: &[(char, &str)]) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('%') => out.push('%'),
            Some(t) => match tokens.iter().find(|(k, _)| *k == t) {
                Some((_, v)) => out.push_str(v),
                None => out.extend(['%', t]),
            },
            None => out.push('%'),
        }
    }
    out
}

/// Matches `*` and `?`, in linear time by backtracking to the last `*`.
fn glob(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while let Some(&c) = t.get(j) {
        match p.get(i) {
            Some('*') => {
                star = Some((i, j));
                i += 1;
            }
            Some(&x) if x == '?' || x == c => {
                i += 1;
                j += 1;
            }
            _ => match star {
                Some((si, sj)) => {
                    star = Some((si, sj + 1));
                    i = si + 1;
                    j = sj + 1;
                }
                None => return false,
            },
        }
    }
    p.iter().skip(i).all(|c| *c == '*')
}

/// Expands wildcards in any component of the path, in alphabetical order.
fn expand_paths(path: &Path) -> Vec<PathBuf> {
    let mut found = vec![PathBuf::new()];
    for part in path.components() {
        let text = part.as_os_str().to_string_lossy();
        if !text.contains(['*', '?']) || matches!(part, std::path::Component::Prefix(_)) {
            for f in &mut found {
                f.push(part);
            }
            continue;
        }
        let mut next = Vec::new();
        for dir in &found {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                // As in the shell, a wildcard does not reach hidden files.
                if glob(&text, &name) && (!name.starts_with('.') || text.starts_with('.')) {
                    next.push(entry.path());
                }
            }
        }
        next.sort();
        found = next;
    }
    found.retain(|f| f.is_file());
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(files: &[(&str, &str)]) -> (tempfile::TempDir, Vec<SshConfigEntry>) {
        let home = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = home.path().join(".ssh").join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let entries = parse_ssh_config(&home.path().join(".ssh/config"), home.path()).unwrap();
        (home, entries)
    }

    fn find<'a>(entries: &'a [SshConfigEntry], alias: &str) -> &'a SshConfigEntry {
        entries.iter().find(|e| e.alias == alias).unwrap()
    }

    #[test]
    fn first_value_wins_across_blocks() {
        let (home, e) = parse(&[(
            "config",
            "User global\r\nHost web\n  HostName %h.example.com\n  User late\n  Port=2222\n\
             Host *\n  Port 9\n  IdentityFile ~/.ssh/id_%r # comment\n",
        )]);
        let web = find(&e, "web");
        assert_eq!(web.host_name, "web.example.com");
        assert_eq!(web.user.as_deref(), Some("global"));
        assert_eq!(web.port, 2222);
        assert_eq!(
            Path::new(web.identity_file.as_deref().unwrap()),
            home.path().join(".ssh/id_global")
        );
        assert_eq!(e.len(), 1, "wildcards do not become hosts");
        assert!(web.ignored.is_empty());
    }

    #[test]
    fn negation_and_wildcards() {
        let (_h, e) = parse(&[(
            "config",
            "Host *.prod !db.prod\n User app\nHost a.prod db.prod x1\nHost x?\n User short\n",
        )]);
        assert_eq!(find(&e, "a.prod").user.as_deref(), Some("app"));
        assert_eq!(find(&e, "db.prod").user, None);
        assert_eq!(find(&e, "x1").user.as_deref(), Some("short"));
    }

    #[test]
    fn include_is_relative_sorted_and_scoped() {
        let (_h, e) = parse(&[
            (
                "config",
                "Include conf.d/*.conf\nHost alpha\n Include only-alpha\nHost alpha beta\n User fallback\n",
            ),
            ("conf.d/20.conf", "Host inc\n Port 20\n"),
            ("conf.d/10.conf", "Host inc\n Port 10\n"),
            ("only-alpha", "User special\n"),
        ]);
        assert_eq!(find(&e, "inc").port, 10);
        assert_eq!(find(&e, "alpha").user.as_deref(), Some("special"));
        assert_eq!(find(&e, "beta").user.as_deref(), Some("fallback"));
    }

    #[test]
    fn recursive_include_ends() {
        let (_h, e) = parse(&[("config", "Include config\nHost a\n Port 1\n")]);
        assert_eq!(find(&e, "a").port, 1);
        assert_eq!(find(&e, "a").ignored, ["Include"]);
    }

    #[test]
    fn jumps_and_ignored_directives() {
        let (_h, e) = parse(&[(
            "config",
            "Host a\n ProxyJump u@j1:2200, j2\n ForwardAgent yes\n forwardagent no\n Port abc\n \
             SetEnv TOKEN=secret\nHost b\n ProxyJump none\nHost *\n ProxyJump other\n\
             Match user root\n User never\nMatch all\n User everyone\n",
        )]);
        let a = find(&e, "a");
        assert_eq!(a.proxy_jump, ["u@j1:2200", "j2"]);
        assert_eq!(a.ignored, ["ForwardAgent", "Port", "SetEnv", "Match"]);
        assert_eq!(a.user.as_deref(), Some("everyone"));
        assert!(find(&e, "b").proxy_jump.is_empty());
    }

    #[test]
    fn quoting_and_windows_paths() {
        assert_eq!(
            tokenize(r#"IdentityFile "C:\Users\a b\key" # x"#)
                .unwrap()
                .1,
            [r"C:\Users\a b\key"]
        );
        assert_eq!(tokenize("Host = a  b").unwrap().1, ["a", "b"]);
        assert!(tokenize("  # nothing").is_none());
    }

    #[test]
    fn glob_edge_cases() {
        assert!(glob("*", ""));
        assert!(glob("a*b*c", "aXbbYc"));
        assert!(!glob("a*b", "abX"));
        assert!(!glob("?", ""));
    }

    #[test]
    fn missing_file() {
        let e = parse_ssh_config(Path::new("no/such"), Path::new(".")).unwrap_err();
        assert_eq!(e.code, ErrorCode::NotFound);
    }
}
