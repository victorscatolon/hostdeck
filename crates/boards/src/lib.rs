//! Boards of other tools: reads, creates and moves cards. One contract, one connector per tool.
pub mod adf;
pub mod provider;
pub mod workflow;

pub use provider::{BoardProvider, capabilities};
