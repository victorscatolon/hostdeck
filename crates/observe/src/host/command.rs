//! Fixed scripts and the meaning of their failures. Names and numbers go as arguments, so they are
//! never read as code, and the login shell of the user does not matter.
use crate::remote::{Output, quote, run};
use portopus_core::ssh::SshChannels;
use portopus_core::{Error, ErrorCode, Result};

/// A session without a login shell may lack these folders in the PATH.
macro_rules! script {
    ($body:expr) => {
        concat!(
            "export LC_ALL=C PATH=\"$PATH:/usr/sbin:/sbin:/usr/local/bin:/snap/bin\"\n",
            $body
        )
    };
}
pub(super) use script;

/// `$D` is docker, or podman where only that one exists.
macro_rules! docker {
    ($body:expr) => {
        $crate::host::command::script!(concat!(
            "D=docker; command -v docker >/dev/null 2>&1 || D=podman\n",
            "command -v $D >/dev/null 2>&1 || exit 127\n",
            $body
        ))
    };
}
pub(super) use docker;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    /// `/proc` and the basic commands.
    System,
    Docker,
    Systemd,
    Journal,
}

pub(super) fn line(script: &str, args: &[&str]) -> String {
    let mut command = format!("sh -c {} sh", quote(script));
    for arg in args {
        command.push(' ');
        command.push_str(&quote(arg));
    }
    command
}

pub(super) async fn read(
    channels: &dyn SshChannels,
    tool: Tool,
    script: &str,
    args: &[&str],
) -> Result<Output> {
    let output = run(channels, &line(script, args)).await?;
    let failed = match output.code {
        Some(code) => code != 0,
        None => output.stdout.is_empty(),
    };
    if failed {
        Err(failure(tool, output.code, &output.stderr))
    } else {
        Ok(output)
    }
}

pub(super) fn failure(tool: Tool, code: Option<u32>, stderr: &str) -> Error {
    let text = stderr.to_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|p| text.contains(p));
    let unsupported = |message: &str| Error::new(ErrorCode::Unsupported, message);
    if tool == Tool::System {
        return unsupported("only Linux hosts can be read, and this one is not or has no shell");
    }
    let name = match tool {
        Tool::Docker => "docker",
        Tool::Journal => "the systemd journal",
        Tool::System | Tool::Systemd => "systemd",
    };
    if has(&[
        "permission denied",
        "access denied",
        "insufficient permissions",
    ]) || has(&["not seeing messages from other users"])
    {
        return Error::new(
            ErrorCode::PermissionDenied,
            format!("the user of this host is not allowed to use {name}"),
        );
    }
    if code == Some(127) {
        return unsupported(&format!("{name} is not installed on this host"));
    }
    if has(&[
        "not been booted with systemd",
        "connect to bus",
        "connect to system scope bus",
    ]) {
        return unsupported("this host does not run systemd");
    }
    if has(&["no journal files were"]) {
        return unsupported("this host does not keep a systemd journal");
    }
    if has(&[
        "cannot connect to the docker daemon",
        "is the docker daemon running",
    ]) {
        return Error::new(ErrorCode::Network, "docker is not running on this host");
    }
    if has(&["does not support reading"]) {
        return unsupported("the logs of this container go somewhere docker cannot read");
    }
    if has(&["no such container", "no container with name"]) {
        return Error::not_found("container");
    }
    let first = stderr.lines().next().unwrap_or_default();
    let first: String = super::text::plain(first).chars().take(200).collect();
    Error::new(
        ErrorCode::Io,
        format!("{name} failed on this host: {first}"),
    )
}

/// Name that goes to a command.
pub(super) fn checked_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('-') || name.chars().any(char::is_control) {
        return Err(Error::invalid("invalid container or service name"));
    }
    Ok(name)
}

/// Lines between a marker and the next one. The scripts print each marker alone in a line.
pub(super) fn sections<'a>(text: &'a str, markers: &[&str]) -> Vec<(&'a str, Vec<&'a str>)> {
    let mut found: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in text.lines() {
        match line.strip_prefix('@').filter(|m| markers.contains(m)) {
            Some(marker) => found.push((marker, Vec::new())),
            None => {
                if let Some((_, lines)) = found.last_mut() {
                    lines.push(line);
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_have_a_reason() {
        let code = |tool, code, text: &str| failure(tool, Some(code), text).code;
        let denied = "permission denied while trying to connect to the Docker daemon socket at unix:///var/run/docker.sock: Get \"http://%2Fvar%2Frun%2Fdocker.sock/v1.47/containers/json?all=1\": dial unix /var/run/docker.sock: connect: permission denied";
        assert_eq!(code(Tool::Docker, 1, denied), ErrorCode::PermissionDenied);
        assert_eq!(code(Tool::Docker, 127, ""), ErrorCode::Unsupported);
        assert_eq!(
            failure(Tool::Docker, Some(127), "").message,
            "docker is not installed on this host"
        );
        let container = "System has not been booted with systemd as init system (PID 1). Can't operate.\nFailed to connect to bus: Host is down";
        assert_eq!(code(Tool::Systemd, 1, container), ErrorCode::Unsupported);
        let stopped = "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?";
        assert_eq!(code(Tool::Docker, 1, stopped), ErrorCode::Network);
        let gone = "Error response from daemon: No such container: x";
        assert_eq!(code(Tool::Docker, 1, gone), ErrorCode::NotFound);
        assert_eq!(code(Tool::System, 97, ""), ErrorCode::Unsupported);
    }

    #[test]
    fn names_that_look_like_options_are_refused() {
        for bad in ["", " ", "-f", "--follow", "a\nb"] {
            assert!(checked_name(bad).is_err(), "{bad:?}");
        }
        assert_eq!(checked_name("a b;$(c)").unwrap(), "a b;$(c)");
        assert_eq!(line("x", &["a'b"]), r"sh -c 'x' sh 'a'\''b'");
    }
}
