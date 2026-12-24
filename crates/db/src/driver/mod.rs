//! Contrato interno dos bancos SQL. A camada de sessão só conhece estas traits; um banco que não
//! fala SQL implementa diretamente a trait pública `DbSession`.
pub(crate) mod mysql;
pub(crate) mod postgres;
pub(crate) mod sqlite;

use crate::dialect::Class;
use crate::error::{DbResult, Fail};
use crate::lexer::Flavor;
use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use hostdeck_core::db::{CompletionTable, DbNode, DbNodeKind, DbTarget, ResultColumn, Row};
use hostdeck_core::model::{DbDriver, TlsMode};
use hostdeck_core::{Error, ErrorCode};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub(crate) enum Item {
    /// Primeira linha de um conjunto de resultados, com o cabeçalho.
    First(Vec<ResultColumn>, Row),
    Row(Row),
    /// Fim de um conjunto (ou de uma instrução sem linhas), com as linhas afetadas.
    Done(u64),
}

pub(crate) type ItemStream<'a> = BoxStream<'a, DbResult<Item>>;

#[async_trait]
pub(crate) trait Conn: Send {
    /// Executa uma instrução em streaming. `pure` indica um SELECT sem efeitos, que pode ser
    /// preparado antes para escolher o protocolo que preserva os valores.
    fn stream<'a>(&'a mut self, sql: &str, pure: bool) -> ItemStream<'a>;
    /// Cabeçalho de um resultado sem linhas; vazio se a instrução não devolve colunas.
    async fn describe(&mut self, sql: &str) -> DbResult<Vec<ResultColumn>>;
    async fn ping(&mut self) -> DbResult<()>;
    async fn close(self: Box<Self>);
}

/// Como interromper o que a conexão está executando.
#[derive(Debug, Clone)]
pub(crate) enum Interrupt {
    /// SQL a executar em outra conexão.
    Sql(String),
    /// Bandeira lida pelo progress handler do SQLite.
    Flag(Arc<AtomicBool>),
}

pub(crate) struct Opened {
    pub conn: Box<dyn Conn>,
    pub interrupt: Interrupt,
}

#[derive(Debug, Clone)]
pub(crate) struct ColumnInfo {
    pub name: String,
    pub class: Class,
}

#[derive(Debug, Clone)]
pub(crate) struct TableInfo {
    pub schema: Option<String>,
    pub name: String,
    pub columns: Vec<ColumnInfo>,
    /// Chave primária ou única não nula; vazio se não houver.
    pub key: Vec<String>,
    /// Falso em engines sem rollback (MyISAM).
    pub transactional: bool,
}

/// Listagens da árvore. Cada consulta devolve `(nome, detalhe)`.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Listing {
    Schemas,
    Tables,
    Views,
    Routines,
    Columns,
    Indexes,
    Keys,
}

pub(crate) struct ExplainPlan {
    pub sql: String,
    /// Executa a instrução: precisa de transação desfeita.
    pub executes: bool,
}

#[async_trait]
pub(crate) trait Driver: Send + Sync {
    fn kind(&self) -> DbDriver;
    async fn connect(&self) -> DbResult<Opened>;
    /// Opções da sessão que mudam o léxico; relidas quando o usuário mexe nelas.
    async fn flavor(&self, conn: &mut dyn Conn) -> DbResult<Flavor>;
    async fn version(&self, conn: &mut dyn Conn) -> DbResult<String>;
    /// Reafirma o modo somente leitura antes de cada instrução.
    fn read_only_guard(&self, in_transaction: bool) -> &'static [&'static str];
    fn listing_sql(&self, what: Listing, schema: &str, table: &str) -> Option<String>;
    /// Linhas `(esquema, tabela, coluna)`, ordenadas.
    fn completion_sql(&self) -> &'static str;
    async fn ddl(&self, conn: &mut dyn Conn, schema: Option<&str>, name: &str) -> DbResult<String>;
    async fn table_info(
        &self,
        conn: &mut dyn Conn,
        table: &[String],
    ) -> DbResult<Option<TableInfo>>;
    fn explain(
        &self,
        sql: &str,
        analyze: bool,
        pure: bool,
        version: &str,
    ) -> Result<ExplainPlan, Error>;
    /// Nomes de tipos que o protocolo só identifica por número.
    async fn resolve_types(
        &self,
        _conn: &mut dyn Conn,
        _columns: &mut [ResultColumn],
    ) -> DbResult<()> {
        Ok(())
    }
}

pub(crate) fn driver_for(target: DbTarget) -> Arc<dyn Driver> {
    match target.driver {
        DbDriver::Mysql => Arc::new(mysql::Mysql(target)),
        DbDriver::Postgres => Arc::new(postgres::Postgres(target)),
        DbDriver::Sqlite => Arc::new(sqlite::Sqlite(target)),
    }
}

/// Lê um resultado pequeno (catálogo) por inteiro.
pub(crate) async fn rows(conn: &mut dyn Conn, sql: &str) -> DbResult<Vec<Row>> {
    let mut out = Vec::new();
    let mut stream = conn.stream(sql, false);
    let mut failure = None;
    while let Some(item) = stream.next().await {
        match item {
            Ok(Item::First(_, r) | Item::Row(r)) => out.push(r),
            Ok(Item::Done(_)) => {}
            Err(f) => failure = Some(f),
        }
    }
    failure.map_or(Ok(out), Err)
}

pub(crate) async fn exec(conn: &mut dyn Conn, sql: &str) -> DbResult<u64> {
    let mut affected = 0;
    let mut stream = conn.stream(sql, false);
    let mut failure = None;
    while let Some(item) = stream.next().await {
        match item {
            Ok(Item::Done(n)) => affected += n,
            Ok(_) => {}
            Err(f) => failure = Some(f),
        }
    }
    failure.map_or(Ok(affected), Err)
}

pub(crate) fn cell(row: &Row, i: usize) -> &str {
    row.get(i).and_then(|c| c.as_deref()).unwrap_or("")
}

pub(crate) async fn scalar(conn: &mut dyn Conn, sql: &str) -> DbResult<String> {
    Ok(rows(conn, sql)
        .await?
        .first()
        .map_or(String::new(), |r| cell(r, 0).to_owned()))
}

/// Monta `TableInfo` a partir das linhas `T`, `C` e `K` que MySQL e Postgres devolvem juntas.
pub(crate) fn table_from_rows(rows: &[Row], driver: DbDriver) -> Option<TableInfo> {
    let of = |tag: &'static str| rows.iter().filter(move |r| cell(r, 0) == tag);
    let table = of("T").next()?;
    let position = |r: &&Row| cell(r, 5).parse::<u32>().unwrap_or(0);
    let mut columns: Vec<&Row> = of("C").collect();
    columns.sort_by_key(position);
    // K: (índice, coluna, não nula, primária, posição)
    let mut names: Vec<(bool, &str)> = of("K").map(|r| (cell(r, 4) != "1", cell(r, 1))).collect();
    names.sort_unstable();
    names.dedup();
    let key = names
        .into_iter()
        .find_map(|(_, index)| {
            let mut parts: Vec<&Row> = of("K").filter(|r| cell(r, 1) == index).collect();
            parts.sort_by_key(position);
            parts
                .iter()
                .all(|r| cell(r, 3) == "1" && !cell(r, 2).is_empty())
                .then(|| parts.iter().map(|r| cell(r, 2).to_owned()).collect())
        })
        .unwrap_or_default();
    Some(TableInfo {
        schema: Some(cell(table, 1).to_owned()),
        name: cell(table, 2).to_owned(),
        columns: columns
            .iter()
            .map(|r| ColumnInfo {
                name: cell(r, 1).to_owned(),
                class: crate::dialect::class_of(cell(r, 2), driver),
            })
            .collect(),
        key,
        transactional: cell(table, 3) == "1",
    })
}

const FOLDERS: [(&str, DbNodeKind, Listing); 6] = [
    ("tables", DbNodeKind::TableFolder, Listing::Tables),
    ("views", DbNodeKind::ViewFolder, Listing::Views),
    ("routines", DbNodeKind::RoutineFolder, Listing::Routines),
    ("columns", DbNodeKind::ColumnFolder, Listing::Columns),
    ("indexes", DbNodeKind::IndexFolder, Listing::Indexes),
    ("keys", DbNodeKind::KeyFolder, Listing::Keys),
];

/// Filhos de um nó: `[esquema, pasta, objeto, pasta]`.
pub(crate) async fn children(
    driver: &dyn Driver,
    conn: &mut dyn Conn,
    path: &[String],
) -> DbResult<Vec<DbNode>> {
    let child = |name: &str| {
        path.iter()
            .cloned()
            .chain([name.to_owned()])
            .collect::<Vec<_>>()
    };
    let folders = |keys: &[&str]| -> Vec<DbNode> {
        FOLDERS
            .iter()
            .filter(|(k, _, _)| keys.contains(k))
            .map(|(k, kind, _)| DbNode {
                path: child(k),
                name: (*k).to_owned(),
                kind: *kind,
                detail: None,
                has_children: true,
            })
            .collect()
    };
    let unknown = || Fail::from(Error::invalid("unknown tree path"));
    let parts: Vec<&str> = path.iter().map(String::as_str).collect();
    let folder = |k: &str| FOLDERS.iter().find(|f| f.0 == k).ok_or_else(unknown);
    let (schema, table, listing, kind, deep) = match parts.as_slice() {
        [] => {
            let kind = if driver.kind() == DbDriver::Postgres {
                DbNodeKind::Schema
            } else {
                DbNodeKind::Database
            };
            ("", "", Listing::Schemas, kind, true)
        }
        [_] if driver.kind() == DbDriver::Sqlite => return Ok(folders(&["tables", "views"])),
        [_] => return Ok(folders(&["tables", "views", "routines"])),
        [schema, f] => match folder(f)?.2 {
            l @ Listing::Tables => (*schema, "", l, DbNodeKind::Table, true),
            l @ Listing::Views => (*schema, "", l, DbNodeKind::View, true),
            l @ Listing::Routines => (*schema, "", l, DbNodeKind::Routine, false),
            _ => return Err(unknown()),
        },
        [_, "tables", _] => return Ok(folders(&["columns", "indexes", "keys"])),
        [_, "views", _] => return Ok(folders(&["columns"])),
        [schema, "tables" | "views", table, f] => match folder(f)?.2 {
            l @ Listing::Columns => (*schema, *table, l, DbNodeKind::Column, false),
            l @ Listing::Indexes => (*schema, *table, l, DbNodeKind::Index, false),
            l @ Listing::Keys => (*schema, *table, l, DbNodeKind::Key, false),
            _ => return Err(unknown()),
        },
        _ => return Err(unknown()),
    };
    let Some(sql) = driver.listing_sql(listing, schema, table) else {
        return Ok(Vec::new());
    };
    Ok(rows(conn, &sql)
        .await?
        .iter()
        .map(|r| DbNode {
            path: child(cell(r, 0)),
            name: cell(r, 0).to_owned(),
            kind,
            detail: r.get(1).cloned().flatten().filter(|d| !d.is_empty()),
            has_children: deep,
        })
        .collect())
}

pub(crate) async fn completion(
    driver: &dyn Driver,
    conn: &mut dyn Conn,
) -> DbResult<Vec<CompletionTable>> {
    let mut out: Vec<CompletionTable> = Vec::new();
    for r in rows(conn, driver.completion_sql()).await? {
        let schema = r.first().cloned().flatten();
        let name = cell(&r, 1);
        if out
            .last()
            .is_none_or(|t| t.name != name || t.schema != schema)
        {
            out.push(CompletionTable {
                schema,
                name: name.to_owned(),
                columns: Vec::new(),
            });
        }
        if let (Some(t), Some(Some(c))) = (out.last_mut(), r.get(2)) {
            t.columns.push(c.clone());
        }
    }
    Ok(out)
}

/// Texto do servidor; bytes que não são UTF-8 aparecem em hexadecimal em vez de derrubar a query.
pub(crate) fn text(bytes: &[u8]) -> String {
    std::str::from_utf8(bytes).map_or_else(|_| crate::dialect::hex(bytes), str::to_owned)
}

/// Confere a configuração de TLS e devolve o nome a verificar no certificado.
pub(crate) fn tls_name(target: &DbTarget) -> Result<&str, Error> {
    let name = target
        .server_name
        .as_deref()
        .filter(|n| !n.is_empty())
        .unwrap_or(&target.address);
    if target.tls == TlsMode::VerifyCa && target.ca_cert_path.is_none() {
        // Sem CA própria, qualquer certificado público seria aceito para qualquer nome.
        return Err(Error::invalid(
            "TLS mode \"verify CA\" needs a CA certificate file; use \"verify full\" for certificates from a public CA",
        ));
    }
    if let Some(ca) = &target.ca_cert_path
        && matches!(target.tls, TlsMode::VerifyCa | TlsMode::VerifyFull)
        && !std::path::Path::new(ca).is_file()
    {
        return Err(Error::new(
            ErrorCode::NotFound,
            format!("CA certificate not found: {ca}"),
        ));
    }
    // Só no modo completo o nome é verificado; nos demais um nome que não cabe no SNI não pode
    // impedir a conexão.
    let valid = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b".-_:".contains(&b));
    if target.tls != TlsMode::VerifyFull && !valid {
        return Ok(&target.address);
    }
    Ok(name)
}
