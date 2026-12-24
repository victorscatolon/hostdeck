//! Local terminals: which shell to open and what is known about the folder it is in.
use crate::commands::App;
use hostdeck_core::model::TerminalProfile;
use hostdeck_core::ssh::{Completion, CompletionKind, LocalShell, ShellKind, TerminalSize};
use hostdeck_core::{Error, Result, new_id};
use hostdeck_ssh::{LocalTerminalOptions, shell_command, write_scripts};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

const MAX_SUGGESTIONS: usize = 200;
/// Entries read from a folder before giving up on the rest.
const MAX_ENTRIES: usize = 5000;

pub struct Start {
    pub shell: LocalShell,
    pub mark: Option<String>,
    pub options: LocalTerminalOptions,
}

/// Chooses profile, shell and folder.
pub async fn prepare(
    app: &App<'_>,
    cwd: Option<String>,
    profile: Option<String>,
    size: TerminalSize,
) -> Result<Start> {
    let prefs = app.store.preferences().await?;
    let shells = app.shells(false).await?;
    let wanted = profile.unwrap_or(prefs.terminal_default);
    let profile = prefs.terminal_profiles.into_iter().find(|p| p.id == wanted);
    let shell = pick(&shells, &wanted, profile.as_ref())?;
    let profile = profile.unwrap_or_default();
    let folder = [cwd, profile.cwd]
        .into_iter()
        .flatten()
        .find(|dir| host_path(&shell, None, dir).is_some_and(|p| p.is_dir()));
    let mut mark = None;
    if prefs.terminal_blocks && shell.kind != ShellKind::Other {
        match write_scripts(&app.shell_scripts) {
            Ok(()) => mark = Some(new_id()),
            Err(e) => tracing::warn!("the shell opens without marks: {e}"),
        }
    }
    let scripts = mark.as_deref().map(|m| (app.shell_scripts.as_path(), m));
    let start = shell_command(&shell, scripts, folder.as_deref(), &profile.env);
    // The folders of WSL belong to `--cd`; Windows cannot start a process there.
    let cwd = folder
        .filter(|_| shell.kind != ShellKind::Wsl)
        .and_then(|dir| host_path(&shell, None, &dir))
        .or_else(crate::resolve::home);
    Ok(Start {
        options: LocalTerminalOptions {
            size,
            program: Some(start.program),
            args: start.args,
            env: start.env,
            cwd,
            startup_command: profile.startup_command,
            ..LocalTerminalOptions::default()
        },
        shell,
        mark,
    })
}

/// A profile whose shell is missing is an error, because its command was written for that shell.
/// Anything else falls back to the first shell: the choice may have come from another computer.
fn pick(
    shells: &[LocalShell],
    wanted: &str,
    profile: Option<&TerminalProfile>,
) -> Result<LocalShell> {
    let id = profile.map_or(wanted, |p| p.shell.as_str());
    let found = shells.iter().find(|s| s.id == id);
    match (found, profile) {
        (Some(shell), _) => Ok(shell.clone()),
        (None, Some(p)) if !p.shell.is_empty() => {
            Err(Error::not_found(format!("shell {}", p.shell)))
        }
        _ => shells
            .first()
            .cloned()
            .ok_or_else(|| Error::not_found("shell")),
    }
}

/// Where a path written in the shell is for this process. Network paths are refused: just looking
/// at one makes Windows send the user's credentials to that server.
fn host_path(shell: &LocalShell, cwd: Option<&str>, path: &str) -> Option<PathBuf> {
    if path.is_empty() || path.contains(char::is_control) {
        return None;
    }
    let network = |p: &str| cfg!(windows) && p.replace('\\', "/").starts_with("//");
    if network(path) {
        return None;
    }
    let posix = cfg!(windows) && !matches!(shell.kind, ShellKind::PowerShell | ShellKind::Cmd);
    if let (Some(rest), true) = (path.strip_prefix('/'), posix) {
        return posix_path(shell, rest);
    }
    let home = path
        .strip_prefix('~')
        .filter(|r| r.is_empty() || r.starts_with(['/', '\\']));
    if let Some(rest) = home {
        // The home folder of WSL is not known here.
        return (shell.kind != ShellKind::Wsl)
            .then(crate::resolve::home)
            .flatten()
            .map(|h| h.join(rest.trim_start_matches(['/', '\\'])));
    }
    let direct = Path::new(path);
    if direct.is_absolute() {
        return Some(direct.into());
    }
    // `C:name` and `\name` depend on the current drive of this process.
    let relative = direct
        .components()
        .all(|c| !matches!(c, Component::Prefix(_) | Component::RootDir));
    if !relative {
        return None;
    }
    let base = host_path(shell, None, cwd?)?;
    Some(base.join(path))
}

/// `/c/Users` in Git Bash, `/mnt/c/Users` and `/home` in WSL. `rest` comes without the first slash.
fn posix_path(shell: &LocalShell, rest: &str) -> Option<PathBuf> {
    let wsl = shell.kind == ShellKind::Wsl;
    let on_drive = if wsl {
        rest.strip_prefix("mnt/")
    } else {
        Some(rest)
    };
    if let Some(on_drive) = on_drive {
        let (drive, inside) = on_drive.split_once('/').unwrap_or((on_drive, ""));
        if drive.len() == 1 && drive.chars().all(|c| c.is_ascii_alphabetic()) {
            return Some(
                format!("{}:\\{}", drive.to_uppercase(), inside.replace('/', "\\")).into(),
            );
        }
    }
    let distro = shell.distro.as_ref().filter(|_| wsl)?;
    // A backslash is an ordinary character there, and would be a separator here.
    if rest.contains('\\') {
        return None;
    }
    Some(format!(r"\\wsl.localhost\{distro}\{}", rest.replace('/', "\\")).into())
}

/// Resolves `.` and `..` without touching the disk, for display.
fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

pub fn existing_file(shell: &LocalShell, cwd: Option<&str>, path: &str) -> Option<String> {
    let found = tidy(&host_path(shell, cwd, path)?);
    found
        .is_file()
        .then(|| found.to_str().map(str::to_owned))
        .flatten()
}

fn read_start(path: &Path) -> Option<String> {
    let mut text = String::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(4096).read_to_string(&mut text).ok()?;
    Some(text.trim().to_owned())
}

/// Folder with the `HEAD` of the repository `dir` belongs to.
fn git_dir(shell: &LocalShell, dir: &Path) -> Option<PathBuf> {
    let (parent, git) = dir
        .ancestors()
        .map(|a| (a, a.join(".git")))
        .find(|(_, git)| git.exists())?;
    if git.is_dir() {
        return Some(git);
    }
    // Worktrees and submodules point to another folder.
    let text = read_start(&git)?;
    let target = text.strip_prefix("gitdir:")?.trim();
    if target.starts_with('/') || Path::new(target).is_absolute() {
        host_path(shell, None, target)
    } else {
        Some(parent.join(target))
    }
}

/// Reads the files of git instead of running it: this happens at every prompt.
pub fn branch(shell: &LocalShell, cwd: &str) -> Option<String> {
    let head = read_start(&git_dir(shell, &host_path(shell, None, cwd)?)?.join("HEAD"))?;
    match head.strip_prefix("ref: ") {
        Some(name) => Some(name.strip_prefix("refs/heads/").unwrap_or(name).to_owned()),
        None => Some(head.chars().take(7).collect()).filter(|h: &String| !h.is_empty()),
    }
}

fn branches(shell: &LocalShell, cwd: &str) -> Option<BTreeSet<String>> {
    let git = git_dir(shell, &host_path(shell, None, cwd)?)?;
    // A worktree keeps the branches in the main repository.
    let common = match read_start(&git.join("commondir")) {
        Some(dir) if Path::new(&dir).is_relative() => git.join(dir),
        _ => git,
    };
    let mut found = BTreeSet::new();
    if let Ok(packed) = std::fs::read_to_string(common.join("packed-refs")) {
        found.extend(
            packed
                .lines()
                .filter_map(|l| l.split_once(" refs/heads/").map(|(_, n)| n.to_owned())),
        );
    }
    let mut pending = vec![(common.join("refs/heads"), String::new())];
    while let Some((dir, prefix)) = pending.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                pending.push((entry.path(), format!("{name}/")));
            } else if found.len() < MAX_ENTRIES {
                found.insert(name);
            }
        }
    }
    Some(found)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Wanted {
    Command,
    Path,
    Folder,
    Branch,
}

/// Suggestions that start with `word`.
pub fn complete(
    shell: &LocalShell,
    cwd: Option<&str>,
    word: &str,
    wanted: Wanted,
) -> Vec<Completion> {
    let as_kind = |kind| move |text| Completion { text, kind };
    match wanted {
        Wanted::Branch => cwd
            .and_then(|cwd| branches(shell, cwd))
            .into_iter()
            .flatten()
            .filter(|b| b.starts_with(word))
            .take(MAX_SUGGESTIONS)
            .map(as_kind(CompletionKind::Branch))
            .collect(),
        // Programs inside WSL are not in the PATH of this process.
        Wanted::Command if shell.kind == ShellKind::Wsl || word.is_empty() => Vec::new(),
        Wanted::Command => programs()
            .iter()
            .filter(|p| starts_with(p, word, cfg!(windows)))
            .take(MAX_SUGGESTIONS)
            .cloned()
            .map(as_kind(CompletionKind::Command))
            .collect(),
        Wanted::Path | Wanted::Folder => {
            paths(shell, cwd, word, wanted == Wanted::Folder).unwrap_or_default()
        }
    }
}

fn starts_with(name: &str, prefix: &str, ignore_case: bool) -> bool {
    if ignore_case {
        name.to_lowercase().starts_with(&prefix.to_lowercase())
    } else {
        name.starts_with(prefix)
    }
}

fn paths(
    shell: &LocalShell,
    cwd: Option<&str>,
    word: &str,
    only_folders: bool,
) -> Option<Vec<Completion>> {
    let backslash = cfg!(windows) && matches!(shell.kind, ShellKind::PowerShell | ShellKind::Cmd);
    let cut = word
        .rfind(|c| c == '/' || (backslash && c == '\\'))
        .map_or(0, |at| at + 1);
    let (dir, prefix) = word.split_at(cut);
    let from = host_path(shell, cwd, if dir.is_empty() { "." } else { dir })?;
    let separator = match dir.chars().last() {
        Some(c) => c,
        None if backslash => '\\',
        None => '/',
    };
    let ignore_case = cfg!(any(windows, target_os = "macos")) && shell.kind != ShellKind::Wsl;
    let mut found: Vec<Completion> = std::fs::read_dir(from)
        .ok()?
        .flatten()
        .take(MAX_ENTRIES)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let hidden = name.starts_with('.') && !prefix.starts_with('.');
            if hidden || !starts_with(&name, prefix, ignore_case) {
                return None;
            }
            // Follows links, unlike the type of the entry.
            let folder = entry.path().is_dir();
            (folder || !only_folders).then(|| {
                let end = if folder {
                    separator.to_string()
                } else {
                    String::new()
                };
                let kind = if folder {
                    CompletionKind::Folder
                } else {
                    CompletionKind::File
                };
                Completion {
                    text: format!("{dir}{name}{end}"),
                    kind,
                }
            })
        })
        .collect();
    found.sort_by_key(|c| (c.kind, c.text.to_lowercase()));
    found.truncate(MAX_SUGGESTIONS);
    Some(found)
}

/// Programs in the PATH, read once.
fn programs() -> &'static BTreeSet<String> {
    static FOUND: OnceLock<BTreeSet<String>> = OnceLock::new();
    FOUND.get_or_init(|| {
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten())
            .filter_map(|entry| program_name(&entry.file_name().into_string().ok()?))
            .collect()
    })
}

fn program_name(file: &str) -> Option<String> {
    if !cfg!(windows) {
        return Some(file.to_owned());
    }
    let (name, extension) = file.rsplit_once('.')?;
    ["exe", "cmd", "bat", "com", "ps1"]
        .contains(&extension.to_lowercase().as_str())
        .then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(kind: ShellKind) -> LocalShell {
        LocalShell {
            id: "x".into(),
            name: "x".into(),
            kind,
            program: "x".into(),
            distro: Some("Ubuntu".into()),
        }
    }

    #[test]
    fn branch_of_repositories_and_worktrees() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let inside = root.join("src/deep");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(root.join(".git/refs/heads/feature")).unwrap();
        std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        std::fs::write(root.join(".git/refs/heads/feature/x"), "0").unwrap();
        std::fs::write(
            root.join(".git/packed-refs"),
            "# pack\nabc refs/heads/main\n",
        )
        .unwrap();
        let sh = shell(if cfg!(windows) {
            ShellKind::PowerShell
        } else {
            ShellKind::Bash
        });
        let at = inside.to_str().unwrap();
        assert_eq!(branch(&sh, at).as_deref(), Some("feature/x"));
        let names = |word: &str| -> Vec<String> {
            let found = complete(&sh, Some(at), word, Wanted::Branch);
            found.into_iter().map(|c| c.text).collect()
        };
        assert_eq!(names(""), ["feature/x", "main"]);
        assert_eq!(names("ma"), ["main"]);

        let tree = dir.path().join("tree");
        let meta = root.join(".git/worktrees/tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", meta.display())).unwrap();
        std::fs::write(meta.join("HEAD"), "0123456789abcdef\n").unwrap();
        std::fs::write(meta.join("commondir"), "../..\n").unwrap();
        let at = tree.to_str().unwrap();
        assert_eq!(branch(&sh, at).as_deref(), Some("0123456"));
        assert_eq!(complete(&sh, Some(at), "", Wanted::Branch).len(), 2);
        assert_eq!(branch(&sh, dir.path().to_str().unwrap()), None);
    }

    #[test]
    fn completes_paths_and_finds_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sources")).unwrap();
        for name in ["sample.txt", ".secret", "other"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        let sh = shell(ShellKind::Bash);
        let at = dir.path().to_str().unwrap();
        let texts = |word: &str, wanted| -> Vec<String> {
            let found = complete(&sh, Some(at), word, wanted);
            found.into_iter().map(|c| c.text).collect()
        };
        assert_eq!(texts("s", Wanted::Path), ["sources/", "sample.txt"]);
        assert_eq!(texts("./sa", Wanted::Path), ["./sample.txt"]);
        assert_eq!(texts("s", Wanted::Folder), ["sources/"]);
        assert_eq!(texts(".s", Wanted::Path), [".secret"]);
        assert!(
            existing_file(&sh, Some(at), "sources/../sample.txt")
                .is_some_and(|p| !p.contains(".."))
        );
        assert_eq!(existing_file(&sh, Some(at), "missing.txt"), None);
        assert_eq!(existing_file(&sh, None, "sample.txt"), None);
    }

    #[cfg(windows)]
    #[test]
    fn translates_paths_and_refuses_network_ones() {
        let at = |kind, path: &str| host_path(&shell(kind), None, path);
        let is = |path: &str| Some(PathBuf::from(path));
        assert_eq!(at(ShellKind::Bash, "/c/Users/a"), is(r"C:\Users\a"));
        assert_eq!(at(ShellKind::Wsl, "/mnt/d/x"), is(r"D:\x"));
        assert_eq!(
            at(ShellKind::Wsl, "/home/a"),
            is(r"\\wsl.localhost\Ubuntu\home\a")
        );
        assert_eq!(at(ShellKind::PowerShell, r"C:\x"), is(r"C:\x"));
        for path in [
            r"\\evil\share",
            "//evil/share",
            r"/\evil\share",
            "C:x",
            r"\x",
            "",
        ] {
            assert_eq!(at(ShellKind::PowerShell, path), None, "{path}");
        }
        assert_eq!(at(ShellKind::Bash, "//evil/share"), None);
        assert_eq!(at(ShellKind::Wsl, r"/\evil"), None);
    }

    #[test]
    fn a_missing_shell_only_fails_for_a_profile_that_needs_it() {
        let shells = [shell(ShellKind::Bash)];
        let mut profile = TerminalProfile {
            shell: "gone".into(),
            ..TerminalProfile::default()
        };
        assert!(pick(&shells, "", Some(&profile)).is_err());
        profile.shell.clear();
        assert!(pick(&shells, "", Some(&profile)).is_ok());
        assert_eq!(pick(&shells, "gone", None).unwrap().id, "x");
        assert!(pick(&[], "x", None).is_err());
    }
}
