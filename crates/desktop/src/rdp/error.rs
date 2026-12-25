//! What the libraries report, in words the user can act on.
use hostdeck_core::{Error, ErrorCode};
use ironrdp::connector::sspi::credssp::NStatusCode;
use ironrdp::connector::{ConnectorError, ConnectorErrorKind, sspi};
use ironrdp::pdu::nego::FailureCode;
use ironrdp::pdu::rdp::server_error_info::{
    ErrorInfo, ProtocolIndependentCode, ProtocolIndependentLicensingCode,
};
use std::error::Error as StdError;
use std::io;

pub fn network(message: impl Into<String>) -> Error {
    Error::new(ErrorCode::Network, message)
}

pub fn timeout() -> Error {
    Error::new(
        ErrorCode::Timeout,
        "the server took too long to answer the remote desktop connection",
    )
}

/// The whole chain of causes; none of the libraries puts credentials in it.
pub fn chain(e: &(dyn StdError + 'static)) -> String {
    let mut text = e.to_string();
    let mut next = e.source();
    while let Some(e) = next {
        text = format!("{text}: {e}");
        next = e.source();
    }
    text
}

fn io_cause<'a>(e: &'a (dyn StdError + 'static)) -> Option<&'a io::Error> {
    let mut next = Some(e);
    while let Some(e) = next {
        if let Some(io) = e.downcast_ref::<io::Error>() {
            return Some(io);
        }
        next = e.source();
    }
    None
}

pub fn from_io(e: &io::Error) -> Error {
    match e.kind() {
        io::ErrorKind::UnexpectedEof
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::BrokenPipe => {
            network("the server closed the connection").with_detail(e.to_string())
        }
        _ => network(format!("connection lost: {e}")),
    }
}

/// `login` while the user name and the password are being checked by NLA.
pub fn connector(e: &ConnectorError, login: bool) -> Error {
    let detail = chain(e);
    let denied = |message: &str| Error::new(ErrorCode::PermissionDenied, message);
    let unsupported = |message: &str| Error::new(ErrorCode::Unsupported, message);
    let error = match e.kind() {
        ConnectorErrorKind::Credssp(e) => credssp(e),
        ConnectorErrorKind::AccessDenied => {
            denied("the server does not let this user log in remotely")
        }
        ConnectorErrorKind::Negotiation(failure) => match failure.code() {
            FailureCode::HYBRID_REQUIRED_BY_SERVER => Error::new(
                ErrorCode::AuthFailed,
                "the server requires Network Level Authentication: fill in the user name",
            ),
            FailureCode::SSL_NOT_ALLOWED_BY_SERVER => {
                unsupported("the server only offers the old RDP security, which is not safe")
            }
            FailureCode::SSL_CERT_NOT_ON_SERVER => {
                unsupported("the server has no certificate for a secure connection")
            }
            FailureCode::ENTRA_AUTH_REQUIRED_BY_SERVER => unsupported(
                "the server requires a Microsoft Entra ID login, which is not supported",
            ),
            FailureCode::SSL_WITH_USER_AUTH_REQUIRED_BY_SERVER => {
                unsupported("the server requires a client certificate, which is not supported")
            }
            _ => unsupported("the server refused the security of the connection"),
        },
        _ => match io_cause(e) {
            // Some servers simply hang up on a wrong password.
            Some(_) if login => Error::new(
                ErrorCode::AuthFailed,
                "the server closed the connection during the login: check the user name and the password",
            ),
            Some(io) => from_io(io),
            None => network("the remote desktop connection failed"),
        },
    };
    error.with_detail(detail)
}

fn credssp(e: &sspi::Error) -> Error {
    let auth = |message: &str| Error::new(ErrorCode::AuthFailed, message);
    let denied = |message: &str| Error::new(ErrorCode::PermissionDenied, message);
    match e.nstatus {
        Some(
            NStatusCode::LOGON_FAILURE | NStatusCode::WRONG_PASSWORD | NStatusCode::NO_SUCH_USER,
        ) => auth("wrong user name or password"),
        Some(NStatusCode::ACCOUNT_RESTRICTION) => denied(
            "the account may not log in remotely; accounts without a password usually may not",
        ),
        Some(NStatusCode::INVALID_LOGON_HOURS) => denied("the account may not log in at this time"),
        Some(NStatusCode::INVALID_WORKSTATION) => {
            denied("the account may not log in from this computer")
        }
        Some(NStatusCode::PASSWORD_EXPIRED | NStatusCode::PASSWORD_MUST_CHANGE) => {
            auth("the password has expired: change it on the server and try again")
        }
        Some(NStatusCode::ACCOUNT_DISABLED) => denied("the account is disabled"),
        Some(NStatusCode::ACCOUNT_LOCKED_OUT) => {
            denied("the account is locked after too many attempts")
        }
        Some(NStatusCode::LOGON_TYPE_NOT_GRANTED) => {
            denied("the server does not let this user log in remotely")
        }
        _ if e.error_type == sspi::ErrorKind::LogonDenied => auth("wrong user name or password"),
        _ => auth("the login was refused by the server"),
    }
}

/// Why the server ended the session. `None` when that is what the user wanted.
pub fn server(info: ErrorInfo) -> Option<Error> {
    use ProtocolIndependentCode as Code;
    let (code, message) = match info {
        ErrorInfo::ProtocolIndependentCode(
            Code::None
            | Code::LogoffByUser
            | Code::RpcInitiatedDisconnectByuser
            | Code::RpcInitiatedLogoff,
        ) => return None,
        ErrorInfo::ProtocolIndependentCode(code) => match code {
            Code::RpcInitiatedDisconnect => (
                ErrorCode::Network,
                "an administrator disconnected the session",
            ),
            Code::IdleTimeout => (
                ErrorCode::Network,
                "the session was idle for too long and the server ended it",
            ),
            Code::LogonTimeout => (
                ErrorCode::Network,
                "the session reached its time limit and the server ended it",
            ),
            Code::DisconnectedByOtherconnection => (
                ErrorCode::Network,
                "another connection took over the session",
            ),
            Code::ServerDeniedConnection | Code::ServerInsufficientPrivileges => (
                ErrorCode::PermissionDenied,
                "the server does not let this user log in remotely",
            ),
            Code::ServerFreshCredentialsRequired => (
                ErrorCode::AuthFailed,
                "the server asked for the user name and the password again",
            ),
            Code::ServerShutdown => (ErrorCode::Network, "the server is shutting down"),
            Code::ServerReboot => (ErrorCode::Network, "the server is restarting"),
            _ => (ErrorCode::Network, "the server ended the session"),
        },
        ErrorInfo::ProtocolIndependentLicensingCode(
            ProtocolIndependentLicensingCode::NoLicense
            | ProtocolIndependentLicensingCode::NoLicenseServer
            | ProtocolIndependentLicensingCode::NoRemoteConnections,
        ) => (
            ErrorCode::PermissionDenied,
            "the server has no remote desktop licence available",
        ),
        _ => (ErrorCode::Network, "the server ended the session"),
    };
    Some(Error::new(code, message).with_detail(info.description()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironrdp::connector::{ConnectorErrorExt, NegotiationFailure};

    fn nla(status: NStatusCode) -> ErrorCode {
        let e = sspi::Error::new_with_nstatus(sspi::ErrorKind::LogonDenied, "x", status);
        let e = ConnectorError::new("CredSSP", ConnectorErrorKind::Credssp(e));
        connector(&e, true).code
    }

    #[test]
    fn nla_tells_a_wrong_password_from_a_blocked_account() {
        assert_eq!(nla(NStatusCode::LOGON_FAILURE), ErrorCode::AuthFailed);
        assert_eq!(nla(NStatusCode::PASSWORD_EXPIRED), ErrorCode::AuthFailed);
        assert_eq!(
            nla(NStatusCode::ACCOUNT_RESTRICTION),
            ErrorCode::PermissionDenied
        );
        assert_eq!(
            nla(NStatusCode::ACCOUNT_LOCKED_OUT),
            ErrorCode::PermissionDenied
        );
    }

    #[test]
    fn negotiation_failures_say_what_to_do() {
        let refuse = |code: FailureCode| {
            let kind = ConnectorErrorKind::Negotiation(NegotiationFailure::from(code));
            connector(&ConnectorError::new("negotiation", kind), false)
        };
        assert_eq!(
            refuse(FailureCode::HYBRID_REQUIRED_BY_SERVER).code,
            ErrorCode::AuthFailed
        );
        let old = refuse(FailureCode::SSL_NOT_ALLOWED_BY_SERVER);
        assert_eq!(old.code, ErrorCode::Unsupported);
        assert!(old.message.contains("not safe"), "{}", old.message);
    }

    #[test]
    fn a_dropped_connection_only_blames_the_password_during_the_login() {
        let eof = || io::Error::new(io::ErrorKind::UnexpectedEof, "eof");
        let e = ConnectorError::custom("read", eof());
        assert_eq!(connector(&e, true).code, ErrorCode::AuthFailed);
        assert_eq!(connector(&e, false).code, ErrorCode::Network);
    }

    #[test]
    fn logging_off_is_not_an_error() {
        let end = |code| server(ErrorInfo::ProtocolIndependentCode(code));
        assert_eq!(end(ProtocolIndependentCode::LogoffByUser), None);
        let taken = end(ProtocolIndependentCode::DisconnectedByOtherconnection).unwrap();
        assert!(taken.message.contains("another connection"));
        let denied = end(ProtocolIndependentCode::ServerDeniedConnection).unwrap();
        assert_eq!(denied.code, ErrorCode::PermissionDenied);
    }
}
