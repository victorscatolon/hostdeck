//! How to reach the service of an engine.
use crate::process::Process;
use async_trait::async_trait;
use portopus_core::containers::ContainerEngine;
use portopus_core::ssh::{BoxStream, SshChannels};
use portopus_core::{Error, ErrorCode, Result};
use std::sync::Arc;

/// Opens a connection to the API. Each one carries one request at a time.
#[async_trait]
pub trait Dial: Send + Sync {
    async fn dial(&self) -> Result<BoxStream>;
}

/// Unix socket or, on Windows, named pipe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalDial {
    pub path: String,
}

/// Nobody listening means that the service is off, whatever the system calls it.
fn unreachable(e: std::io::Error) -> Error {
    let mut error = Error::from(e);
    if matches!(error.code, ErrorCode::NotFound | ErrorCode::Io) {
        error.code = ErrorCode::Network;
    }
    error
}

#[cfg(unix)]
async fn connect(path: &str) -> Result<BoxStream> {
    let stream = tokio::net::UnixStream::connect(path)
        .await
        .map_err(unreachable)?;
    Ok(Box::new(stream))
}

#[cfg(windows)]
async fn connect(path: &str) -> Result<BoxStream> {
    use std::time::{Duration, Instant};
    use tokio::net::windows::named_pipe::ClientOptions;
    const ERROR_PIPE_BUSY: i32 = 231;
    let path = path.replace('/', "\\");
    // `\\server\pipe\name` would go to the network.
    if !path.starts_with(r"\\.\pipe\") {
        return Err(Error::invalid("the address is not a pipe of this computer"));
    }
    let limit = Instant::now() + Duration::from_secs(2);
    loop {
        match ClientOptions::new().open(&path) {
            Ok(pipe) => return Ok(Box::new(pipe)),
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && Instant::now() < limit => {
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            Err(e) => return Err(unreachable(e)),
        }
    }
}

#[async_trait]
impl Dial for LocalDial {
    async fn dial(&self) -> Result<BoxStream> {
        connect(&self.path).await
    }
}

/// Program whose input and output are the connection, such as `docker system dial-stdio`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StdioDial {
    pub program: String,
    pub args: Vec<String>,
}

pub(crate) fn program(engine: ContainerEngine) -> &'static str {
    match engine {
        ContainerEngine::Docker => "docker",
        ContainerEngine::Podman => "podman",
    }
}

impl StdioDial {
    pub fn wsl(distro: &str, engine: ContainerEngine) -> Self {
        // With `-e` no shell interprets anything.
        let args = ["-d", distro, "-e", program(engine), "system", "dial-stdio"];
        Self {
            program: "wsl.exe".into(),
            args: args.map(String::from).to_vec(),
        }
    }
}

#[async_trait]
impl Dial for StdioDial {
    async fn dial(&self) -> Result<BoxStream> {
        let process = Process::spawn(&self.program, &self.args)?;
        Ok(Box::new(process.into_stream()))
    }
}

/// `dial-stdio` through an SSH connection.
pub struct RemoteDial {
    pub channels: Arc<dyn SshChannels>,
    pub engine: ContainerEngine,
}

/// `script` for the shell of the user on the host, which may be any: it cannot have single quotes.
/// Without a login, the PATH lacks the folders where macOS and rootless Docker keep the programs.
pub(crate) fn remote_command(script: &str) -> String {
    format!(
        "sh -c 'PATH=\"$PATH:/usr/local/bin:/opt/homebrew/bin:/opt/podman/bin:$HOME/bin:$HOME/.docker/bin:$HOME/.orbstack/bin:$HOME/.rd/bin\"; export PATH; {script}'"
    )
}

/// `exec` leaves no shell between the connection and the program: ending it ends the program.
pub(crate) fn remote_dial_command(engine: ContainerEngine) -> String {
    remote_command(&format!("exec {} system dial-stdio", program(engine)))
}

#[async_trait]
impl Dial for RemoteDial {
    async fn dial(&self) -> Result<BoxStream> {
        let command = remote_dial_command(self.engine);
        let process = Process::remote(self.channels.as_ref(), &command).await?;
        Ok(Box::new(process.into_stream()))
    }
}
