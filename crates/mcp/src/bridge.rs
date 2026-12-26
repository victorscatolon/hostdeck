//! The process an agent starts: speaks MCP on its standard input and output and passes the calls on
//! to the app that is open. It has no access to the vault of its own.
use crate::endpoint::Endpoint;
use crate::protocol::{self, Agent, Answer, PARSE_ERROR, Tools};
use crate::server::{AGENT, PATH};
use async_trait::async_trait;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use portopus_core::{Error, Result, new_id};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::task::{AbortHandle, JoinSet};

/// Time for what is running to finish after the agent closes the input.
const LAST_WAIT: Duration = Duration::from_secs(2);

const OFF: &str = "Portopus is not reachable: it is closed, or its MCP server is off. Ask the user to open Portopus, go to the \"AI agents\" page and press Start; then try again.";

struct App {
    dir: PathBuf,
}

#[async_trait]
impl Tools for App {
    async fn call(&self, agent: &Agent, tool: &str, arguments: Value) -> Answer {
        let failed = |text: String| Answer {
            text,
            is_error: true,
        };
        let Some(endpoint) = Endpoint::read(&self.dir) else {
            return failed(OFF.into());
        };
        let Ok(stream) = TcpStream::connect(("127.0.0.1", endpoint.port)).await else {
            return failed(OFF.into());
        };
        match forward(stream, &endpoint, agent, tool, arguments).await {
            Ok(Some(answer)) => answer,
            Ok(None) => failed(OFF.into()),
            Err(_) => failed(
                "Portopus closed the connection before answering. The action may or may not have been done: check before repeating it.".into(),
            ),
        }
    }
}

/// `None` when what answers at the port does not know the token: it is not the app of the file.
async fn forward(
    stream: TcpStream,
    endpoint: &Endpoint,
    agent: &Agent,
    tool: &str,
    arguments: Value,
) -> Result<Option<Answer>> {
    let broken = |e: hyper::Error| Error::internal(e.to_string());
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": tool, "arguments": arguments },
    });
    let name: String = agent
        .name
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .collect();
    let request = Request::post(PATH)
        .header(HOST, format!("127.0.0.1:{}", endpoint.port))
        .header(AUTHORIZATION, format!("Bearer {}", endpoint.token))
        .header(CONTENT_TYPE, "application/json")
        .header(AGENT, format!("{} {name}", agent.session))
        .body(Full::new(Bytes::from(body.to_string())))
        .map_err(|e| Error::internal(e.to_string()))?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(broken)?;
    let exchange = async {
        let response = sender.send_request(request).await.map_err(broken)?;
        let status = response.status();
        let body = response.into_body().collect().await.map_err(broken)?;
        Ok::<_, Error>((status, body.to_bytes()))
    };
    // Together, so that dropping this future closes the connection, which cancels the tool.
    let mut connection = std::pin::pin!(connection);
    let mut exchange = std::pin::pin!(exchange);
    let mut open = true;
    let (status, body) = loop {
        tokio::select! {
            done = &mut exchange => break done?,
            _ = &mut connection, if open => open = false,
        }
    };
    if matches!(
        status,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
    ) {
        return Ok(None);
    }
    let answer: Value = serde_json::from_slice(&body)?;
    let result = &answer["result"];
    let text = result["content"][0]["text"]
        .as_str()
        .or_else(|| answer["error"]["message"].as_str())
        .ok_or_else(|| Error::internal("the answer is not understood"))?;
    Ok(Some(Answer {
        text: text.to_owned(),
        is_error: result["isError"].as_bool().unwrap_or(true),
    }))
}

type Running = Arc<Mutex<HashMap<String, AbortHandle>>>;

fn write(message: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{message}").and_then(|()| out.flush());
}

/// `dir` is the data folder of the app. Ends when the agent closes the input.
pub fn bridge_main(dir: &Path) -> ExitCode {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build();
    let Ok(runtime) = runtime else {
        return ExitCode::FAILURE;
    };
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        let mut line = Vec::new();
        while input.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            if tx.send(std::mem::take(&mut line)).is_err() {
                return;
            }
        }
    });
    let app = App {
        dir: dir.to_owned(),
    };
    runtime.block_on(run(rx, Arc::new(app), write));
    ExitCode::SUCCESS
}

async fn run(
    mut lines: tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    tools: Arc<dyn Tools>,
    write: impl Fn(&Value) + Clone + Send + Sync + 'static,
) {
    let mut agent = Agent {
        name: "MCP".into(),
        session: new_id(),
    };
    let running = Running::default();
    let mut tasks = JoinSet::new();
    while let Some(line) = lines.recv().await {
        while tasks.try_join_next().is_some() {}
        let line = line.trim_ascii();
        if line.is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_slice::<Value>(line) else {
            write(&protocol::error(&Value::Null, PARSE_ERROR, "invalid JSON"));
            continue;
        };
        if let Some(name) = protocol::client_name(&message) {
            agent.name = name;
        }
        if message["method"] == "notifications/cancelled" {
            let id = message["params"]["requestId"].to_string();
            if let Some(task) = lock(&running).remove(&id) {
                task.abort();
            }
            continue;
        }
        let id = message.get("id").map(Value::to_string);
        let (agent, tools, write) = (agent.clone(), tools.clone(), write.clone());
        let (known, key) = (running.clone(), id.clone());
        // Held until the task is in the map, so that it does not leave before it enters.
        let mut entries = lock(&running);
        let task = tasks.spawn(async move {
            let reply = protocol::answer(&message, None, &agent, tools.as_ref()).await;
            if let Some(key) = key {
                lock(&known).remove(&key);
            }
            if let Some(reply) = reply {
                write(&reply.body);
            }
        });
        if let Some(id) = id {
            entries.insert(id, task);
        }
    }
    let _ = tokio::time::timeout(LAST_WAIT, async {
        while tasks.join_next().await.is_some() {}
    })
    .await;
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::tests::Echo;
    use crate::server::{Server, Tokens};

    fn call(id: u32) -> Vec<u8> {
        json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "list_access", "arguments": { "é": id } } })
            .to_string()
            .into_bytes()
    }

    async fn exchange(dir: &Path, lines: Vec<Vec<u8>>) -> Vec<Value> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        for line in lines {
            tx.send(line).unwrap();
        }
        drop(tx);
        let out = Arc::new(Mutex::new(Vec::new()));
        let kept = out.clone();
        let app = Arc::new(App { dir: dir.into() });
        run(rx, app, move |v| lock(&kept).push(v.clone())).await;
        let mut out = std::mem::take(&mut *lock(&out));
        out.sort_by_key(|v| v["id"].as_u64());
        out
    }

    #[tokio::test]
    async fn passes_the_calls_on_with_the_name_of_the_agent() {
        let dir = tempfile::tempdir().unwrap();
        let off = exchange(dir.path(), vec![call(1)]).await;
        assert_eq!(off[0]["result"]["isError"], true);
        assert!(
            off[0]["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Start")
        );

        let tokens = Tokens {
            user: "u".into(),
            bridge: "b".into(),
        };
        let server = Server::start(0, tokens, Arc::new(Echo)).await.unwrap();
        let endpoint = |token: &str| Endpoint {
            port: server.port(),
            token: token.into(),
        };
        endpoint("b").write(dir.path()).unwrap();
        let hello = br#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"claude-ai","version":"1"}}}"#;
        let out = exchange(
            dir.path(),
            vec![hello.to_vec(), b"\r\n".to_vec(), call(1), call(2)],
        )
        .await;
        assert_eq!(out.len(), 3);
        assert_eq!(out[0]["result"]["serverInfo"]["name"], "portopus");
        assert_eq!(
            out[2]["result"]["content"][0]["text"],
            r#"claude-ai|list_access|{"é":2}"#
        );
        assert_eq!(out[2]["result"]["isError"], false);

        // Left behind by another run of the app.
        endpoint("old").write(dir.path()).unwrap();
        let old = exchange(dir.path(), vec![call(1)]).await;
        assert!(
            old[0]["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Start")
        );
        let broken = exchange(dir.path(), vec![b"{".to_vec()]).await;
        assert_eq!(broken[0]["error"]["code"], PARSE_ERROR);
    }
}
