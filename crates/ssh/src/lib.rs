//! Conexões SSH do Hostdeck: pool por host, autenticação, terminal, exec, túneis e leitura do
//! `~/.ssh/config`. Nenhuma dependência de interface.
mod auth;
mod channel;
mod config;
mod error;
mod exec;
mod forward;
mod hostkey;
mod manager;
mod session;
mod shell;
mod socks;
mod stream;
mod terminal;

pub use config::{parse_ssh_config, read_ssh_config};
pub use exec::{ExecOptions, ExecOutput, exec_collect};
pub use forward::LocalTunnel;
pub use manager::{SshConnection, SshManager, SshOptions};
pub use shell::shell_quote;
#[cfg(feature = "local-terminal")]
pub use terminal::local::{LocalTerminalOptions, open_local_terminal};
pub use terminal::{
    FlowOptions, TerminalOptions, TerminalOutput, TerminalReceiver, TerminalSession,
};
