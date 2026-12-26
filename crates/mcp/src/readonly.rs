//! Commands an agent may run on a host it can only read. It is a short list on purpose: whatever is
//! not known to only read is refused, and the user can give access to run anything.
use hostdeck_core::{Error, ErrorCode, Result};

/// Options and first arguments accepted by a program that could also change something. Long options
/// have to be written in full: `getopt` accepts abbreviations, which would get past a list of
/// forbidden ones.
struct Rules {
    /// First argument, when the program has subcommands.
    verbs: &'static [&'static str],
    /// Prefix `-` and letters that may be together, such as `-xe`.
    letters: &'static str,
    /// Long options, without the value.
    long: &'static [&'static str],
    /// Arguments that are not options.
    words: bool,
}

/// Programs that only read, whatever the options.
const FREE: [&str; 28] = [
    "cat",
    "ls",
    "head",
    "tail",
    "grep",
    "egrep",
    "fgrep",
    "zgrep",
    "zcat",
    "wc",
    "df",
    "du",
    "free",
    "uptime",
    "ps",
    "pgrep",
    "stat",
    "uname",
    "whoami",
    "id",
    "nproc",
    "cut",
    "tr",
    "realpath",
    "basename",
    "dirname",
    "sha256sum",
    "md5sum",
];

fn rules(program: &str) -> Option<Rules> {
    let plain = |letters, long, words| Rules {
        verbs: &[],
        letters,
        long,
        words,
    };
    Some(match program {
        "sort" => plain(
            "nrhkut",
            &["numeric-sort", "reverse", "unique", "key"],
            true,
        ),
        // Its second argument is a file to write.
        "uniq" => plain("cdui", &["count", "repeated", "unique"], false),
        "date" => plain("uR", &["utc", "iso-8601"], false),
        "hostname" => plain("fIis", &["fqdn"], false),
        "ss" => plain(
            "tulnpaesmi46x",
            &[
                "tcp",
                "udp",
                "listening",
                "numeric",
                "processes",
                "all",
                "summary",
            ],
            false,
        ),
        "journalctl" => plain(
            "unpokbrxeagS",
            &[
                "unit",
                "lines",
                "since",
                "until",
                "priority",
                "output",
                "no-pager",
                "boot",
                "dmesg",
                "reverse",
                "grep",
                "all",
                "utc",
                "identifier",
            ],
            true,
        ),
        "systemctl" => Rules {
            verbs: &[
                "status",
                "is-active",
                "is-enabled",
                "is-failed",
                "list-units",
                "list-timers",
                "list-unit-files",
                "show",
                "cat",
            ],
            letters: "alnpt",
            long: &[
                "all", "failed", "no-pager", "full", "lines", "property", "type", "state", "plain",
            ],
            words: true,
        },
        "docker" | "podman" => Rules {
            verbs: &["ps", "logs", "images", "stats", "top", "port", "version"],
            letters: "anqst",
            long: &[
                "all",
                "tail",
                "since",
                "until",
                "timestamps",
                "no-stream",
                "no-trunc",
                "format",
                "filter",
                "size",
            ],
            words: true,
        },
        _ => return None,
    })
}

fn refused(why: impl std::fmt::Display) -> Error {
    Error::new(
        ErrorCode::ReadOnly,
        format!(
            "this host is read-only for agents: {why}. Allowed are plain read commands ({}, sort, uniq, date, hostname, ss, journalctl, systemctl status, docker ps/logs), joined with | if needed. The user can allow any command in Hostdeck, on the AI agents page",
            FREE.join(", ")
        ),
    )
}

/// `Ok` when every program of the pipeline is known to only read.
pub fn check(command: &str) -> Result<()> {
    let command = command.trim();
    if command.is_empty() {
        return Err(Error::invalid("the command is empty"));
    }
    for part in split(command)? {
        check_program(&part)?;
    }
    Ok(())
}

struct Word {
    text: String,
    quoted: bool,
}

/// Words of each program of a pipeline. Anything the shell could interpret is refused, so what is
/// read here is what runs.
fn split(command: &str) -> Result<Vec<Vec<Word>>> {
    let mut parts = vec![Vec::new()];
    let mut word: Option<Word> = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        let finish = |word: &mut Option<Word>, parts: &mut Vec<Vec<Word>>| {
            if let (Some(done), Some(last)) = (word.take(), parts.last_mut()) {
                last.push(done);
            }
        };
        match c {
            ' ' | '\t' => finish(&mut word, &mut parts),
            '|' => {
                if matches!(chars.peek(), Some('|' | '&')) {
                    return Err(refused("|| and |& are not accepted"));
                }
                finish(&mut word, &mut parts);
                parts.push(Vec::new());
            }
            '\'' | '"' => {
                let w = word.get_or_insert(Word {
                    text: String::new(),
                    quoted: true,
                });
                w.quoted = true;
                loop {
                    match chars.next() {
                        Some(q) if q == c => break,
                        Some('\n' | '\r' | '\0') | None => {
                            return Err(refused("a quote is not closed"));
                        }
                        // Between double quotes these still mean something.
                        Some(x @ ('$' | '`' | '\\' | '!')) if c == '"' => {
                            return Err(refused(format_args!(
                                "{x} is not accepted between double quotes"
                            )));
                        }
                        Some(x) => w.text.push(x),
                    }
                }
            }
            c if c.is_alphanumeric() || "-_./:,=+@%*?[]~^".contains(c) => {
                let start = word.is_none();
                // It could become the name of a file that looks like an option.
                if start && "*?[".contains(c) {
                    return Err(refused("start the pattern with ./ or with a folder"));
                }
                word.get_or_insert(Word {
                    text: String::new(),
                    quoted: false,
                })
                .text
                .push(c);
            }
            c => return Err(refused(format_args!("{c:?} is not accepted"))),
        }
    }
    if let (Some(done), Some(last)) = (word.take(), parts.last_mut()) {
        last.push(done);
    }
    Ok(parts)
}

fn check_program(words: &[Word]) -> Result<()> {
    let Some((program, args)) = words.split_first() else {
        return Err(refused("a command is missing next to |"));
    };
    let name = program.text.as_str();
    if program.quoted {
        return Err(refused("write the name of the program without quotes"));
    }
    if FREE.contains(&name) {
        return Ok(());
    }
    let Some(rules) = rules(name) else {
        return Err(refused(format_args!("{name} is not in the list")));
    };
    let mut args = args.iter();
    if !rules.verbs.is_empty() {
        let verb = args.next().map_or("", |w| w.text.as_str());
        if !rules.verbs.contains(&verb) {
            return Err(refused(format_args!("{name} {verb} is not in the list")));
        }
    }
    for arg in args {
        let text = arg.text.as_str();
        let accepted = if let Some(long) = text.strip_prefix("--") {
            rules.long.contains(&long.split('=').next().unwrap_or(long))
        } else if let Some(short) = text.strip_prefix('-') {
            let mut letters = short.chars();
            // After the first letter there may be its value: `-n100`, `-k2`.
            !short.is_empty()
                && letters
                    .next()
                    .is_some_and(|c| rules.letters.contains(c) || c.is_ascii_digit())
                && letters.all(|c| rules.letters.contains(c) || c.is_ascii_digit() || c == ',')
        } else {
            rules.words || (name == "date" && text.starts_with('+'))
        };
        if !accepted {
            return Err(refused(format_args!("{name} does not accept {text} here")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_reads_pass() {
        for command in [
            "ls -la /var/log",
            "tail -n 200 /var/log/nginx/error.log",
            "grep -rn 'POST /login' /var/log/nginx | tail -n 50",
            "grep \"a;b > c\" /tmp/x",
            "cat /etc/os-release",
            "ls /var/log/*.log",
            "journalctl -u nginx --since '1 hour ago' --no-pager -n100",
            "systemctl status nginx --no-pager",
            "docker logs --tail 100 shop-api-1",
            "docker ps -a",
            "ps aux | sort -rnk3 | head -5",
            "date +%Y-%m-%d",
            "cat x | uniq -c",
        ] {
            assert!(check(command).is_ok(), "{command}: {:?}", check(command));
        }
    }

    #[test]
    fn everything_else_is_refused() {
        for command in [
            "",
            "rm -rf /",
            "sudo cat /etc/shadow",
            "cat a; rm b",
            "cat a && rm b",
            "cat a || rm b",
            "cat a & rm b",
            "cat a |& sh",
            "cat a > b",
            "cat < a",
            "cat $(rm b)",
            "cat `rm b`",
            "cat \"$(rm b)\"",
            "cat \"`rm b`\"",
            "cat ${IFS}",
            "cat a\nrm b",
            "cat 'a\nrm b'",
            "cat 'a",
            "cat a\\;b",
            "cat a | sh",
            "cat a |",
            "'rm' a",
            "/bin/rm a",
            "X=1 rm a",
            "sort -o /etc/passwd x",
            "sort --output=/etc/passwd x",
            "sort --outp=/etc/passwd x",
            "sort -no /etc/passwd x",
            "sort --compress-program=sh x",
            "sort *",
            "uniq a b",
            "date -s 2020-01-01",
            "date --set=2020-01-01",
            "date 010100002020",
            "hostname evil",
            "hostname -F x",
            "ss -K dst 1.1.1.1",
            "ss --kill",
            "journalctl --vacuum-time=1s",
            "journalctl --vacuum-t=1s",
            "journalctl --rotate",
            "systemctl stop nginx",
            "systemctl --force status x",
            "systemctl",
            "docker rm -f x",
            "docker -H tcp://x ps",
            "docker exec x sh",
            "docker inspect x",
            "find / -delete",
            "awk 'BEGIN{system(\"rm x\")}'",
            "sed -i s/a/b/ x",
            "cat a # b",
            "cat {a,b}",
            "(cat a)",
            "cat a\u{0}b",
        ] {
            assert!(check(command).is_err(), "{command}");
        }
    }
}
