//! Boards of other tools: reads, creates and moves cards. One contract, one connector per tool.
pub mod adf;
pub mod connectors;
pub mod provider;
pub mod workflow;

pub use provider::{AccountConfig, BoardProvider, capabilities, connect};
