//! Docker and Podman through the API of Docker, which both speak. No UI dependency.
mod api;
mod client;
mod compose;
mod detect;
mod dial;
mod engine;
mod logs;
mod process;
#[cfg(test)]
mod tests;
mod watch;
mod wire;

pub use detect::{Distro, Found, detect_local, detect_remote, detect_wsl, wsl_distros};
pub use dial::{Dial, LocalDial, RemoteDial, StdioDial};
pub use engine::Engine;
