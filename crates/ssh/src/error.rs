use hostdeck_core::{Error, ErrorCode};
use russh::ChannelOpenFailure;

pub(crate) fn connection_lost() -> Error {
    Error::new(ErrorCode::Network, "SSH connection lost")
}

pub(crate) fn timeout(what: &str) -> Error {
    Error::new(ErrorCode::Timeout, format!("timed out: {what}"))
}

pub(crate) fn from_russh(e: russh::Error) -> Error {
    use russh::Error as R;
    match e {
        R::IO(e) => e.into(),
        R::SendError | R::Disconnect | R::HUP | R::RecvError => connection_lost(),
        R::KeepaliveTimeout => {
            Error::new(ErrorCode::Network, "server stopped answering keepalives")
        }
        R::ConnectionTimeout | R::InactivityTimeout | R::Elapsed(_) => timeout("SSH connection"),
        R::ChannelOpenFailure(ChannelOpenFailure::ConnectFailed) => Error::new(
            ErrorCode::Network,
            "the server could not reach the requested address",
        ),
        R::ChannelOpenFailure(ChannelOpenFailure::AdministrativelyProhibited) => Error::new(
            ErrorCode::PermissionDenied,
            "the server does not allow this channel",
        ),
        R::RequestDenied => {
            Error::new(ErrorCode::PermissionDenied, "the server denied the request")
        }
        R::NoCommonAlgo { kind, theirs, .. } => Error::new(
            ErrorCode::Unsupported,
            format!("no {kind:?} algorithm in common with the server"),
        )
        .with_detail(format!("server offers: {}", theirs.join(", "))),
        e => Error::new(ErrorCode::Network, format!("SSH protocol error: {e}")),
    }
}

/// Error of the russh handler: preserves the core error that caused the refusal.
#[derive(Debug)]
pub(crate) enum HandlerError {
    App(Error),
    Ssh(russh::Error),
}

impl From<russh::Error> for HandlerError {
    fn from(e: russh::Error) -> Self {
        Self::Ssh(e)
    }
}

impl From<HandlerError> for Error {
    fn from(e: HandlerError) -> Self {
        match e {
            HandlerError::App(e) => e,
            HandlerError::Ssh(e) => from_russh(e),
        }
    }
}
