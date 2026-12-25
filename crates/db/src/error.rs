//! Translation of `sqlx` errors into the core error. The other drivers translate their own.
use hostdeck_core::{Error, ErrorCode};
use sqlx::mysql::MySqlDatabaseError;
use sqlx::postgres::{PgDatabaseError, PgErrorPosition};

/// Failure of a statement and what it says about the connection.
#[derive(Debug)]
pub(crate) struct Fail {
    pub error: Error,
    /// The connection is no longer usable.
    pub lost: bool,
    /// The server interrupted on request (KILL QUERY, pg_cancel_backend, progress handler).
    pub interrupted: bool,
}

pub(crate) type DbResult<T> = std::result::Result<T, Fail>;

impl From<Error> for Fail {
    fn from(error: Error) -> Self {
        Self {
            error,
            lost: false,
            interrupted: false,
        }
    }
}
impl From<Fail> for Error {
    fn from(f: Fail) -> Self {
        f.error
    }
}

impl Fail {
    pub fn lost(cause: impl std::fmt::Display) -> Self {
        Self {
            error: Error::new(
                ErrorCode::Network,
                format!("the connection to the database was lost: {cause}"),
            ),
            lost: true,
            interrupted: false,
        }
    }
    /// Stopped on request, with the connection still good.
    pub fn interrupted() -> Self {
        Self {
            error: Error::cancelled(),
            lost: false,
            interrupted: true,
        }
    }
    pub fn sqlstate(&self) -> &str {
        self.error.detail.as_deref().unwrap_or("")
    }
}

impl From<sqlx::Error> for Fail {
    fn from(e: sqlx::Error) -> Self {
        let plain = |code, message: String| Self {
            error: Error::new(code, message),
            lost: false,
            interrupted: false,
        };
        match e {
            sqlx::Error::Database(db) => {
                let code = db.code().map(|c| c.into_owned()).unwrap_or_default();
                if let Some(my) = db.try_downcast_ref::<MySqlDatabaseError>() {
                    let number = my.number();
                    let kind = match number {
                        1044 | 1142 | 1143 | 1227 | 1370 => ErrorCode::PermissionDenied,
                        1045 | 1698 | 1251 => ErrorCode::AuthFailed,
                        1317 | 1969 | 3024 => ErrorCode::Cancelled,
                        1205 => ErrorCode::Timeout,
                        1290 | 1792 => ErrorCode::ReadOnly,
                        _ => ErrorCode::Database,
                    };
                    let lost = matches!(number, 1053 | 1077 | 1079 | 1927 | 2006 | 2013 | 4031);
                    let mut f = if lost {
                        Self::lost(my.message())
                    } else {
                        plain(kind, my.message().to_owned())
                    };
                    f.error = f.error.with_detail(format!("{number} ({code})"));
                    // 3024 is the server's own time limit, not a request of ours.
                    f.interrupted = number == 1317;
                    return f;
                }
                if let Some(pg) = db.try_downcast_ref::<PgDatabaseError>() {
                    let kind = match code.as_str() {
                        "28000" | "28P01" => ErrorCode::AuthFailed,
                        "42501" => ErrorCode::PermissionDenied,
                        "57014" => ErrorCode::Cancelled,
                        "55P03" => ErrorCode::Timeout,
                        "25006" => ErrorCode::ReadOnly,
                        _ => ErrorCode::Database,
                    };
                    let mut message = pg.message().to_owned();
                    for extra in [pg.detail(), pg.hint()].into_iter().flatten() {
                        message.push('\n');
                        message.push_str(extra);
                    }
                    if let Some(PgErrorPosition::Original(at)) = pg.position() {
                        message.push_str(&format!("\n(at character {at})"));
                    }
                    let lost = matches!(
                        code.as_str(),
                        "57P01" | "57P02" | "57P03" | "57P05" | "25P03"
                    ) || code.starts_with("08");
                    let mut f = if lost {
                        Self::lost(message)
                    } else {
                        plain(kind, message)
                    };
                    f.error = f.error.with_detail(code.clone());
                    f.interrupted = code == "57014";
                    return f;
                }
                // SQLite: the code is the extended result; the low byte is the primary one.
                let primary = code.parse::<i32>().unwrap_or(0) & 0xff;
                let kind = match primary {
                    8 => ErrorCode::ReadOnly,
                    9 => ErrorCode::Cancelled,
                    5 | 6 => ErrorCode::Timeout,
                    3 | 23 => ErrorCode::PermissionDenied,
                    11 | 26 => ErrorCode::Corrupted,
                    _ => ErrorCode::Database,
                };
                let mut f = plain(kind, db.message().to_owned());
                f.error = f.error.with_detail(code);
                f.interrupted = primary == 9;
                f
            }
            sqlx::Error::Io(e) => Self::lost(e),
            // After a protocol error the byte stream can no longer be trusted.
            sqlx::Error::Protocol(m) => Self::lost(m),
            sqlx::Error::WorkerCrashed => Self::lost("database worker stopped"),
            sqlx::Error::Tls(e) => plain(ErrorCode::Network, format!("TLS: {e}")),
            other => plain(ErrorCode::Database, other.to_string()),
        }
    }
}
