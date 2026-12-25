//! Screens of other computers over VNC and RDP. No UI dependency: the pictures come out as the bytes
//! described in `wire`.
mod rdp;
mod rdp_file;
mod screen;
mod session;
mod vnc;
pub mod wire;

pub use rdp_file::read_rdp_file;
pub use screen::{Rect, Screen};
pub use session::{DesktopOutput, DesktopReceiver, DesktopSession};

use hostdeck_core::model::DesktopProtocol;
use hostdeck_core::ssh::{BoxStream, SshDelegate};
use hostdeck_core::{Error, Result, Secret};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Destination already resolved, with the password in hand. Only circulates inside the core.
#[derive(Debug, Clone)]
pub struct DesktopTarget {
    pub protocol: DesktopProtocol,
    /// Name of the server, for TLS and for NLA.
    pub address: String,
    pub port: u16,
    /// Under what address an accepted certificate is remembered. Through an SSH host it includes the
    /// host, because every server has its own "127.0.0.1".
    pub known_as: String,
    /// The stream goes inside an SSH connection.
    pub tunnelled: bool,
    pub username: String,
    pub domain: String,
    pub password: Option<Secret>,
    pub view_only: bool,
    pub clipboard: bool,
    pub audio: bool,
    /// Resolution to ask for.
    pub width: u16,
    pub height: u16,
}

/// Connects over a stream already open and returns once the remote computer accepted the login. An
/// unknown certificate, or a password that is missing, goes to the user through the delegate.
pub async fn open(
    stream: BoxStream,
    target: DesktopTarget,
    delegate: Arc<dyn SshDelegate>,
    cancel: &CancellationToken,
) -> Result<(DesktopSession, DesktopReceiver)> {
    let work = async {
        match target.protocol {
            DesktopProtocol::Vnc => vnc::open(stream, target, delegate).await,
            DesktopProtocol::Rdp => rdp::open(stream, target, delegate).await,
        }
    };
    tokio::select! {
        r = work => r,
        () = cancel.cancelled() => Err(Error::cancelled()),
    }
}
