use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Stable code: the UI translates it and suggests the action based on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ErrorCode {
    VaultLocked,
    VaultExists,
    VaultMissing,
    WrongPassword,
    Corrupted,
    NotFound,
    InvalidInput,
    Conflict,
    Cancelled,
    Timeout,
    /// The service asked to wait; `detail` has the seconds.
    RateLimited,
    Network,
    AuthFailed,
    HostKeyUnknown,
    HostKeyChanged,
    PermissionDenied,
    AlreadyExists,
    RemoteChanged,
    ReadOnly,
    ConfirmationRequired,
    Database,
    Unsupported,
    NewerFormat,
    Io,
    Internal,
}

/// `message` is diagnostic (no secrets); `detail` carries context such as the SQLSTATE.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error, TS)]
#[error("{message}")]
#[ts(export, rename = "AppError")]
pub struct Error {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default)]
    pub detail: Option<String>,
}

impl Error {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            detail: None,
        }
    }
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
    pub fn not_found(what: impl std::fmt::Display) -> Self {
        Self::new(ErrorCode::NotFound, format!("not found: {what}"))
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidInput, message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }
    pub fn cancelled() -> Self {
        Self::new(ErrorCode::Cancelled, "operation cancelled")
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        use std::io::ErrorKind as K;
        let code = match e.kind() {
            K::NotFound => ErrorCode::NotFound,
            K::PermissionDenied => ErrorCode::PermissionDenied,
            K::AlreadyExists => ErrorCode::AlreadyExists,
            K::TimedOut => ErrorCode::Timeout,
            K::ConnectionRefused
            | K::ConnectionReset
            | K::ConnectionAborted
            | K::NotConnected
            | K::BrokenPipe
            | K::HostUnreachable
            | K::NetworkUnreachable => ErrorCode::Network,
            _ => ErrorCode::Io,
        };
        Self::new(code, e.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        // The serde message may quote the value read; only the position is safe.
        Self::new(
            ErrorCode::Corrupted,
            format!("invalid JSON at {}:{}", e.line(), e.column()),
        )
    }
}
