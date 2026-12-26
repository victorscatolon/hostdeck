//! Finds out which system the server runs, only to show its icon.
use crate::exec::{ExecOptions, exec_collect};
use portopus_core::Result;
use portopus_core::ssh::SshChannels;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// `uname` covers what has no os-release. In `cmd.exe` and PowerShell the whole line fails, and the
/// second attempt asks Windows itself.
const UNIX: &str = "cat /etc/os-release 2>/dev/null || cat /usr/lib/os-release 2>/dev/null; echo \"KERNEL=$(uname -s)\"";
const WINDOWS: &str = "cmd /c ver";

/// Id of the system: the `ID` of `os-release` ("ubuntu", "debian"), "macos", "freebsd", "windows"
/// and so on. `None` when the server does not say.
pub async fn detect_os(
    channels: &dyn SshChannels,
    cancel: &CancellationToken,
) -> Result<Option<String>> {
    for (command, read) in [
        (UNIX, unix as fn(&str) -> Option<String>),
        (WINDOWS, windows),
    ] {
        let options = ExecOptions {
            max_output: 16 * 1024,
            timeout: Duration::from_secs(10),
            ..ExecOptions::default()
        };
        let output = exec_collect(channels, command, options, cancel).await?;
        if let Some(os) = read(&String::from_utf8_lossy(&output.stdout)) {
            return Ok(Some(os));
        }
    }
    Ok(None)
}

fn unix(text: &str) -> Option<String> {
    let value = |key: &str| {
        text.lines().find_map(|l| {
            let v = l.trim().strip_prefix(key)?.strip_prefix('=')?;
            clean(v.trim_matches(['"', '\'']))
        })
    };
    if let Some(id) = value("ID") {
        return Some(id);
    }
    match value("KERNEL")?.as_str() {
        "darwin" => Some("macos".into()),
        k if ["mingw", "msys", "cygwin", "windows"]
            .iter()
            .any(|w| k.starts_with(w)) =>
        {
            Some("windows".into())
        }
        k => Some(k.to_owned()),
    }
}

fn windows(text: &str) -> Option<String> {
    text.contains("Windows").then(|| "windows".into())
}

/// The text comes from the server and is saved: only a short, plain id is accepted.
fn clean(value: &str) -> Option<String> {
    let v = value.trim().to_ascii_lowercase();
    let plain = v
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    (!v.is_empty() && v.len() <= 32 && plain).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_id_of_each_system() {
        let cases = [
            (
                "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\nID_LIKE=debian\nKERNEL=Linux\n",
                Some("ubuntu"),
            ),
            ("ID=\"rocky\"\nKERNEL=Linux\n", Some("rocky")),
            (
                "ID='opensuse-leap'\r\nKERNEL=Linux\r\n",
                Some("opensuse-leap"),
            ),
            ("KERNEL=Darwin\n", Some("macos")),
            ("KERNEL=FreeBSD\n", Some("freebsd")),
            ("KERNEL=MINGW64_NT-10.0-26200\n", Some("windows")),
            ("ID=<script>\n", None),
            ("% Invalid input detected", None),
            ("\"KERNEL=$(uname -s)\"\r\n", None),
            ("", None),
        ];
        for (text, expected) in cases {
            assert_eq!(unix(text).as_deref(), expected, "{text}");
        }
        assert_eq!(
            windows("\r\nMicrosoft Windows [Version 10.0.26100.1]\r\n").as_deref(),
            Some("windows")
        );
        assert_eq!(windows("sh: cmd: not found"), None);
    }
}
