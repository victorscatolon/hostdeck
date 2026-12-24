use crate::Secret;
use crate::model::{DbDriver, TlsMode};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Destino já resolvido; com túnel, `address`/`port` apontam para o listener local.
#[derive(Debug, Clone)]
pub struct DbTarget {
    pub connection_id: String,
    pub driver: DbDriver,
    pub address: String,
    pub port: u16,
    /// Nome real do servidor, para o TLS quando há túnel.
    pub server_name: Option<String>,
    pub username: String,
    pub password: Option<Secret>,
    pub database: Option<String>,
    pub file_path: Option<String>,
    pub tls: TlsMode,
    pub ca_cert_path: Option<String>,
    pub read_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DbNodeKind {
    Database,
    Schema,
    TableFolder,
    ViewFolder,
    RoutineFolder,
    Table,
    View,
    ColumnFolder,
    IndexFolder,
    KeyFolder,
    Column,
    Index,
    Key,
    Routine,
}

/// `path` identifica o nó de forma opaca; a interface o devolve para pedir os filhos.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DbNode {
    pub path: Vec<String>,
    pub name: String,
    pub kind: DbNodeKind,
    /// Tipo da coluna, colunas do índice, referência da chave etc.
    pub detail: Option<String>,
    pub has_children: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TableRef {
    pub schema: Option<String>,
    pub name: String,
}

/// Esquema resumido para o autocomplete.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompletionTable {
    pub schema: Option<String>,
    pub name: String,
    pub columns: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CellKind {
    Text,
    Integer,
    Decimal,
    Float,
    Boolean,
    DateTime,
    Json,
    /// Células em hexadecimal, com prefixo 0x.
    Binary,
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ResultColumn {
    pub name: String,
    pub db_type: String,
    pub kind: CellKind,
}

/// Valores sempre em texto exato (`null` = NULL): BIGINT e DECIMAL nunca viram número JS.
pub type Row = Vec<Option<String>>;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "type")]
#[ts(export)]
pub enum QueryEvent {
    /// Início de cada instrução do script.
    #[serde(rename_all = "camelCase")]
    Statement {
        index: u32,
        sql: String,
    },
    #[serde(rename_all = "camelCase")]
    Columns {
        index: u32,
        columns: Vec<ResultColumn>,
        editable: Option<EditableTable>,
    },
    #[serde(rename_all = "camelCase")]
    Rows {
        index: u32,
        rows: Vec<Row>,
    },
    /// A página encheu; continua com `db_fetch_more`.
    #[serde(rename_all = "camelCase")]
    PageEnd {
        index: u32,
    },
    #[serde(rename_all = "camelCase")]
    StatementDone {
        index: u32,
        rows_affected: u64,
        rows_returned: u64,
        elapsed_ms: u64,
    },
    #[serde(rename_all = "camelCase")]
    Failed {
        index: u32,
        error: crate::Error,
    },
    Finished,
}

/// Presente só quando o resultado vem de uma tabela com chave primária ou única não nula.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EditableTable {
    pub table: TableRef,
    pub key_columns: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CellValue {
    pub column: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "type")]
#[ts(export)]
pub enum RowEdit {
    Update {
        key: Vec<CellValue>,
        changes: Vec<CellValue>,
    },
    Insert {
        values: Vec<CellValue>,
    },
    Delete {
        key: Vec<CellValue>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DangerKind {
    UpdateWithoutWhere,
    DeleteWithoutWhere,
    Drop,
    Truncate,
    /// Não foi possível analisar: tratado como perigoso em produção.
    Unparsed,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Danger {
    pub kind: DangerKind,
    pub statement: String,
    /// Texto que o usuário precisa digitar para confirmar.
    pub confirm: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ExportFormat {
    Csv,
    Json,
    Sql,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CsvImport {
    pub path: String,
    pub table: TableRef,
    pub delimiter: String,
    pub has_header: bool,
    /// Coluna da tabela para cada coluna do CSV; `null` ignora.
    pub mapping: Vec<Option<String>>,
    /// Texto que representa NULL.
    pub null_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CsvPreview {
    pub delimiter: String,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct JobProgress {
    pub done: u64,
    pub total: Option<u64>,
    /// "rows" | "bytes"
    pub unit: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct QueryHistoryItem {
    pub id: String,
    pub connection_id: String,
    pub sql: String,
    pub executed_at: u64,
    pub elapsed_ms: u64,
    pub rows: u64,
    pub error: Option<String>,
}
