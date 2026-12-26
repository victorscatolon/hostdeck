//! Without the `local-terminal` feature the functions exist, but report it as unavailable.
use crate::terminal::{FlowOptions, TerminalReceiver, TerminalSession};
use portopus_core::model::{SerialFlow, SerialParity};
use portopus_core::ssh::{LocalShell, SerialPort, TerminalSize};
use portopus_core::{Error, ErrorCode, Result};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct LocalTerminalOptions {
    pub size: TerminalSize,
    pub program: Option<String>,
    pub args: Vec<String>,
    pub env: Vec<(String, OsString)>,
    pub cwd: Option<PathBuf>,
    pub startup_command: Option<String>,
    pub flow: FlowOptions,
}

impl Default for LocalTerminalOptions {
    fn default() -> Self {
        Self {
            size: TerminalSize { cols: 80, rows: 24 },
            program: None,
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
            startup_command: None,
            flow: FlowOptions::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SerialOptions {
    pub port: String,
    pub baud_rate: u32,
    pub data_bits: u8,
    pub stop_bits: u8,
    pub parity: SerialParity,
    pub flow_control: SerialFlow,
    pub flow: FlowOptions,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellCommand {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, OsString)>,
}

fn unsupported(what: &str) -> Error {
    Error::new(
        ErrorCode::Unsupported,
        format!("{what} is not available in this build"),
    )
}

pub fn detect_shells() -> Vec<LocalShell> {
    Vec::new()
}

pub fn write_scripts(_: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

pub fn shell_command(
    shell: &LocalShell,
    _: Option<(&Path, &str)>,
    _: Option<&str>,
    _: &BTreeMap<String, String>,
) -> ShellCommand {
    ShellCommand {
        program: shell.program.clone(),
        ..ShellCommand::default()
    }
}

#[allow(clippy::unused_async)]
pub async fn open_local_terminal(
    _: LocalTerminalOptions,
) -> Result<(TerminalSession, TerminalReceiver)> {
    Err(unsupported("the local terminal"))
}

#[allow(clippy::unused_async)]
pub async fn open_serial_terminal(_: SerialOptions) -> Result<(TerminalSession, TerminalReceiver)> {
    Err(unsupported("the serial port"))
}

pub fn serial_ports() -> Result<Vec<SerialPort>> {
    Ok(Vec::new())
}
