use hostdeck_core::{Error, Result};

/// Cita um argumento para shells POSIX: nada dentro dele é interpretado.
pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// Comando que abre o shell de login do usuário já em `cwd`. Se a pasta não existir, o `cd` mostra o
/// erro e o shell abre na pasta inicial. O `/bin/sh -c` externo dá a mesma semântica a quem usa fish ou csh.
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
        // `./` impede que `-` e CDPATH mudem o significado de um caminho relativo.
        shell_quote(&format!("./{cwd}"))
    };
    let script = format!("cd {dir}; exec \"${{SHELL:-/bin/sh}}\" -l");
    Ok(format!("exec /bin/sh -c {}", shell_quote(&script)))
}

/// Texto digitado no shell recém-aberto para rodar o comando de inicialização.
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
    fn startup_command_uses_carriage_returns() {
        assert_eq!(typed_command("a\nb\r\nc\n"), b"a\rb\rc\r");
    }
}
