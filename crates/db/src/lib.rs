//! Bancos de dados do Hostdeck: sessões, execução em streaming, introspecção, edição, exportação,
//! importação e dump. A camada Tauri usa só o que está reexportado aqui.
mod analyze;
mod csv;
mod dialect;
mod driver;
mod dump;
mod edit;
mod error;
mod export;
mod import;
mod lexer;
mod session;

pub use csv::preview as csv_preview;
pub use dump::{RemoteTools, dump, restore};
pub use session::{DbSession, ExecuteRequest, QueryHandle, open, test_connection};
