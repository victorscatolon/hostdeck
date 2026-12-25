use hostdeck_core::{Error, Result};

/// Quotes an argument for POSIX shells: nothing inside it is interpreted.
pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// Command that opens the user's login shell already in `cwd`. If the folder does not exist, `cd`
/// shows the error and the shell opens in the home folder. The outer `/bin/sh -c` gives the same
/// semantics to fish or csh users.
pub(crate) fn login_shell_in(cwd: &str) -> Result<String> {
    if cwd.contains('\0') {
        return Err(Error::invalid("the directory contains a NUL character"));
    }
    let dir = if cwd == "~" {
        "\"$HOME\"".to_owned()
    } else if let Some(rest) = cwd.strip_prefix("~/") {
        format!("\"$HOME\"/{}", shell_quote(rest))
    } else if cwd.starts_with('/') {
        shell_quote(cwd)
    } else {
        // `./` prevents `-` and CDPATH from changing the meaning of a relative path.
        shell_quote(&format!("./{cwd}"))
    };
    let script = format!("cd {dir}; exec \"${{SHELL:-/bin/sh}}\" -l");
    Ok(format!("exec /bin/sh -c {}", shell_quote(&script)))
}

/// Line that runs `command`, whatever its arguments have.
pub(crate) fn command_line(command: &[String]) -> Result<String> {
    if command.iter().all(String::is_empty) {
        return Err(Error::invalid("there is no command to run"));
    }
    if command.iter().any(|part| part.contains('\0')) {
        return Err(Error::invalid("the command contains a NUL character"));
    }
    let quoted: Vec<_> = command.iter().map(|part| shell_quote(part)).collect();
    Ok(quoted.join(" "))
}

/// Text typed into the newly opened shell to run the startup command.
pub(crate) fn typed_command(command: &str) -> Vec<u8> {
    let mut text = command
        .trim_end_matches(['\r', '\n'])
        .replace("\r\n", "\r")
        .replace('\n', "\r");
    text.push('\r');
    text.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_neutralize_metacharacters() {
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote("$(rm -rf /)`x`\n;&"), "'$(rm -rf /)`x`\n;&'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn relative_and_home_directories() {
        assert!(login_shell_in("-").unwrap().contains("./-"));
        assert!(login_shell_in("~/a b").unwrap().contains("\"$HOME\"/"));
        assert!(login_shell_in("a\0b").is_err());
    }

    #[test]
    fn commands_are_quoted_part_by_part() {
        let line = |parts: &[&str]| {
            let parts: Vec<_> = parts.iter().map(|p| (*p).to_owned()).collect();
            command_line(&parts)
        };
        assert_eq!(
            line(&["docker", "exec", "a;b", "it's $HOME"]).unwrap(),
            r"'docker' 'exec' 'a;b' 'it'\''s $HOME'"
        );
        assert!(line(&[]).is_err());
        assert!(line(&["a", "b\0"]).is_err());
    }

    #[test]
    fn startup_command_uses_carriage_returns() {
        assert_eq!(typed_command("a\nb\r\nc\n"), b"a\rb\rc\r");
    }
}
