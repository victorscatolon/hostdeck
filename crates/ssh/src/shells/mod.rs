//! Shells installed on this computer, and how to open them so that they tell where each command
//! starts and ends. The scripts are loaded on opening: the user's files are never changed.
use portopus_core::ssh::{LocalShell, ShellKind};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const BASH: &str = include_str!("portopus.bash");
const ZSH: &str = include_str!("portopus.zsh");
const POWERSHELL: &str = include_str!("portopus.ps1");
const WSL: &str = include_str!("portopus-wsl.sh");

/// What starts a shell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellCommand {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, OsString)>,
}

fn on_path(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    names.iter().find_map(|name| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|p| p.is_file())
    })
}

fn shell(id: &str, name: &str, kind: ShellKind, program: &Path) -> LocalShell {
    LocalShell {
        id: id.into(),
        name: name.into(),
        kind,
        program: program.to_string_lossy().into_owned(),
        distro: None,
    }
}

/// The first one is the default. Blocks: on Windows it asks WSL for its distributions.
#[cfg(windows)]
pub fn detect_shells() -> Vec<LocalShell> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let mut found = Vec::new();
    let seven = on_path(&["pwsh.exe"]).or_else(|| {
        var("ProgramFiles")
            .map(|p| p.join(r"PowerShell\7\pwsh.exe"))
            .filter(|p| p.is_file())
    });
    if let Some(p) = seven {
        found.push(shell("pwsh", "PowerShell 7", ShellKind::PowerShell, &p));
    }
    if let Some(p) = on_path(&["powershell.exe"]) {
        let name = "Windows PowerShell";
        found.push(shell("powershell", name, ShellKind::PowerShell, &p));
    }
    // `System32\bash.exe` is WSL, so Git Bash is looked for where Git is.
    let git = on_path(&["git.exe"]).and_then(|p| Some(p.parent()?.parent()?.to_owned()));
    let bash = git
        .into_iter()
        .chain(var("ProgramFiles").map(|p| p.join("Git")))
        .chain(var("LOCALAPPDATA").map(|p| p.join(r"Programs\Git")))
        .map(|dir| dir.join(r"bin\bash.exe"))
        .find(|p| p.is_file());
    if let Some(p) = bash {
        found.push(shell("gitbash", "Git Bash", ShellKind::Bash, &p));
    }
    if let Some(p) = var("COMSPEC").or_else(|| on_path(&["cmd.exe"])) {
        found.push(shell("cmd", "Command Prompt", ShellKind::Cmd, &p));
    }
    if let Some(p) = on_path(&["wsl.exe"]) {
        for distro in wsl_distros(&p) {
            found.push(LocalShell {
                distro: Some(distro.clone()),
                ..shell(&format!("wsl:{distro}"), &distro, ShellKind::Wsl, &p)
            });
        }
    }
    found
}

#[cfg(windows)]
fn wsl_distros(wsl: &Path) -> Vec<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = std::process::Command::new(wsl)
        .args(["--list", "--quiet"])
        .stdin(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match output {
        Ok(o) if o.status.success() => parse_distros(&o.stdout),
        _ => Vec::new(),
    }
}

/// `wsl --list` answers in UTF-16, or in UTF-8 when `WSL_UTF8` is set.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_distros(output: &[u8]) -> Vec<String> {
    let text = if output.contains(&0) {
        let units: Vec<u16> = output
            .as_chunks()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(output).into_owned()
    };
    text.lines()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}'))
        // Docker's own distributions have no shell to use.
        .filter(|l| !l.is_empty() && !l.starts_with("docker-desktop"))
        .map(str::to_owned)
        .collect()
}

#[cfg(not(windows))]
pub fn detect_shells() -> Vec<LocalShell> {
    let mut found: Vec<LocalShell> = Vec::new();
    let default = std::env::var_os("SHELL").map(PathBuf::from);
    let listed = std::fs::read_to_string("/etc/shells").unwrap_or_default();
    let listed = listed
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with('/'))
        .map(PathBuf::from);
    let extra = on_path(&["pwsh"]);
    for path in default.into_iter().chain(listed).chain(extra) {
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        // The same shell is usually listed in /bin and in /usr/bin.
        if !path.is_file() || found.iter().any(|s| s.id == name) {
            continue;
        }
        let kind = match name.as_str() {
            "bash" => ShellKind::Bash,
            "zsh" => ShellKind::Zsh,
            "pwsh" => ShellKind::PowerShell,
            _ => ShellKind::Other,
        };
        found.push(shell(&name, &name, kind, &path));
    }
    found
}

/// Writes the scripts that the shells load. `dir` belongs to the app.
pub fn write_scripts(dir: &Path) -> std::io::Result<()> {
    let zsh = dir.join("zsh");
    std::fs::create_dir_all(&zsh)?;
    for (path, text) in [
        (dir.join("portopus.bash"), BASH),
        (dir.join("portopus-wsl.sh"), WSL),
        (zsh.join(".zshenv"), ZSH),
    ] {
        // Rewriting it could catch another shell in the middle of reading.
        if std::fs::read_to_string(&path).is_ok_and(|t| t == text) {
            continue;
        }
        let partial = path.with_extension("partial");
        std::fs::write(&partial, text)?;
        std::fs::rename(&partial, &path)?;
    }
    Ok(())
}

/// How to open `shell` with marks around each command. `mark` is a random value that only this
/// terminal knows: output that imitates the marks, such as a file shown with `cat`, is ignored.
/// `None` opens it plain, and `cwd` only matters to WSL, whose folders Windows cannot enter.
/// `extra` are the variables chosen by the user.
pub fn shell_command(
    shell: &LocalShell,
    scripts: Option<(&Path, &str)>,
    cwd: Option<&str>,
    extra: &BTreeMap<String, String>,
) -> ShellCommand {
    let mut command = ShellCommand {
        program: shell.program.clone(),
        ..ShellCommand::default()
    };
    let extra: Vec<_> = extra
        .iter()
        .filter(|(k, v)| !k.is_empty() && !k.contains(['=', '\0']) && !v.contains('\0'))
        .collect();
    let env = |command: &mut ShellCommand, key: &str, value: OsString| {
        command.env.push((key.into(), value));
    };
    let args: Vec<String> = match (shell.kind, scripts) {
        (ShellKind::PowerShell, None) => vec!["-NoLogo".into()],
        (ShellKind::PowerShell, Some((_, mark))) => {
            env(&mut command, "PORTOPUS_MARK", mark.into());
            let script = POWERSHELL
                .lines()
                .filter(|l| !l.starts_with('#'))
                .collect::<Vec<_>>()
                .join("\n");
            vec![
                "-NoLogo".into(),
                "-NoExit".into(),
                "-Command".into(),
                script,
            ]
        }
        // Git Bash and macOS open login shells.
        (ShellKind::Bash, None) if cfg!(any(windows, target_os = "macos")) => {
            vec!["--login".into(), "-i".into()]
        }
        (ShellKind::Bash, Some((dir, mark))) => {
            env(&mut command, "PORTOPUS_MARK", mark.into());
            if cfg!(any(windows, target_os = "macos")) {
                env(&mut command, "PORTOPUS_LOGIN", "1".into());
            }
            let file = dir.join("portopus.bash").to_string_lossy().into_owned();
            vec!["--init-file".into(), file, "-i".into()]
        }
        (ShellKind::Zsh, Some((dir, mark))) => {
            env(&mut command, "PORTOPUS_MARK", mark.into());
            let own = std::env::var_os("ZDOTDIR").unwrap_or_default();
            env(&mut command, "PORTOPUS_ZDOTDIR", own);
            env(&mut command, "ZDOTDIR", dir.join("zsh").into());
            login()
        }
        (ShellKind::Zsh, None) => login(),
        (ShellKind::Cmd, Some((_, mark))) => {
            // It has no way of telling when a command starts, only where it is.
            let own = std::env::var("PROMPT").unwrap_or_else(|_| "$P$G".into());
            let prompt = format!("$E]633;{mark};cwd;$P$E\\{own}");
            env(&mut command, "PROMPT", prompt.into());
            Vec::new()
        }
        (ShellKind::Wsl, scripts) => {
            let mut args = vec!["-d".into(), shell.distro.clone().unwrap_or_default()];
            args.extend(["--cd".into(), cwd.unwrap_or("~").into()]);
            // Only what this list names crosses over from Windows.
            let mut shared: Vec<String> = std::env::var("WSLENV").into_iter().collect();
            shared.extend(extra.iter().map(|(k, _)| (*k).clone()));
            if let Some((dir, mark)) = scripts {
                env(&mut command, "PORTOPUS_MARK", mark.into());
                env(&mut command, "PORTOPUS_SHELL", dir.into());
                shared.push("PORTOPUS_MARK:PORTOPUS_SHELL/p".into());
                let start = ". \"$PORTOPUS_SHELL/portopus-wsl.sh\"";
                args.extend(["-e", "sh", "-c", start].map(String::from));
            }
            env(&mut command, "WSLENV", shared.join(":").into());
            args
        }
        _ => Vec::new(),
    };
    command.args = args;
    for (key, value) in extra {
        env(&mut command, key, value.into());
    }
    command
}

fn login() -> Vec<String> {
    if cfg!(target_os = "macos") {
        vec!["-l".into()]
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_encodings_of_the_distributions() {
        let utf16: Vec<u8> = "Ubuntu-24.04\r\ndocker-desktop\r\nDebian\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(parse_distros(&utf16), ["Ubuntu-24.04", "Debian"]);
        assert_eq!(parse_distros(b"Arch\n\n"), ["Arch"]);
    }

    #[test]
    fn the_powershell_script_survives_being_an_argument() {
        let body: Vec<_> = POWERSHELL.lines().filter(|l| !l.starts_with('#')).collect();
        assert!(!body.iter().any(|l| l.contains('"') || l.contains(" #")));
    }

    #[test]
    fn detects_at_least_one_shell_without_repeating_ids() {
        let found = detect_shells();
        assert!(!found.is_empty());
        let ids: std::collections::HashSet<_> = found.iter().map(|s| &s.id).collect();
        assert_eq!(ids.len(), found.len());
    }
}
