//! Sessão de uma aba: uma conexão dedicada ao usuário e outra para introspecção e cancelamento.
use crate::analyze::{Parsed, Projected, SimpleSelect, check_confirmations, inspect};
use crate::driver::{self, Conn, Driver, Interrupt, Item, ItemStream, TableInfo, driver_for};
use crate::error::{DbResult, Fail};
use crate::lexer::{Flavor, Splitter};
use async_trait::async_trait;
use futures::future::BoxFuture;
use futures::{FutureExt, StreamExt};
use hostdeck_core::db::{
    CompletionTable, CsvImport, Danger, DangerKind, DbNode, DbTarget, EditableTable, ExportFormat,
    JobProgress, QueryEvent, ResultColumn, Row, RowEdit, TableRef,
};
use hostdeck_core::model::DbDriver;
use hostdeck_core::{Error, ErrorCode, Result, new_id};
use std::collections::HashMap;
use std::path::Path;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex as AsyncMutex, Notify, OwnedMutexGuard, mpsc};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// Espera pelo servidor depois de pedir a interrupção.
const STOP_TIMEOUT: Duration = Duration::from_secs(30);
const STOP_RETRY: Duration = Duration::from_millis(500);
/// Conexão parada há mais tempo é testada antes do uso.
const IDLE_CHECK: Duration = Duration::from_secs(30);
/// Uma página parada segura locks e snapshot no servidor; no SQLite, bloqueia outros gravadores.
const PAUSE_LIMIT: Duration = Duration::from_secs(600);
const PAUSE_LIMIT_SQLITE: Duration = Duration::from_secs(60);
const BATCH_ROWS: usize = 500;
const BATCH_BYTES: usize = 256 * 1024;
const BATCH_DELAY: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Default)]
pub struct ExecuteRequest {
    pub sql: String,
    /// Linhas por página; 0 desliga a paginação.
    pub page_size: u32,
    /// Textos digitados, na ordem de `DbSession::inspect`.
    pub confirmations: Vec<String>,
    /// Conexão de produção: o que não se consegue analisar também exige confirmação.
    pub production: bool,
}

/// Sessão de banco de uma aba. Não supõe SQL: bancos de outra natureza podem implementá-la.
#[async_trait]
pub trait DbSession: Send + Sync {
    fn driver(&self) -> DbDriver;
    /// Produto e versão do servidor.
    fn server_version(&self) -> &str;
    async fn children(&self, path: &[String]) -> Result<Vec<DbNode>>;
    async fn completion(&self) -> Result<Vec<CompletionTable>>;
    async fn ddl(&self, table: &TableRef) -> Result<String>;
    /// Instruções que exigem confirmação digitada, na ordem em que `execute` as confere.
    fn inspect(&self, sql: &str, production: bool) -> Vec<Danger>;
    /// Começa a executar e devolve logo; o resultado chega por `events`, terminando em `Finished`.
    /// Descartar o receptor cancela a execução.
    async fn execute(
        &self,
        request: ExecuteRequest,
        events: mpsc::Sender<QueryEvent>,
    ) -> Result<Arc<QueryHandle>>;
    async fn explain(&self, sql: &str, analyze: bool, cancel: CancellationToken) -> Result<String>;
    /// O mesmo SQL que `apply_edits` executa.
    async fn preview_edits(&self, table: &TableRef, edits: &[RowEdit]) -> Result<Vec<String>>;
    async fn apply_edits(&self, table: &TableRef, edits: &[RowEdit]) -> Result<u64>;
    /// Devolve as linhas gravadas.
    async fn export(
        &self,
        sql: &str,
        format: ExportFormat,
        path: &Path,
        progress: mpsc::Sender<JobProgress>,
        cancel: CancellationToken,
    ) -> Result<u64>;
    /// Devolve as linhas inseridas.
    async fn import_csv(
        &self,
        options: &CsvImport,
        progress: mpsc::Sender<JobProgress>,
        cancel: CancellationToken,
    ) -> Result<u64>;
    /// Cancela o que estiver em andamento e fecha as conexões.
    async fn close(&self);
}

/// Abre a sessão, já autenticada.
pub async fn open(target: DbTarget) -> Result<Arc<dyn DbSession>> {
    Ok(Arc::new(SqlSession::open(target).await?))
}

/// Conecta, lê a versão do servidor e desconecta.
pub async fn test_connection(target: DbTarget) -> Result<String> {
    let driver = driver_for(target);
    let mut conn = connect(driver.as_ref()).await?.conn;
    let version = driver.version(conn.as_mut()).await?;
    conn.close().await;
    Ok(version)
}

/// Execução em andamento.
#[derive(Debug)]
pub struct QueryHandle {
    id: String,
    cancel: CancellationToken,
    /// Encerra um resultado parado sem tratá-lo como erro.
    release: CancellationToken,
    done: CancellationToken,
    paused: AtomicBool,
    resume: Notify,
}

impl QueryHandle {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn is_finished(&self) -> bool {
        self.done.is_cancelled()
    }

    /// Libera a próxima página depois de um `PageEnd`.
    pub fn fetch_more(&self) -> Result<()> {
        if self.is_finished() {
            return Err(Error::new(
                ErrorCode::Conflict,
                "the result was closed; run the query again",
            ));
        }
        if !self.paused.swap(false, Ordering::AcqRel) {
            return Err(Error::new(
                ErrorCode::Conflict,
                "the query is not waiting for another page",
            ));
        }
        self.resume.notify_one();
        Ok(())
    }

    /// Interrompe no servidor e espera a execução terminar.
    pub async fn cancel(&self) {
        self.cancel.cancel();
        self.done.cancelled().await;
    }
}

pub(crate) struct Main {
    pub conn: Option<Box<dyn Conn>>,
    pub interrupt: Interrupt,
    /// Transação aberta pelo usuário (só o Postgres depende disto).
    pub in_transaction: bool,
    /// Há estado que se perde com a conexão.
    dirty: bool,
    last_used: Instant,
}

impl Main {
    fn new(opened: driver::Opened) -> Self {
        Self {
            conn: Some(opened.conn),
            interrupt: opened.interrupt,
            in_transaction: false,
            dirty: false,
            last_used: Instant::now(),
        }
    }

    /// Descarta a conexão; a próxima operação abre outra.
    pub fn discard(&mut self) {
        self.conn = None;
        self.in_transaction = false;
        self.dirty = false;
    }

    pub fn conn(&mut self) -> DbResult<&mut dyn Conn> {
        match &mut self.conn {
            Some(c) => Ok(c.as_mut()),
            None => Err(Fail::lost("no open connection")),
        }
    }

    pub async fn exec(&mut self, sql: &str) -> DbResult<u64> {
        let r = driver::exec(self.conn()?, sql).await;
        self.note(r)
    }

    pub fn note<T>(&mut self, r: DbResult<T>) -> DbResult<T> {
        if r.as_ref().is_err_and(|f| f.lost) {
            self.discard();
        }
        r
    }
}

type TableKey = (Option<String>, String);

pub(crate) struct Inner {
    pub driver: Arc<dyn Driver>,
    pub read_only: bool,
    pub version: String,
    flavor: RwLock<Flavor>,
    main: Arc<AsyncMutex<Main>>,
    meta: AsyncMutex<Option<(Box<dyn Conn>, Instant)>>,
    active: Mutex<Option<Arc<QueryHandle>>>,
    /// Tabelas dos resultados editáveis já mostrados.
    tables: Mutex<HashMap<TableKey, Arc<TableInfo>>>,
    pub closed: CancellationToken,
}

pub(crate) struct SqlSession(pub Arc<Inner>);

impl Drop for SqlSession {
    fn drop(&mut self) {
        self.0.closed.cancel();
    }
}

async fn connect(driver: &dyn Driver) -> DbResult<driver::Opened> {
    timeout(CONNECT_TIMEOUT, driver.connect())
        .await
        .map_err(|_| {
            Error::new(
                ErrorCode::Timeout,
                "timed out while connecting to the database",
            )
        })?
        .map_err(|mut f| {
            if f.lost {
                // Ainda não havia conexão a perder.
                f.error.message = f.error.message.replacen(
                    "the connection to the database was lost",
                    "could not connect",
                    1,
                );
            }
            f
        })
}

/// Resultado de esperar o próximo item.
pub(crate) enum Next {
    Item(Item),
    End,
    Fail(Fail),
    Cancelled,
}

/// Próximo item, dando preferência ao cancelamento quando é preciso esperar.
pub(crate) async fn next_item(stream: &mut ItemStream<'_>, cancel: &CancellationToken) -> Next {
    let item = match stream.next().now_or_never() {
        Some(i) => i,
        None => tokio::select! {
            biased;
            () = cancel.cancelled() => return Next::Cancelled,
            i = stream.next() => i,
        },
    };
    match item {
        Some(Ok(i)) => Next::Item(i),
        Some(Err(f)) => Next::Fail(f),
        None => Next::End,
    }
}

impl SqlSession {
    pub async fn open(target: DbTarget) -> Result<Self> {
        let read_only = target.read_only;
        let driver = driver_for(target);
        let mut opened = connect(driver.as_ref()).await?;
        let version = driver.version(opened.conn.as_mut()).await?;
        let flavor = driver.flavor(opened.conn.as_mut()).await?;
        Ok(Self(Arc::new(Inner {
            driver,
            read_only,
            version,
            flavor: RwLock::new(flavor),
            main: Arc::new(AsyncMutex::new(Main::new(opened))),
            meta: AsyncMutex::new(None),
            active: Mutex::new(None),
            tables: Mutex::new(HashMap::new()),
            closed: CancellationToken::new(),
        })))
    }
}

impl Inner {
    pub fn flavor(&self) -> Flavor {
        *self.flavor.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_flavor(&self, f: Flavor) {
        *self.flavor.write().unwrap_or_else(PoisonError::into_inner) = f;
    }

    fn busy() -> Error {
        Error::new(
            ErrorCode::Conflict,
            "this session is busy; cancel the running operation or wait for it",
        )
    }

    /// Reserva a conexão do usuário, encerrando um resultado que só esperava outra página.
    pub async fn acquire(&self) -> Result<OwnedMutexGuard<Main>> {
        if self.closed.is_cancelled() {
            return Err(Error::new(ErrorCode::Conflict, "the session is closed"));
        }
        let active = self
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(q) = active.filter(|q| !q.is_finished()) {
            if !q.paused.load(Ordering::Acquire) {
                return Err(Self::busy());
            }
            q.release.cancel();
            q.done.cancelled().await;
        }
        let mut main = self
            .main
            .clone()
            .try_lock_owned()
            .map_err(|_| Self::busy())?;
        self.ensure_connected(&mut main).await?;
        Ok(main)
    }

    async fn ensure_connected(&self, main: &mut Main) -> Result<()> {
        if main.last_used.elapsed() > IDLE_CHECK
            && let Some(conn) = &mut main.conn
        {
            let alive = matches!(
                timeout(Duration::from_secs(5), conn.ping()).await,
                Ok(Ok(()))
            );
            if !alive {
                let dirty = main.dirty;
                main.discard();
                if dirty {
                    // Continuar em silêncio executaria fora da transação ou do esquema esperado.
                    return Err(Fail::lost(
                        "it was idle for too long. The open transaction, temporary tables and session settings are gone",
                    )
                    .error);
                }
            }
        }
        if main.conn.is_none() {
            let mut opened = connect(self.driver.as_ref()).await?;
            self.set_flavor(self.driver.flavor(opened.conn.as_mut()).await?);
            *main = Main::new(opened);
        }
        main.last_used = Instant::now();
        Ok(())
    }

    /// Pede ao servidor que interrompa a conexão do usuário.
    async fn interrupt(&self, how: &Interrupt) -> bool {
        let sql = match how {
            Interrupt::Flag(f) => {
                f.store(true, Ordering::SeqCst);
                return true;
            }
            Interrupt::Sql(s) => s,
        };
        let attempt = async {
            if let Ok(mut meta) = self.meta.try_lock()
                && let Some((conn, used)) = meta.as_mut()
            {
                if driver::exec(conn.as_mut(), sql).await.is_ok() {
                    *used = Instant::now();
                    return true;
                }
                *meta = None;
            }
            let Ok(mut opened) = connect(self.driver.as_ref()).await else {
                return false;
            };
            let ok = driver::exec(opened.conn.as_mut(), sql).await.is_ok();
            opened.conn.close().await;
            ok
        };
        timeout(STOP_TIMEOUT, attempt).await.unwrap_or(false)
    }

    /// Interrompe e esvazia o fluxo. `false` se a conexão não puder ser reaproveitada.
    pub async fn stop(&self, how: &Interrupt, stream: &mut ItemStream<'_>) -> Stopped {
        let deadline = Instant::now() + STOP_TIMEOUT;
        let mut s = Stopped {
            usable: true,
            interrupted: false,
        };
        while Instant::now() < deadline {
            if !self.interrupt(how).await {
                tracing::warn!("server-side cancellation failed; dropping the connection");
                return Stopped {
                    usable: false,
                    interrupted: false,
                };
            }
            let drain = async {
                while let Some(item) = stream.next().await {
                    if let Err(f) = item {
                        s.interrupted |= f.interrupted;
                        s.usable &= !f.lost;
                    }
                }
            };
            if timeout(STOP_RETRY, drain).await.is_ok() {
                return s;
            }
            // Um pedido que chega antes de a instrução começar é ignorado pelo servidor.
        }
        Stopped {
            usable: false,
            interrupted: false,
        }
    }

    /// Depois de uma interrupção que chegou tarde, o sinal pode atingir o comando seguinte.
    pub async fn settle(&self, main: &mut Main, stopped: Stopped) {
        if !stopped.usable {
            main.discard();
        } else if !stopped.interrupted
            && let Ok(conn) = main.conn()
        {
            let probe = timeout(Duration::from_secs(5), driver::exec(conn, "SELECT 1")).await;
            // O próprio sinal atrasado pode falhar a sonda; só a perda da conexão importa.
            if !matches!(probe, Ok(Ok(_)) | Ok(Err(Fail { lost: false, .. }))) {
                main.discard();
            }
        }
    }

    /// Executa até o fim, entregando as linhas a `on_item`; cancelável no servidor.
    pub async fn run_to_end(
        &self,
        main: &mut Main,
        sql: &str,
        pure: bool,
        cancel: &CancellationToken,
        mut on_item: impl FnMut(Item) + Send,
    ) -> DbResult<()> {
        let how = main.interrupt.clone();
        let mut stream = main.conn()?.stream(sql, pure);
        let mut failure = None;
        let stopped = loop {
            match next_item(&mut stream, cancel).await {
                Next::Item(i) => on_item(i),
                Next::End => break None,
                Next::Fail(f) => failure = Some(f),
                Next::Cancelled => break Some(self.stop(&how, &mut stream).await),
            }
        };
        drop(stream);
        if let Some(s) = stopped {
            self.settle(main, s).await;
            return Err(Error::cancelled().into());
        }
        main.note(failure.map_or(Ok(()), Err))
    }

    /// Executa na conexão de introspecção, refazendo-a uma vez se ela tiver caído.
    async fn introspect<T: Send>(
        &self,
        op: impl for<'a> Fn(&'a dyn Driver, &'a mut dyn Conn) -> BoxFuture<'a, DbResult<T>>
        + Send
        + Sync,
    ) -> Result<T> {
        let mut meta = self.meta.lock().await;
        if self.closed.is_cancelled() {
            return Err(Error::new(ErrorCode::Conflict, "the session is closed"));
        }
        let mut reused = meta.is_some();
        loop {
            if meta.is_none() {
                *meta = Some((connect(self.driver.as_ref()).await?.conn, Instant::now()));
            }
            let Some((conn, used)) = meta.as_mut() else {
                return Err(Error::internal("no introspection connection"));
            };
            let result = timeout(
                Duration::from_secs(60),
                op(self.driver.as_ref(), conn.as_mut()),
            )
            .await;
            *used = Instant::now();
            match result {
                Ok(Ok(v)) => return Ok(v),
                Ok(Err(f)) if f.lost => {
                    *meta = None;
                    if !std::mem::take(&mut reused) {
                        return Err(f.error);
                    }
                }
                Ok(Err(f)) => return Err(f.error),
                Err(_) => {
                    *meta = None;
                    return Err(Error::new(
                        ErrorCode::Timeout,
                        "the database took too long to answer",
                    ));
                }
            }
        }
    }

    /// Tabela a editar: a do catálogo ou, se ele não a vê, a do último resultado mostrado.
    pub async fn table(&self, table: &TableRef) -> Result<Arc<TableInfo>> {
        let key = (table.schema.clone(), table.name.clone());
        let parts: Vec<String> = table.schema.iter().chain([&table.name]).cloned().collect();
        let info = self
            .introspect(move |d, c| {
                let parts = parts.clone();
                async move { d.table_info(c, &parts).await }.boxed()
            })
            .await;
        if let Ok(Some(t)) = info {
            return Ok(Arc::new(t));
        }
        // Tabelas temporárias e as de uma transação aberta só existem para a conexão do usuário.
        if let Some(t) = self
            .tables
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            return Ok(t.clone());
        }
        info?;
        Err(Error::not_found(format!("table {}", table.name)))
    }

    /// Reafirma o modo somente leitura, caso algo na sessão o tenha desligado.
    pub async fn guard(&self, main: &mut Main) -> DbResult<()> {
        if !self.read_only {
            return Ok(());
        }
        for sql in self.driver.read_only_guard(main.in_transaction) {
            match main.exec(sql).await {
                // Transação abortada: nada além de ROLLBACK roda nela.
                Err(f) if f.sqlstate() == "25P02" => {}
                other => {
                    other?;
                }
            }
        }
        Ok(())
    }

    pub fn deny_if_read_only(&self) -> Result<()> {
        if self.read_only {
            Err(Error::new(
                ErrorCode::ReadOnly,
                "this connection is read-only",
            ))
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Stopped {
    pub usable: bool,
    pub interrupted: bool,
}

/// Por que a leitura de um resultado parou.
enum Flow {
    End,
    /// Resultado encerrado com o que já foi entregue.
    Released,
    Expired,
    Cancelled,
    Fail(Fail),
}

/// Entrega as linhas de uma instrução em lotes e páginas.
struct Emitter<'a> {
    inner: &'a Inner,
    events: &'a mpsc::Sender<QueryEvent>,
    query: &'a QueryHandle,
    index: u32,
    sql: &'a str,
    page_size: u64,
    /// Só a última instrução do script espera pela próxima página.
    can_pause: bool,
    select: Option<(SimpleSelect, Arc<TableInfo>)>,
    batch: Vec<Row>,
    bytes: usize,
    in_page: u64,
    returned: u64,
    affected: u64,
    header: bool,
    set_open: bool,
    started: Instant,
    waited: Duration,
}

impl Emitter<'_> {
    async fn send(&self, event: QueryEvent) -> std::result::Result<(), Flow> {
        tokio::select! {
            biased;
            r = self.events.send(event) => r.map_err(|_| Flow::Cancelled),
            () = self.query.cancel.cancelled() => Err(Flow::Cancelled),
        }
    }

    async fn flush(&mut self) -> std::result::Result<(), Flow> {
        if self.batch.is_empty() {
            return Ok(());
        }
        let rows = std::mem::take(&mut self.batch);
        self.bytes = 0;
        self.send(QueryEvent::Rows {
            index: self.index,
            rows,
        })
        .await
    }

    async fn columns(&mut self, mut columns: Vec<ResultColumn>) -> std::result::Result<(), Flow> {
        if columns.iter().any(|c| c.db_type.starts_with("oid:")) {
            let unresolved = columns.clone();
            // Falhar aqui só deixa o tipo sem nome.
            if let Ok(named) = self
                .inner
                .introspect(move |d, c| {
                    let mut columns = unresolved.clone();
                    async move {
                        d.resolve_types(c, &mut columns).await?;
                        Ok(columns)
                    }
                    .boxed()
                })
                .await
            {
                columns = named;
            }
        }
        let editable = self
            .select
            .as_ref()
            .and_then(|(s, t)| editable(s, t, &columns));
        if let (Some(e), Some((_, t))) = (&editable, &self.select) {
            let key = (e.table.schema.clone(), e.table.name.clone());
            self.inner
                .tables
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key, t.clone());
        }
        self.header = true;
        self.send(QueryEvent::Columns {
            index: self.index,
            columns,
            editable,
        })
        .await
    }

    async fn row(&mut self, row: Row) -> std::result::Result<(), Flow> {
        // A página só termina quando existe uma linha a mais.
        if self.page_size > 0 && self.in_page == self.page_size {
            self.pause().await?;
            self.in_page = 0;
        }
        self.in_page += 1;
        self.returned += 1;
        self.bytes += row
            .iter()
            .map(|c| c.as_ref().map_or(0, String::len) + 24)
            .sum::<usize>();
        self.batch.push(row);
        if self.batch.len() >= BATCH_ROWS || self.bytes >= BATCH_BYTES {
            self.flush().await?;
        }
        Ok(())
    }

    async fn pause(&mut self) -> std::result::Result<(), Flow> {
        self.flush().await?;
        let since = Instant::now();
        if self.can_pause {
            self.query.paused.store(true, Ordering::Release);
        }
        self.send(QueryEvent::PageEnd { index: self.index }).await?;
        if !self.can_pause {
            return Err(Flow::Released);
        }
        let limit = if self.inner.driver.kind() == DbDriver::Sqlite {
            PAUSE_LIMIT_SQLITE
        } else {
            PAUSE_LIMIT
        };
        let flow = tokio::select! {
            () = self.query.resume.notified() => Ok(()),
            () = self.query.cancel.cancelled() => Err(Flow::Cancelled),
            () = self.query.release.cancelled() => Err(Flow::Released),
            () = self.events.closed() => Err(Flow::Cancelled),
            () = tokio::time::sleep(limit) => Err(Flow::Expired),
        };
        self.query.paused.store(false, Ordering::Release);
        self.waited += since.elapsed();
        flow
    }

    async fn item(&mut self, item: Item) -> std::result::Result<(), Flow> {
        match item {
            Item::First(columns, row) => {
                if self.set_open {
                    // Outro conjunto da mesma instrução (CALL): vira um resultado próprio.
                    self.finish().await?;
                    self.index += 1;
                    self.returned = 0;
                    self.in_page = 0;
                    self.affected = 0;
                    self.send(QueryEvent::Statement {
                        index: self.index,
                        sql: self.sql.to_owned(),
                    })
                    .await?;
                }
                self.set_open = true;
                self.columns(columns).await?;
                self.row(row).await
            }
            Item::Row(row) => self.row(row).await,
            Item::Done(n) => {
                self.affected += n;
                Ok(())
            }
        }
    }

    async fn finish(&mut self) -> std::result::Result<(), Flow> {
        self.flush().await?;
        let elapsed = self.started.elapsed().saturating_sub(self.waited);
        self.send(QueryEvent::StatementDone {
            index: self.index,
            rows_affected: self.affected,
            rows_returned: self.returned,
            elapsed_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
        })
        .await
    }

    async fn pump(&mut self, stream: &mut ItemStream<'_>) -> Flow {
        let mut failure = None;
        loop {
            let ready = stream.next().now_or_never();
            let item = match ready {
                Some(i) => i,
                None => {
                    let mut next = stream.next();
                    let delay = async {
                        if self.batch.is_empty() {
                            std::future::pending::<()>().await;
                        }
                        tokio::time::sleep(BATCH_DELAY).await;
                    };
                    let arrived = tokio::select! {
                        biased;
                        () = self.query.cancel.cancelled() => return Flow::Cancelled,
                        i = &mut next => Some(i),
                        () = self.events.closed() => return Flow::Cancelled,
                        () = delay => None,
                    };
                    match arrived {
                        Some(i) => i,
                        None => {
                            if let Err(f) = self.flush().await {
                                return f;
                            }
                            continue;
                        }
                    }
                }
            };
            match item {
                None => return failure.map_or(Flow::End, Flow::Fail),
                Some(Err(f)) => failure = Some(f),
                Some(Ok(i)) => {
                    if let Err(f) = self.item(i).await {
                        return f;
                    }
                }
            }
        }
    }
}

/// Edição só quando cada coluna do resultado que tem nome de coluna da tabela é ela mesma.
fn editable(
    select: &SimpleSelect,
    info: &TableInfo,
    columns: &[ResultColumn],
) -> Option<EditableTable> {
    if info.key.is_empty() {
        return None;
    }
    let computed = select
        .items
        .iter()
        .filter(|i| **i == Projected::Computed)
        .count();
    let direct = select
        .items
        .iter()
        .filter(|i| **i == Projected::Column)
        .count();
    let stars = select.items.len() - computed - direct;
    // Largura de cada `*`; colunas invisíveis fazem o total variar.
    let width = match stars {
        0 => 0,
        n => (columns.len().checked_sub(computed + direct)?) / n,
    };
    if stars * width + computed + direct != columns.len() {
        return None;
    }
    let known = |n: &str| info.columns.iter().any(|c| c.name.eq_ignore_ascii_case(n));
    let mut at = 0;
    for item in &select.items {
        let size = if *item == Projected::All { width } else { 1 };
        for c in columns.get(at..at + size)? {
            if (*item == Projected::Computed) == known(&c.name) {
                return None;
            }
        }
        at += size;
    }
    let count = |n: &str| columns.iter().filter(|c| c.name == n).count();
    let unique = columns.iter().all(|c| count(&c.name) == 1);
    let keyed = info.key.iter().all(|k| count(k) == 1);
    (unique && keyed).then(|| EditableTable {
        table: TableRef {
            schema: info.schema.clone(),
            name: info.name.clone(),
        },
        key_columns: info.key.clone(),
    })
}

const CURSOR: &str = "hostdeck_page";

struct Runner<'a> {
    inner: &'a Inner,
    query: &'a QueryHandle,
    events: &'a mpsc::Sender<QueryEvent>,
    request: &'a ExecuteRequest,
}

impl Runner<'_> {
    /// Executa o script; em falha, devolve o índice da instrução e o erro.
    async fn script(&self, main: &mut Main) -> std::result::Result<(), (u32, Error)> {
        let start_flavor = self.inner.flavor();
        let mut splitter = Splitter::new(&self.request.sql);
        let mut index = 0;
        loop {
            let flavor = self.inner.flavor();
            let Some(sql) = splitter.next(flavor) else {
                return Ok(());
            };
            if self.query.cancel.is_cancelled() {
                return Err((index, Error::cancelled()));
            }
            let parsed = Parsed::new(sql, flavor);
            // O léxico mudou no meio do script: a conferência inicial não vale mais.
            if flavor != start_flavor {
                let dangers = parsed.dangers();
                check_confirmations(&dangers, &[], self.request.production)
                    .map_err(|e| (index, e))?;
            }
            if self.inner.read_only {
                parsed.check_read_only().map_err(|e| (index, e))?;
            }
            let last = splitter.clone().next(flavor).is_none();
            index = self.statement(main, &parsed, index, last).await?;
            index += 1;
        }
    }

    async fn statement(
        &self,
        main: &mut Main,
        parsed: &Parsed<'_>,
        index: u32,
        last: bool,
    ) -> std::result::Result<u32, (u32, Error)> {
        let fail = |f: Fail| (index, f.error);
        if self
            .events
            .send(QueryEvent::Statement {
                index,
                sql: parsed.src.to_owned(),
            })
            .await
            .is_err()
        {
            return Err((index, Error::cancelled()));
        }
        if parsed.is_copy_stream() {
            return Err((
                index,
                Error::new(
                    ErrorCode::Unsupported,
                    "COPY through the client is not supported; use import, export or restore",
                ),
            ));
        }
        self.inner
            .ensure_connected(main)
            .await
            .map_err(|e| (index, e))?;
        self.inner.guard(main).await.map_err(fail)?;
        let pure = parsed.is_pure_query();
        let mut select = None;
        if let Some(s) = parsed.simple_select() {
            let r = self
                .inner
                .driver
                .table_info(main.conn().map_err(fail)?, &s.table)
                .await;
            match main.note(r) {
                Ok(info) => select = info.map(|i| (s, Arc::new(i))),
                Err(f) if f.lost => return Err(fail(f)),
                // Sem catálogo não há edição, mas a consulta segue.
                Err(_) => {}
            }
        }
        let page_size = u64::from(self.request.page_size);
        let mut out = Emitter {
            inner: self.inner,
            events: self.events,
            query: self.query,
            index,
            sql: parsed.src,
            page_size,
            can_pause: last,
            select,
            batch: Vec::new(),
            bytes: 0,
            in_page: 0,
            returned: 0,
            affected: 0,
            header: false,
            set_open: false,
            started: Instant::now(),
            waited: Duration::ZERO,
        };
        // Dentro de uma transação, encerrar um SELECT parado com pg_cancel_backend a abortaria.
        let cursor = self.inner.driver.kind() == DbDriver::Postgres
            && main.in_transaction
            && pure
            && page_size > 0;
        let flow = if cursor {
            self.with_cursor(main, parsed.src, &mut out).await
        } else {
            self.direct(main, parsed.src, pure, &mut out).await
        };
        if parsed.changes_session() {
            main.dirty = true;
        }
        let ended = parsed.transaction_effect();
        match flow {
            Flow::End | Flow::Released => {
                if let Some(open) = ended {
                    main.in_transaction = open;
                }
                if !out.header && matches!(flow, Flow::End) && parsed.may_return_rows() {
                    let r = main.conn().map_err(fail)?.describe(parsed.src).await;
                    match main.note(r) {
                        Ok(columns) if !columns.is_empty() => {
                            let _ = out.columns(columns).await;
                        }
                        Err(f) if f.lost => return Err((out.index, f.error)),
                        _ => {}
                    }
                }
                // O Postgres conta como afetadas as linhas de um SELECT.
                if out.header && !parsed.has_word("RETURNING") {
                    out.affected = 0;
                }
                if out.finish().await.is_err() {
                    return Err((out.index, Error::cancelled()));
                }
                if parsed.first_is(&["SET", "RESET", "DISCARD", "ROLLBACK", "CALL", "DO"])
                    || parsed.has_word("set_config")
                {
                    let r = self.inner.driver.flavor(main.conn().map_err(fail)?).await;
                    if let Ok(f) = main.note(r) {
                        self.inner.set_flavor(f);
                    }
                }
                Ok(out.index)
            }
            Flow::Fail(f) => {
                // Um COMMIT recusado também encerra a transação.
                if ended == Some(false) {
                    main.in_transaction = false;
                }
                let _ = out.flush().await;
                if f.lost {
                    main.discard();
                }
                Err((out.index, f.error))
            }
            Flow::Cancelled if main.conn.is_none() => Err((
                out.index,
                Error::new(
                    ErrorCode::Cancelled,
                    "cancelled; the connection was dropped, so any open transaction and session settings are gone",
                ),
            )),
            Flow::Cancelled => Err((out.index, Error::cancelled())),
            Flow::Expired => Err((
                out.index,
                Error::new(
                    ErrorCode::Timeout,
                    "the result was closed after waiting too long for the next page; run the query again",
                ),
            )),
        }
    }

    async fn direct(&self, main: &mut Main, sql: &str, pure: bool, out: &mut Emitter<'_>) -> Flow {
        let how = main.interrupt.clone();
        let conn = match main.conn() {
            Ok(c) => c,
            Err(f) => return Flow::Fail(f),
        };
        let mut stream = conn.stream(sql, pure);
        let flow = out.pump(&mut stream).await;
        let stopped = match flow {
            Flow::End | Flow::Fail(_) => None,
            _ => Some(self.inner.stop(&how, &mut stream).await),
        };
        drop(stream);
        if let Some(s) = stopped {
            self.inner.settle(main, s).await;
        }
        flow
    }

    async fn with_cursor(&self, main: &mut Main, sql: &str, out: &mut Emitter<'_>) -> Flow {
        let declare = format!("DECLARE {CURSOR} NO SCROLL CURSOR FOR ");
        let how = main.interrupt.clone();
        let declared = {
            let cancel = &self.query.cancel;
            self.inner
                .run_to_end(main, &format!("{declare}{sql}"), false, cancel, |_| {})
                .await
        };
        if let Err(mut f) = declared {
            if f.error.code == ErrorCode::Cancelled && f.error.detail.is_none() {
                return Flow::Cancelled;
            }
            shift_position(&mut f.error.message, declare.chars().count());
            return Flow::Fail(f);
        }
        let flow = loop {
            let before = out.returned;
            let conn = match main.conn() {
                Ok(c) => c,
                Err(f) => break Flow::Fail(f),
            };
            let mut stream = conn.stream(
                &format!("FETCH FORWARD {} FROM {CURSOR}", out.page_size),
                false,
            );
            // Cada FETCH abre um conjunto novo no protocolo, mas é o mesmo resultado.
            let mut inner = stream
                .by_ref()
                .map(|i| match i {
                    Ok(Item::First(_, row)) if before > 0 => Ok(Item::Row(row)),
                    other => other,
                })
                .boxed();
            let flow = out.pump(&mut inner).await;
            let running = matches!(flow, Flow::Cancelled) && inner.next().now_or_never().is_none();
            drop(inner);
            match flow {
                Flow::End if out.returned - before < out.page_size => break Flow::End,
                Flow::End => {}
                Flow::Fail(_) => break flow,
                _ => {
                    let stopped = if running {
                        Some(self.inner.stop(&how, &mut stream).await)
                    } else {
                        // Resta no máximo uma página, já enviada pelo servidor.
                        while stream.next().await.is_some() {}
                        None
                    };
                    drop(stream);
                    if let Some(s) = stopped {
                        self.inner.settle(main, s).await;
                    }
                    break flow;
                }
            }
        };
        if !matches!(flow, Flow::Fail(_)) && main.conn.is_some() {
            // Se a transação foi abortada, o cursor já se foi.
            let _ = main.exec(&format!("CLOSE {CURSOR}")).await;
        }
        flow
    }
}

/// Desconta da posição do erro o prefixo que o usuário não escreveu.
fn shift_position(message: &mut String, by: usize) {
    const MARK: &str = "(at character ";
    if let Some(i) = message.rfind(MARK)
        && let Some(n) = message[i + MARK.len()..]
            .trim_end_matches(')')
            .parse::<usize>()
            .ok()
    {
        message.truncate(i);
        message.push_str(&format!("{MARK}{})", n.saturating_sub(by)));
    }
}

#[async_trait]
impl DbSession for SqlSession {
    fn driver(&self) -> DbDriver {
        self.0.driver.kind()
    }

    fn server_version(&self) -> &str {
        &self.0.version
    }

    async fn children(&self, path: &[String]) -> Result<Vec<DbNode>> {
        let path = path.to_vec();
        self.0
            .introspect(move |d, c| {
                let path = path.clone();
                async move { driver::children(d, c, &path).await }.boxed()
            })
            .await
    }

    async fn completion(&self) -> Result<Vec<CompletionTable>> {
        self.0
            .introspect(|d, c| driver::completion(d, c).boxed())
            .await
    }

    async fn ddl(&self, table: &TableRef) -> Result<String> {
        let table = table.clone();
        self.0
            .introspect(move |d, c| {
                let t = table.clone();
                async move { d.ddl(c, t.schema.as_deref(), &t.name).await }.boxed()
            })
            .await
    }

    fn inspect(&self, sql: &str, production: bool) -> Vec<Danger> {
        let mut found = inspect(sql, self.0.flavor());
        if !production {
            found.retain(|d| d.kind != DangerKind::Unparsed);
        }
        found
    }

    async fn execute(
        &self,
        request: ExecuteRequest,
        events: mpsc::Sender<QueryEvent>,
    ) -> Result<Arc<QueryHandle>> {
        let inner = self.0.clone();
        let flavor = inner.flavor();
        if inner.read_only {
            for sql in Splitter::all(&request.sql, flavor) {
                Parsed::new(sql, flavor).check_read_only()?;
            }
        }
        check_confirmations(
            &self.inspect(&request.sql, request.production),
            &request.confirmations,
            request.production,
        )?;
        let mut main = inner.acquire().await?;
        let query = Arc::new(QueryHandle {
            id: new_id(),
            cancel: inner.closed.child_token(),
            release: CancellationToken::new(),
            done: CancellationToken::new(),
            paused: AtomicBool::new(false),
            resume: Notify::new(),
        });
        *inner.active.lock().unwrap_or_else(PoisonError::into_inner) = Some(query.clone());
        let handle = query.clone();
        tokio::spawn(async move {
            // Mesmo em um pânico, ninguém fica esperando por esta execução.
            let done = query.done.clone().drop_guard();
            let runner = Runner {
                inner: &inner,
                query: &query,
                events: &events,
                request: &request,
            };
            let result = runner.script(&mut main).await;
            main.last_used = Instant::now();
            drop(main);
            drop(done);
            if let Err((index, error)) = result {
                let _ = events.send(QueryEvent::Failed { index, error }).await;
            }
            let _ = events.send(QueryEvent::Finished).await;
        });
        Ok(handle)
    }

    async fn explain(&self, sql: &str, analyze: bool, cancel: CancellationToken) -> Result<String> {
        crate::edit::explain(&self.0, sql, analyze, &cancel).await
    }

    async fn preview_edits(&self, table: &TableRef, edits: &[RowEdit]) -> Result<Vec<String>> {
        self.0.deny_if_read_only()?;
        let info = self.0.table(table).await?;
        crate::edit::statements(&info, edits, self.0.flavor())
    }

    async fn apply_edits(&self, table: &TableRef, edits: &[RowEdit]) -> Result<u64> {
        crate::edit::apply(&self.0, table, edits).await
    }

    async fn export(
        &self,
        sql: &str,
        format: ExportFormat,
        path: &Path,
        progress: mpsc::Sender<JobProgress>,
        cancel: CancellationToken,
    ) -> Result<u64> {
        crate::export::run(&self.0, sql, format, path, &progress, &cancel).await
    }

    async fn import_csv(
        &self,
        options: &CsvImport,
        progress: mpsc::Sender<JobProgress>,
        cancel: CancellationToken,
    ) -> Result<u64> {
        crate::import::run(&self.0, options, &progress, &cancel).await
    }

    async fn close(&self) {
        self.0.closed.cancel();
        let active = self
            .0
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(q) = active {
            q.done.cancelled().await;
        }
        let shut = async {
            let main = self.0.main.lock().await.conn.take();
            let meta = self.0.meta.lock().await.take();
            for conn in main.into_iter().chain(meta.map(|(c, _)| c)) {
                conn.close().await;
            }
        };
        // Um servidor que não responde não pode prender o fechamento da aba.
        let _ = timeout(Duration::from_secs(5), pin!(shut)).await;
    }
}
