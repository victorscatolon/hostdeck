//! Portopus SSH connections: per-host pool, authentication, terminal, exec, tunnels and reading
//! `~/.ssh/config`. No UI dependency.
mod auth;
mod channel;
mod config;
mod error;
mod exec;
mod forward;
mod hostkey;
mod manager;
#[cfg(not(feature = "local-terminal"))]
mod no_local;
mod os;
mod session;
mod shell;
#[cfg(feature = "local-terminal")]
mod shells;
mod socks;
mod stream;
mod terminal;
mod x11;

pub use config::{parse_ssh_config, read_ssh_config};
pub use exec::{ExecOptions, ExecOutput, exec_collect};
pub use forward::LocalTunnel;
pub use manager::{SshConnection, SshManager, SshOptions};
#[cfg(not(feature = "local-terminal"))]
pub use no_local::{
    LocalTerminalOptions, SerialOptions, ShellCommand, detect_shells, open_local_terminal,
    open_serial_terminal, serial_ports, shell_command, write_scripts,
};
pub use os::detect_os;
pub use session::dial;
pub use shell::shell_quote;
#[cfg(feature = "local-terminal")]
pub use shells::{ShellCommand, detect_shells, shell_command, write_scripts};
#[cfg(feature = "local-terminal")]
pub use terminal::local::{LocalTerminalOptions, open_local_terminal};
#[cfg(feature = "local-terminal")]
pub use terminal::serial::{SerialOptions, open_serial_terminal, serial_ports};
pub use terminal::{
    FlowOptions, TerminalOptions, TerminalOutput, TerminalReceiver, TerminalSession,
    telnet::open_telnet_terminal,
};
pub use x11::X11Server;
