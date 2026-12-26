//! The tools over the real core, without a window: whoever approves is the test.
use super::*;
use crate::state::AppState;
use portopus_client::testing::Server as Web;
use portopus_core::Secret;
use portopus_core::api::{ApiCollection, ApiRequest};
use portopus_core::boards::{BoardAccount, BoardLink};
use portopus_core::model::*;
use portopus_core::notes::Notebook;
use portopus_core::observe::*;
use portopus_vault::KdfParams;
use serde_json::json;
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Bench {
    dir: TempDir,
    app: AppState,
    config: McpConfig,
}

fn agent(name: &str) -> Agent {
    Agent {
        name: name.into(),
        session: String::new(),
    }
}

impl Bench {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let emit: Emit = Arc::new(|_, _| Ok(()));
        let app = AppState::start(emit, dir.path().into(), false)
            .await
            .unwrap();
        let password = Secret::new("master");
        let fast = KdfParams::INSECURE_FAST;
        app.store.create_vault_with(password, fast).await.unwrap();
        let config = McpConfig {
            port: 0,
            ..McpConfig::default()
        };
        app.mcp.set_config(config.clone()).await.unwrap();
        Self { dir, app, config }
    }

    async fn grant(&mut self, area: McpArea, id: &str, access: McpAccess) {
        let items = self.config.grants.entry(area).or_default();
        items.insert(id.into(), access);
        self.save().await;
    }

    async fn save(&self) {
        self.app.mcp.set_config(self.config.clone()).await.unwrap();
    }

    async fn raw(&self, tool: &str, arguments: Value) -> Answer {
        let who = agent("test");
        let answer = self.app.mcp.call(&who, tool, arguments);
        let limit = Duration::from_secs(60);
        tokio::time::timeout(limit, answer).await.unwrap()
    }

    async fn ok(&self, tool: &str, arguments: Value) -> String {
        let answer = self.raw(tool, arguments).await;
        assert!(!answer.is_error, "{tool}: {}", answer.text);
        answer.text
    }

    async fn json(&self, tool: &str, arguments: Value) -> Value {
        serde_json::from_str(&self.ok(tool, arguments).await).unwrap()
    }

    async fn error(&self, tool: &str, arguments: Value) -> String {
        let answer = self.raw(tool, arguments).await;
        assert!(answer.is_error, "{tool}: {}", answer.text);
        answer.text
    }

    /// Runs a call that has to ask, and answers it. Gives what the user saw.
    async fn asked(&self, tool: &str, arguments: Value, answer: McpAnswer) -> (Answer, McpRequest) {
        let reply = async {
            loop {
                if let Some(request) = self.app.mcp.0.pending().pop() {
                    self.app.mcp.answer(&request.id, answer);
                    return request;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let both = futures::future::join(self.raw(tool, arguments), reply);
        let limit = Duration::from_secs(60);
        tokio::time::timeout(limit, both)
            .await
            .expect("nothing was asked")
    }

    fn last(&self) -> McpActivity {
        self.app.mcp.activity().remove(0)
    }

    async fn sqlite(&self, name: &str, environment: Environment) -> DbConnection {
        let path = self.dir.path().join(format!("{name}.db"));
        std::fs::File::create(&path).unwrap();
        let db = DbConnection {
            name: name.into(),
            driver: DbDriver::Sqlite,
            file_path: Some(path.to_string_lossy().into_owned()),
            environment,
            ..DbConnection::default()
        };
        self.app.store.save(&db).await.unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_what_was_allowed_is_seen() {
    let mut b = Bench::new().await;
    let shop = b.sqlite("shop", Environment::Production).await;
    b.sqlite("hidden", Environment::None).await;
    let error = b.error(
        "query_database",
        json!({ "database": "shop", "sql": "SELECT 1" }),
    );
    assert!(error.await.contains("Allowed here: nothing"));
    assert_eq!(b.last().outcome, McpOutcome::Denied);

    b.grant(McpArea::Databases, &shop.id, McpAccess::Read).await;
    let list = b.json("list_access", json!({})).await;
    assert_eq!(list["databases"][0]["name"], "shop");
    assert_eq!(list["databases"][0]["access"], "read");
    assert_eq!(list["databases"][0]["production"], true);
    assert_eq!(list["databases"].as_array().unwrap().len(), 1);
    let error = b
        .error("browse_database", json!({ "database": "hidden" }))
        .await;
    assert!(
        error.contains("does not exist or was not allowed"),
        "{error}"
    );
    let error = b.error(
        "execute_sql",
        json!({ "database": "shop", "sql": "SELECT 1" }),
    );
    assert!(error.await.contains("read-only for agents"));
}

#[tokio::test(flavor = "multi_thread")]
async fn sql_reads_and_writes_with_approval() {
    let mut b = Bench::new().await;
    let shop = b.sqlite("shop", Environment::None).await;
    b.grant(McpArea::Databases, &shop.id, McpAccess::Write)
        .await;
    let run = |sql: &str| json!({ "database": "SHOP", "sql": sql });

    let create =
        "CREATE TABLE t (id INTEGER, name TEXT); INSERT INTO t VALUES (1,'a'),(2,NULL),(3,'c')";
    let (answer, request) = b.asked("execute_sql", run(create), McpAnswer::Deny).await;
    assert!(answer.is_error && answer.text.contains("did not allow"));
    assert_eq!(
        (request.detail.as_str(), request.target.as_str()),
        (create, "shop")
    );
    assert_eq!(b.last().outcome, McpOutcome::Denied);

    let (answer, _) = b
        .asked("execute_sql", run(create), McpAnswer::AllowItem)
        .await;
    assert!(!answer.is_error, "{}", answer.text);
    // Allowed for this item: it does not ask again.
    let insert = "INSERT INTO t VALUES (4,'d')";
    let done = b.json("execute_sql", run(insert)).await;
    assert_eq!(done[0]["rowsAffected"], 1);
    // What destroys always asks.
    let (answer, request) = b
        .asked("execute_sql", run("DELETE FROM t"), McpAnswer::Deny)
        .await;
    assert!(answer.is_error && request.destructive);

    let mut query = run("SELECT * FROM t ORDER BY id");
    query["limit"] = 2.into();
    let rows = b.json("query_database", query).await;
    assert_eq!(rows[0]["columns"], json!(["id", "name"]));
    assert_eq!(rows[0]["rows"], json!([["1", "a"], ["2", null]]));
    assert!(rows[0]["more"].is_string());
    // Reading cannot write, not even with permission to write.
    b.error("query_database", run("INSERT INTO t VALUES (9,'x')"))
        .await;
    b.error("query_database", run("DROP TABLE t")).await;
    let count = b
        .json("query_database", run("SELECT count(*) FROM t"))
        .await;
    assert_eq!(count[0]["rows"][0][0], "4");
    assert_eq!(b.last().detail, "SELECT count(*) FROM t");

    let ddl = b
        .ok(
            "describe_table",
            json!({ "database": "shop", "table": "t" }),
        )
        .await;
    assert!(ddl.contains("CREATE TABLE"), "{ddl}");
    let tree = b
        .json("browse_database", json!({ "database": "shop" }))
        .await;
    assert!(!tree.as_array().unwrap().is_empty());
    let history = b.app.store.history(Some(&shop.id), "", 50).await.unwrap();
    assert!(history.iter().any(|h| h.sql == insert));
}

#[tokio::test(flavor = "multi_thread")]
async fn approval_follows_the_setting() {
    let mut b = Bench::new().await;
    let test = b.sqlite("test", Environment::None).await;
    let live = b.sqlite("live", Environment::Production).await;
    b.grant(McpArea::Databases, &test.id, McpAccess::Write)
        .await;
    b.grant(McpArea::Databases, &live.id, McpAccess::Write)
        .await;
    let run = |db: &str| json!({ "database": db, "sql": "CREATE TABLE a (id INTEGER)" });
    b.config.approval = McpApproval::Production;
    b.save().await;
    b.ok("execute_sql", run("test")).await;
    let (answer, request) = b.asked("execute_sql", run("live"), McpAnswer::Allow).await;
    assert!(!answer.is_error && request.production, "{}", answer.text);
    b.config.approval = McpApproval::Destructive;
    b.save().await;
    b.ok(
        "execute_sql",
        json!({ "database": "test", "sql": "INSERT INTO a VALUES (1)" }),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn locking_stops_what_is_waiting() {
    let mut b = Bench::new().await;
    let db = b.sqlite("test", Environment::None).await;
    b.grant(McpArea::Databases, &db.id, McpAccess::Write).await;
    let call = b.raw(
        "execute_sql",
        json!({ "database": "test", "sql": "CREATE TABLE a (id INTEGER)" }),
    );
    let lock = async {
        while b.app.mcp.0.pending().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        b.app.store.lock();
        b.app.mcp.locked().await;
    };
    let (answer, ()) = futures::future::join(call, lock).await;
    assert!(
        answer.is_error && answer.text.contains("locked"),
        "{}",
        answer.text
    );
    assert!(b.app.mcp.0.pending().is_empty());
    let answer = b.raw("list_access", json!({})).await;
    assert!(
        answer.is_error && answer.text.contains("unlock"),
        "{}",
        answer.text
    );
    b.app.store.unlock(Secret::new("master")).await.unwrap();
    b.ok("list_access", json!({})).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn credentials_come_whole_and_stay_out_of_the_log() {
    let mut b = Bench::new().await;
    let store = &b.app.store;
    let value = store
        .secret_set(None, &Secret::new("s3cr3t-value"))
        .await
        .unwrap();
    let key = store
        .secret_set(None, &Secret::new("JBSWY3DPEHPK3PXP"))
        .await
        .unwrap();
    let saved = Credential {
        name: "Panel".into(),
        username: "admin".into(),
        secret_id: Some(value),
        totp_secret_id: Some(key),
        ..Credential::default()
    };
    let saved = store.save(&saved).await.unwrap();
    b.grant(McpArea::Credentials, &saved.id, McpAccess::Read)
        .await;
    let read = b
        .json("read_credential", json!({ "credential": "panel" }))
        .await;
    assert_eq!(
        (&read["value"], &read["username"]),
        (&json!("s3cr3t-value"), &json!("admin"))
    );
    assert!(read["oneTimeCode"].to_string().contains(char::is_numeric));
    let log = serde_json::to_string(&b.app.mcp.activity()).unwrap();
    assert!(!log.contains("s3cr3t") && log.contains("Panel"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn notes_are_found_read_and_written() {
    let mut b = Bench::new().await;
    let work = Notebook {
        name: "Work".into(),
        ..Notebook::default()
    };
    let work = b.app.notes.notebook_save(work).await.unwrap();
    b.grant(McpArea::Notes, &work.id, McpAccess::Write).await;
    b.config.approval = McpApproval::Destructive;
    b.save().await;
    let write = |content: &str, mode: &str| json!({ "notebook": "Work", "note": "ops/Deploy.md", "content": content, "mode": mode });
    b.ok("write_note", write("# Deploy\nrun the pipeline", "create"))
        .await;
    assert!(
        b.error("write_note", write("x", "create"))
            .await
            .contains("replace or append")
    );
    b.ok("write_note", write("then check", "append")).await;
    let read = json!({ "notebook": "Work", "note": "ops/deploy" });
    assert_eq!(
        b.ok("read_note", read.clone()).await,
        "# Deploy\nrun the pipeline\nthen check"
    );
    let found = b.json("search_notes", json!({ "text": "pipeline" })).await;
    assert_eq!(
        (&found[0]["note"], &found[0]["lines"][0]["line"]),
        (&json!("ops/Deploy"), &json!(2))
    );
    let list = b
        .json("list_notes", json!({ "notebook": "Work", "folder": "OPS" }))
        .await;
    assert_eq!(list["total"], 1);
    b.ok("write_note", write("new", "replace")).await;
    assert_eq!(b.ok("read_note", read).await, "new");
}

/// Answers every request with the same JSON.
async fn web() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buffer = [0; 4096];
            let _ = stream.read(&mut buffer).await;
            let body = r#"{"ok":true}"#;
            let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: id=abc123";
            let answer = format!(
                "{head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread")]
async fn api_requests_are_read_and_sent() {
    let mut b = Bench::new().await;
    let port = web().await;
    let shop = ApiCollection {
        name: "Shop".into(),
        ..ApiCollection::default()
    };
    let shop = b.app.api.collection_save(shop).await.unwrap();
    let request: ApiRequest = serde_json::from_value(json!({
        "collectionId": shop.id, "name": "Login", "method": "POST", "url": format!("http://127.0.0.1:{port}/login"),
        "headers": [
            { "key": "Authorization", "value": "Bearer abcdef123456", "enabled": true },
            { "key": "X-Env", "value": "{{env}}", "enabled": true },
        ],
    }))
    .unwrap();
    b.app.api.request_save(request, None).await.unwrap();
    b.grant(McpArea::Apis, &shop.id, McpAccess::Read).await;
    let list = b
        .json(
            "list_api_requests",
            json!({ "collection": "Shop", "text": "login" }),
        )
        .await;
    assert_eq!(
        (&list["total"], &list["requests"][0]["method"]),
        (&json!(1), &json!("POST"))
    );
    let which = json!({ "collection": "Shop", "request": "Login" });
    let read = b.ok("read_api_request", which.clone()).await;
    assert!(
        !read.contains("abcdef123456") && read.contains("{{env}}"),
        "{read}"
    );
    b.error("send_api_request", which.clone()).await;
    b.grant(McpArea::Apis, &shop.id, McpAccess::Write).await;
    let (answer, _) = b.asked("send_api_request", which, McpAnswer::Allow).await;
    assert!(!answer.is_error, "{}", answer.text);
    let sent: Value = serde_json::from_str(&answer.text).unwrap();
    assert_eq!(
        (&sent["response"]["status"], &sent["response"]["body"]),
        (&json!(200), &json!(r#"{"ok":true}"#))
    );
    assert!(!answer.text.contains("abc123"), "{}", answer.text);
}

#[tokio::test(flavor = "multi_thread")]
async fn dashboards_are_built_changed_and_deleted() {
    let mut b = Bench::new().await;
    let shop = b.sqlite("shop", Environment::None).await;
    let hidden = b.sqlite("hidden", Environment::None).await;
    b.grant(McpArea::Databases, &shop.id, McpAccess::Read).await;
    let widget = |source: &str| json!({ "title": "Total", "kind": "number", "source": source, "expression": "SELECT 7 AS n" });
    let new = |w: Value| json!({ "name": "Shop", "variables": [], "widgets": [w, { "title": "List", "kind": "table", "source": "shop", "expression": "SELECT nope" }] });
    assert!(
        b.error("save_dashboard", new(widget("shop")))
            .await
            .contains("create dashboards")
    );
    b.config.new_dashboards = true;
    b.save().await;
    b.error("save_dashboard", new(widget(&hidden.name))).await;
    let (answer, request) = b
        .asked("save_dashboard", new(widget("shop")), McpAnswer::Allow)
        .await;
    assert!(request.detail.contains("SELECT 7"), "{}", request.detail);
    let made: Value = serde_json::from_str(&answer.text).expect(&answer.text);
    assert_eq!(made["widgets"].as_array().unwrap().len(), 2);
    assert!(
        made["widgets"][0]["result"]
            .as_str()
            .unwrap()
            .starts_with("1 rows"),
        "{made}"
    );
    assert!(
        made["widgets"][1]["result"]
            .as_str()
            .unwrap()
            .contains("failed"),
        "{made}"
    );

    // The new one is open to agents, and only the widget that was named changes.
    let change = json!({ "dashboard": "Shop", "widgets": [{ "id": made["widgets"][1]["id"], "expression": "SELECT 1 AS a" }] });
    let (answer, _) = b.asked("save_dashboard", change, McpAnswer::Allow).await;
    assert!(!answer.is_error, "{}", answer.text);
    let read = b
        .json(
            "read_dashboard",
            json!({ "dashboard": "Shop", "data": true }),
        )
        .await;
    let widgets = read["widgets"].as_array().unwrap();
    assert_eq!(widgets.len(), 2);
    assert!(
        widgets
            .iter()
            .all(|w| w["error"].is_null() && w["source"] == "shop"),
        "{read}"
    );
    assert!(widgets[0]["data"].to_string().contains('7'), "{read}");

    let gone = json!({ "dashboard": "Shop", "widget": "List" });
    let (answer, request) = b.asked("delete_widget", gone, McpAnswer::Allow).await;
    assert!(!answer.is_error && request.destructive);
    let (answer, _) = b
        .asked(
            "delete_dashboard",
            json!({ "dashboard": "Shop" }),
            McpAnswer::Allow,
        )
        .await;
    assert!(!answer.is_error, "{}", answer.text);
    assert!(b.app.store.list::<Widget>().await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn cards_are_read_and_changed_only_in_the_boards_allowed() {
    let issue = r#"{"id":"10","key":"AB-1","fields":{"summary":"Pay by card","status":{"id":"1","name":"To do"}}}"#;
    let comment = r#"{"id":"3","author":{"accountId":"u1","displayName":"Ana"},"body":{"type":"doc","version":1,"content":[]}}"#;
    let web = Web::start([
        ("GET /rest/api/3/myself", 200, r#"{"accountId":"u1","displayName":"Ana"}"#),
        ("GET /rest/api/3/field", 200, "[]"),
        ("GET /rest/api/3/status", 200, r#"[{"id":"1","name":"To do","statusCategory":{"key":"new"}}]"#),
        (
            "GET /rest/agile/1.0/board/7/configuration",
            200,
            r#"{"id":7,"name":"Shop","type":"kanban","columnConfig":{"columns":[{"name":"To do","statuses":[{"id":"1"}]}]}}"#,
        ),
        // As Jira answers for a board without sprints.
        ("GET /rest/agile/1.0/board/7/sprint?", 400, "{}"),
        ("GET /rest/software/1.0/board/7/issue?jql=issue+%3D+%22AB-1%22", 200, r#"{"issues":[{"id":"10"}]}"#),
        ("GET /rest/software/1.0/board/7/issue?jql=issue+%3D+%22ZZ-9%22", 200, r#"{"issues":[]}"#),
        ("GET /rest/api/3/issue/AB-1/comment", 200, r#"{"total":0,"comments":[]}"#),
        ("GET /rest/api/3/issue/AB-1", 200, issue),
        ("POST /rest/api/3/issue/10/comment", 201, comment),
    ])
    .await;
    let mut b = Bench::new().await;
    let store = b.app.store.clone();
    let token = store
        .secret_set(None, &Secret::new("jira-token"))
        .await
        .unwrap();
    let account = BoardAccount {
        name: "Work".into(),
        url: web.url(),
        username: "ana@example.com".into(),
        secret_id: Some(token),
        ..BoardAccount::default()
    };
    let account = store.save(&account).await.unwrap();
    let board = |name: &str, id: &str| BoardLink {
        name: name.into(),
        account_id: account.id.clone(),
        board_id: id.into(),
        ..BoardLink::default()
    };
    let shop = store.save(&board("Shop", "7")).await.unwrap();
    store.save(&board("Private", "8")).await.unwrap();
    let card = json!({ "board": "Shop", "card": "AB-1", "text": "Done, see the log" });
    b.error("read_card", card.clone()).await;

    b.grant(McpArea::Boards, &shop.id, McpAccess::Read).await;
    let list = b.json("list_access", json!({})).await;
    assert_eq!(list["boards"].as_array().unwrap().len(), 1);
    assert_eq!(
        (&list["boards"][0]["name"], &list["boards"][0]["account"]),
        (&json!("Shop"), &json!("Work"))
    );
    let read = b.json("read_card", card.clone()).await;
    assert_eq!(read["title"], "Pay by card");
    b.error("read_board", json!({ "board": "Private" })).await;
    b.error("comment_card", card.clone()).await;
    assert_eq!(b.last().outcome, McpOutcome::Denied);

    b.grant(McpArea::Boards, &shop.id, McpAccess::Write).await;
    // The account sees this card, but it is not on the board.
    let other = json!({ "board": "Shop", "card": "ZZ-9", "text": "hi" });
    assert!(
        b.error("comment_card", other)
            .await
            .contains("on this board")
    );
    let writes = || web.requests().iter().filter(|r| r.method == "POST").count();
    let (answer, request) = b.asked("comment_card", card.clone(), McpAnswer::Deny).await;
    assert!(answer.is_error);
    assert_eq!(request.detail, "AB-1 Pay by card\n\nDone, see the log");
    assert_eq!(writes(), 0);
    let (answer, _) = b.asked("comment_card", card, McpAnswer::Allow).await;
    assert!(!answer.is_error, "{}", answer.text);
    assert_eq!(writes(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_starts_answers_and_stops() {
    let b = Bench::new().await;
    b.app.mcp.start().await.unwrap();
    let status = b.app.mcp.status().await.unwrap();
    assert!(status.running && status.port != 0);
    let endpoint = Endpoint::read(b.dir.path()).unwrap();
    assert_eq!(endpoint.port, status.port);
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    let ask = async |token: String| {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", status.port))
            .await
            .unwrap();
        let request = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            status.port,
            body.len()
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer
    };
    let old = b.app.mcp.token().await.unwrap();
    assert!(ask(old.clone()).await.contains("query_database"));
    b.app.mcp.stop().await;
    assert!(!b.app.mcp.status().await.unwrap().running);
    assert!(Endpoint::read(b.dir.path()).is_none());
    assert_ne!(b.app.mcp.reset_token().await.unwrap(), old);
}

/// `docker compose -f docker/compose.yml up -d ssh prometheus`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker/compose.yml"]
async fn hosts_and_sources_for_real() {
    let mut b = Bench::new().await;
    let store = b.app.store.clone();
    let password = store
        .secret_set(None, &Secret::new("deck-test"))
        .await
        .unwrap();
    let host = Host {
        name: "web".into(),
        address: "127.0.0.1".into(),
        port: 42022,
        username: "deck".into(),
        auth: AuthConfig {
            methods: vec![AuthMethodKind::Password],
            password_secret_id: Some(password),
            ..AuthConfig::default()
        },
        ..Host::default()
    };
    let host = store.save(&host).await.unwrap();
    // The user accepts the key of the host once, as with any connection.
    let info = {
        let seen: Arc<Mutex<Option<Value>>> = Arc::default();
        let (dir, seen2) = (tempfile::tempdir().unwrap(), seen.clone());
        let emit: Emit = Arc::new(move |event, value| {
            if event == "ssh:host-key" {
                *lock(&seen2) = Some(value);
            }
            Ok(())
        });
        let other = AppState::start(emit, dir.path().into(), false)
            .await
            .unwrap();
        let fast = KdfParams::INSECURE_FAST;
        other
            .store
            .create_vault_with(Secret::new("master"), fast)
            .await
            .unwrap();
        let connecting = Host {
            id: String::new(),
            auth: AuthConfig::default(),
            ..host.clone()
        };
        let saved = other.store.save(&connecting).await.unwrap();
        let cancel = CancellationToken::new();
        let open = other.connector.open(&saved.id, &cancel);
        let _ = tokio::time::timeout(Duration::from_secs(5), open).await;
        let info = lock(&seen).take().expect("no host key was asked")["info"].take();
        serde_json::from_value(info).unwrap()
    };
    store.remember_host_key(&info).await.unwrap();

    b.grant(McpArea::Hosts, &host.id, McpAccess::Read).await;
    let run = |command: &str| json!({ "host": "web", "command": command });
    assert_eq!(
        b.ok(
            "run_command",
            run("cat /etc/passwd | head -1 | cut -d: -f1")
        )
        .await,
        "root\n"
    );
    b.error("run_command", run("touch /tmp/no")).await;
    assert_eq!(b.last().outcome, McpOutcome::Denied);
    b.error(
        "write_file",
        json!({ "host": "web", "path": "/tmp/a", "content": "x" }),
    )
    .await;

    b.grant(McpArea::Hosts, &host.id, McpAccess::Write).await;
    let dir = format!("/tmp/mcp-{}", portopus_core::new_id());
    let (answer, _) = b
        .asked(
            "run_command",
            run(&format!("mkdir {dir} && cd {dir} && X=5")),
            McpAnswer::AllowItem,
        )
        .await;
    assert!(!answer.is_error, "{}", answer.text);
    // The same shell: folder and variables stay.
    assert_eq!(
        b.ok("run_command", run("echo $PWD $X")).await,
        format!("{dir} 5\n")
    );
    assert!(
        b.ok("run_command", run("false"))
            .await
            .contains("exit code 1")
    );
    let mut slow = run("sleep 30");
    slow["timeoutSeconds"] = 1.into();
    assert!(b.ok("run_command", slow).await.contains("time-out"));
    assert_eq!(b.ok("run_command", run("echo back")).await, "back\n");

    let path = format!("{dir}/app.conf");
    let file = |more: Value| {
        let mut all = json!({ "host": "web", "path": path });
        all.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        all
    };
    b.ok("write_file", file(json!({ "content": "a=1\nb=2\nc=3\n" })))
        .await;
    b.ok(
        "edit_file",
        file(json!({ "oldText": "b=2", "newText": "b=9" })),
    )
    .await;
    let part = b
        .ok("read_file", file(json!({ "firstLine": 2, "lines": 1 })))
        .await;
    assert_eq!(part, "b=9\n\n[lines 2 to 2 of 3]");
    let list = b
        .json("list_files", json!({ "host": "web", "path": dir }))
        .await;
    assert_eq!(list["entries"][0]["name"], "app.conf");
    let found = b
        .json(
            "search_files",
            json!({ "host": "web", "path": dir, "name": "app" }),
        )
        .await;
    assert_eq!(found["entries"].as_array().unwrap().len(), 1);

    b.error("download_file", file(json!({ "localPath": "a.conf" })))
        .await;
    let shared = b.dir.path().join("shared");
    std::fs::create_dir(&shared).unwrap();
    b.config.local_folder = Some(shared.to_string_lossy().into_owned());
    b.save().await;
    b.ok("download_file", file(json!({ "localPath": "a.conf" })))
        .await;
    assert_eq!(
        std::fs::read_to_string(shared.join("a.conf")).unwrap(),
        "a=1\nb=9\nc=3\n"
    );
    let again = b
        .error("download_file", file(json!({ "localPath": "a.conf" })))
        .await;
    assert!(again.contains("overwrite"), "{again}");
    b.error("download_file", file(json!({ "localPath": "../a.conf" })))
        .await;
    b.ok(
        "upload_file",
        json!({ "host": "web", "path": format!("{dir}/up.conf"), "localPath": "a.conf" }),
    )
    .await;
    let (answer, request) = b
        .asked(
            "delete_file",
            json!({ "host": "web", "path": dir }),
            McpAnswer::Allow,
        )
        .await;
    assert!(!answer.is_error && request.destructive, "{}", answer.text);
    b.error("list_files", json!({ "host": "web", "path": dir }))
        .await;

    let source = ObserveSource {
        name: "metrics".into(),
        kind: SourceKind::Prometheus,
        url: "http://127.0.0.1:49090".into(),
        ..ObserveSource::default()
    };
    let source = store.save(&source).await.unwrap();
    let query =
        json!({ "source": "metrics", "signal": "metrics", "expression": "up", "minutes": 5 });
    b.error("query_source", query.clone()).await;
    b.grant(McpArea::Sources, &source.id, McpAccess::Read).await;
    let result = b.ok("query_source", query).await;
    assert!(result.contains("series"), "{result}");
    let last = b.last();
    assert_eq!(
        (last.target.as_str(), last.detail.as_str()),
        ("metrics", "up")
    );
}
