//! Reads metrics, logs, errors and traces from other tools and from the hosts. Never writes to them.
pub mod agent;
pub mod cli;
pub mod connectors;
pub mod database;
pub mod engine;
pub mod host;
pub mod remote;
pub mod source;
pub mod transfer;

pub use engine::Engine;
pub use hostdeck_client as http;
pub use source::{SourceConfig, TelemetrySource, capabilities, connect};

#[cfg(test)]
pub(crate) mod testing;
