//! Conversations: WebSocket and gRPC. Each function runs until the end and always finishes with
//! `Closed` or `Failed`.
mod grpc;
mod reflection;
mod schema;
mod websocket;

pub use grpc::{GrpcCall, grpc, grpc_services};
pub use websocket::websocket;

use portopus_core::api::{ApiDirection, ApiFailure, ApiPhase, ApiStreamEvent, ApiStreamMessage};
use portopus_core::{Error, ErrorCode};

/// Largest message accepted.
const MAX_MESSAGE: usize = 64 << 20;

/// What the user does in an open conversation. Dropping the sender is the same as `Close`.
#[derive(Debug)]
pub enum Outgoing {
    /// JSON in gRPC.
    Text(String),
    Binary(Vec<u8>),
    /// Nothing else to send; what the server says still arrives. Only in gRPC.
    Finish,
    Close,
}

/// Must not block.
pub type Events<'a> = &'a (dyn Fn(ApiStreamEvent) + Send + Sync);

fn message(direction: ApiDirection, data: String, binary: bool, size: usize) -> ApiStreamEvent {
    ApiStreamEvent::Message {
        message: ApiStreamMessage {
            direction,
            at: crate::now(),
            data,
            binary,
            size: size as u64,
        },
    }
}

fn closed(code: u32, reason: impl Into<String>) -> ApiStreamEvent {
    ApiStreamEvent::Closed {
        code,
        reason: reason.into(),
        headers: Vec::new(),
    }
}

fn failure(phase: ApiPhase, code: ErrorCode, text: impl Into<String>) -> ApiFailure {
    ApiFailure {
        phase,
        error: Some(Error::new(code, text)),
        ..ApiFailure::default()
    }
}
