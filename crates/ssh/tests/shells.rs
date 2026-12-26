//! Marks around each command, with the shells of this machine. Those that are missing are skipped.
#![allow(clippy::unwrap_used, clippy::panic)]
#![cfg(feature = "local-terminal")]
mod common;
use common::*;
use portopus_core::ssh::*;
use portopus_ssh::*;

const MARK: &str = "test-mark";

async fn open(shell: &LocalShell) -> (TerminalSession, TerminalReceiver, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    write_scripts(dir.path()).unwrap();
    let env = [("HD_EXTRA".to_owned(), "from profile".to_owned())].into();
    let start = shell_command(shell, Some((dir.path(), MARK)), None, &env);
    let (s, rx) = open_local_terminal(LocalTerminalOptions {
        program: Some(start.program),
        args: start.args,
        env: start.env,
        size: TerminalSize {
            cols: 120,
            rows: 30,
        },
        ..LocalTerminalOptions::default()
    })
    .await
    .unwrap();
    (s, rx, dir)
}

fn marks(output: &str) -> Vec<&str> {
    output
        .split(&format!("\x1b]633;{MARK};"))
        .skip(1)
        .map(|m| m.split(['\x07', '\x1b']).next().unwrap())
        .collect()
}

/// Kinds of the marks, with the exit code of `D`.
fn kinds(output: &str) -> Vec<&str> {
    marks(output)
        .into_iter()
        .map(|m| {
            if m.starts_with('D') {
                m
            } else {
                m.split(';').next().unwrap()
            }
        })
        .collect()
}

async fn each(kinds: &[ShellKind], test: impl AsyncFn(LocalShell)) {
    let shells = detect_shells();
    for shell in shells.into_iter().filter(|s| kinds.contains(&s.kind)) {
        eprintln!("shell: {}", shell.id);
        test(shell).await;
    }
}

async fn marks_commands(shell: LocalShell) {
    let (s, mut rx, _dir) = open(&shell).await;
    let end = format!("{MARK};B");
    let first = read_until(&s, &mut rx, &end).await;
    assert_eq!(kinds(&first), ["cwd", "A", "B"], "{}: {first:?}", shell.id);

    s.write(b"echo o''ne\r").await.unwrap();
    let ran = read_until(&s, &mut rx, &end).await;
    assert_eq!(
        kinds(&ran),
        ["C", "D;0", "cwd", "A", "B"],
        "{}: {ran:?}",
        shell.id
    );
    let output = ran.split(&format!("{MARK};C")).nth(1).unwrap();
    let output = output.split(&format!("{MARK};D")).next().unwrap();
    assert!(output.contains("one"), "{}: {output:?}", shell.id);

    let fail: &[u8] = match shell.kind {
        ShellKind::PowerShell if cfg!(windows) => b"cmd /c exit 7\r",
        // Not in a subshell, which bash 3.2 does not announce.
        _ => b"sh -c 'exit 7'\r",
    };
    s.write(fail).await.unwrap();
    let failed = read_until(&s, &mut rx, &end).await;
    assert!(kinds(&failed).contains(&"D;7"), "{}: {failed:?}", shell.id);

    // Enter alone is not a command.
    s.write(b"\r").await.unwrap();
    let empty = read_until(&s, &mut rx, &end).await;
    assert!(
        !kinds(&empty).iter().any(|k| k.starts_with('D')),
        "{}: {empty:?}",
        shell.id
    );

    // What runs in the shell does not see the mark.
    let peek: &[u8] = match shell.kind {
        ShellKind::PowerShell => b"\"[$env:PORTOPUS_MARK]\" + 'x'\r",
        _ => b"echo \"[$PORTOPUS_MARK]\"x\r",
    };
    s.write(peek).await.unwrap();
    let seen = read_until(&s, &mut rx, &end).await;
    assert!(seen.contains("[]x"), "{}: {seen:?}", shell.id);

    let extra: &[u8] = match shell.kind {
        ShellKind::PowerShell => b"\"[$env:HD_EXTRA]\" + 'x'\r",
        _ => b"echo \"[$HD_EXTRA]\"x\r",
    };
    s.write(extra).await.unwrap();
    read_until(&s, &mut rx, "[from profile]x").await;
}

#[tokio::test]
async fn powershell_marks_commands() {
    each(&[ShellKind::PowerShell], marks_commands).await;
}

#[tokio::test]
async fn bash_and_zsh_mark_commands() {
    each(&[ShellKind::Bash, ShellKind::Zsh], marks_commands).await;
}

#[tokio::test]
async fn wsl_marks_commands() {
    each(&[ShellKind::Wsl], marks_commands).await;
}

#[tokio::test]
async fn cmd_tells_only_its_folder() {
    each(&[ShellKind::Cmd], async |shell| {
        let (s, mut rx, _dir) = open(&shell).await;
        let first = read_until(&s, &mut rx, &format!("{MARK};cwd;")).await;
        assert_eq!(kinds(&first), ["cwd"]);
    })
    .await;
}
