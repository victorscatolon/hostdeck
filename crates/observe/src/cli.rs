//! Credentials of the cloud CLIs already installed. Fixed arguments, without a shell.
use hostdeck_core::{Error, ErrorCode, Result};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use zeroize::Zeroizing;

const TIMEOUT: Duration = Duration::from_secs(40);

/// Runs `program` and returns its output. `Unsupported` when it is not installed and `AuthFailed`
/// when it fails, which is almost always an expired login.
pub async fn run(program: &str, args: &[&str]) -> Result<Zeroizing<String>> {
    let path = find(program).ok_or_else(|| {
        Error::new(
            ErrorCode::Unsupported,
            format!("the {program} command was not found on this computer"),
        )
    })?;
    let mut command = Command::new(path);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = tokio::time::timeout(TIMEOUT, command.output())
        .await
        .map_err(|_| Error::new(ErrorCode::Timeout, format!("{program} took too long")))??;
    let stdout = Zeroizing::new(output.stdout);
    if !output.status.success() {
        // Only the first line: the rest is usually instructions.
        let reason = String::from_utf8_lossy(&output.stderr);
        let reason = reason.lines().map(str::trim).find(|l| !l.is_empty());
        let reason: String = reason.unwrap_or("no message").chars().take(300).collect();
        return Err(Error::new(
            ErrorCode::AuthFailed,
            format!("{program} failed: {reason}"),
        ));
    }
    std::str::from_utf8(&stdout)
        .map(|s| Zeroizing::new(s.to_owned()))
        .map_err(|_| Error::internal(format!("{program} answered in an unknown format")))
}

/// Looks only in the folders of `PATH`, never in the current one.
fn find(program: &str) -> Option<PathBuf> {
    let names: Vec<OsString> = if cfg!(windows) {
        ["exe", "cmd"]
            .iter()
            .map(|e| format!("{program}.{e}").into())
            .collect()
    } else {
        vec![program.into()]
    };
    let mut folders: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|p| p.is_absolute())
        .collect();
    // An app opened from the macOS Finder does not receive the PATH of the shell.
    if cfg!(target_os = "macos") {
        folders.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    }
    folders
        .iter()
        .flat_map(|dir| names.iter().map(move |n| dir.join(n)))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_missing_program_is_unsupported() {
        let e = run("hostdeck-does-not-exist", &[]).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported);
    }
}
