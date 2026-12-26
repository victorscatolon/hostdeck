//! MCP server for AI agents: the protocol, its two ways in (standard input of a small process and
//! HTTP on this computer), the definitions of the tools and what does not need the app to run.
//!
//! What the tools do, and what each agent may reach, is in `src-tauri/src/mcp`.
mod bridge;
mod endpoint;
mod protocol;
pub mod readonly;
mod server;
pub mod shell;
pub mod tools;

pub use bridge::bridge_main;
pub use endpoint::{Endpoint, FILE};
pub use protocol::{Agent, Answer, Tools};
pub use server::{Server, Tokens, new_token};

/// First argument that makes the executable the standard input and output of the server. Must be
/// checked before anything else in `main`, single instance included.
pub const ARGUMENT: &str = "--mcp";
