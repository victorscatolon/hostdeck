//! The whole client against an engine that only exists in memory.
use crate::{Dial, Engine, LocalDial, detect_remote};
use async_trait::async_trait;
use portopus_core::containers::{
    ContainerAction, ContainerEngine, ContainerEngineState, ContainerEvent, ContainerHealth,
    ContainerResourceKind, ContainerState,
};
use portopus_core::ssh::{BoxStream, RemoteProcess, SshChannels};
use portopus_core::{ErrorCode, Result};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, duplex};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

enum Say {
    Json(u16, String),
    /// Chunks as they are sent, until the sender goes away.
    Stream(broadcast::Receiver<Vec<u8>>),
    /// Closes without answering.
    Die,
    Hang,
}

type Handler = dyn Fn(&str) -> Say + Send + Sync;

struct Fake {
    handler: Arc<Handler>,
    seen: Arc<Mutex<Vec<String>>>,
    dials: AtomicUsize,
    open: Arc<AtomicUsize>,
    most: Arc<AtomicUsize>,
}

const VERSION: &str = r#"{"Version":"29.1.3","ApiVersion":"1.52","MinAPIVersion":"1.44","Components":[{"Name":"Engine"}]}"#;

fn ok(body: &str) -> Say {
    Say::Json(200, body.into())
}

impl Fake {
    /// `handler` gets "GET /containers/json?all=1", without the version.
    fn new(handler: impl Fn(&str) -> Say + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            handler: Arc::new(handler),
            seen: Arc::default(),
            dials: AtomicUsize::new(0),
            open: Arc::default(),
            most: Arc::default(),
        })
    }
    fn seen(&self) -> Vec<String> {
        let seen = self.seen.lock().unwrap();
        seen.iter()
            .filter(|r| *r != "GET /version")
            .cloned()
            .collect()
    }
    fn connect(&self) -> DuplexStream {
        self.dials.fetch_add(1, Ordering::SeqCst);
        let now = self.open.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        let (client, server) = duplex(16 * 1024);
        let (handler, seen, open) = (self.handler.clone(), self.seen.clone(), self.open.clone());
        tokio::spawn(async move {
            serve(server, &*handler, &seen).await;
            open.fetch_sub(1, Ordering::SeqCst);
        });
        client
    }
}

async fn serve(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    handler: &Handler,
    seen: &Mutex<Vec<String>>,
) {
    loop {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            match stream.read_u8().await {
                Ok(byte) => head.push(byte),
                Err(_) => return,
            }
        }
        let head = String::from_utf8(head).unwrap();
        let line = head.lines().next().unwrap().replace("/v1.44", "");
        let request = line.trim_end_matches(" HTTP/1.1").to_owned();
        seen.lock().unwrap().push(request.clone());
        let say = if request == "GET /version" {
            ok(VERSION)
        } else {
            handler(&request)
        };
        match say {
            Say::Json(status, body) => {
                let length = body.len();
                let head = format!(
                    "HTTP/1.1 {status} X\r\nDate: Fri, 25 Dec 2026 08:12:28 GMT\r\nContent-Length: {length}\r\n\r\n"
                );
                let head = if status == 304 {
                    "HTTP/1.1 304 X\r\n\r\n".into()
                } else {
                    head
                };
                if stream.write_all((head + &body).as_bytes()).await.is_err() {
                    return;
                }
            }
            Say::Stream(mut chunks) => {
                let head = "HTTP/1.1 200 X\r\nTransfer-Encoding: chunked\r\n\r\n";
                let _ = stream.write_all(head.as_bytes()).await;
                while let Ok(chunk) = chunks.recv().await {
                    let mut bytes = format!("{:x}\r\n", chunk.len()).into_bytes();
                    bytes.extend(chunk);
                    bytes.extend(b"\r\n");
                    if stream.write_all(&bytes).await.is_err() {
                        return;
                    }
                }
                let _ = stream.write_all(b"0\r\n\r\n").await;
            }
            Say::Die => return,
            Say::Hang => {
                let _ = stream.read_u8().await;
                return;
            }
        }
    }
}

struct Shared(Arc<Fake>);

#[async_trait]
impl Dial for Shared {
    async fn dial(&self) -> Result<BoxStream> {
        Ok(Box::new(self.0.connect()))
    }
}

fn engine(fake: &Arc<Fake>) -> Engine {
    Engine::new(Arc::new(Shared(fake.clone())))
}

fn never() -> CancellationToken {
    CancellationToken::new()
}

fn strings(all: &[&str]) -> Vec<String> {
    all.iter().map(|s| (*s).to_owned()).collect()
}

fn service(id: &str, needs: &str) -> String {
    format!(
        r#"{{"Id":"{id}","State":"running","Labels":{{"com.docker.compose.project":"p","com.docker.compose.service":"{id}","com.docker.compose.depends_on":"{needs}"}}}}"#
    )
}

const LIST: &str = r#"[
 {"Id":"aa","Names":["/other/alias","/web"],"Image":"nginx","ImageID":"sha256:11","Created":1798186344,
  "Ports":[{"IP":"0.0.0.0","PrivatePort":80,"PublicPort":8080,"Type":"tcp"},{"PrivatePort":53,"Type":"udp"}],
  "Labels":{"com.docker.compose.project":"shop","com.docker.compose.service":"web"},
  "State":"running","Status":"Up 2 minutes (health: starting)",
  "NetworkSettings":{"Networks":{"shop_default":{"NetworkID":"n1"}}},
  "Mounts":[{"Type":"volume","Name":"data"},{"Type":"bind","Source":"/x"}]},
 {"Id":"bb","Names":null,"Image":"redis","ImageID":"sha256:22","Created":1798186345,"Ports":null,"Labels":null,
  "State":"exited","Status":"Exited (0) 3 hours ago","NetworkSettings":{"Networks":{"late":null}},"Mounts":null}]"#;

#[tokio::test]
async fn lists_and_reuses_the_connection() {
    let fake = Fake::new(|_| ok(LIST));
    let engine = engine(&fake);
    assert_eq!(engine.version(&never()).await.unwrap(), "29.1.3");
    engine.list(&never()).await.unwrap();
    let list = engine.list(&never()).await.unwrap();
    assert_eq!(fake.dials.load(Ordering::SeqCst), 1);
    let [redis, web] = &list[..] else {
        panic!("{list:?}")
    };
    assert_eq!((web.name.as_str(), redis.name.as_str()), ("web", "bb"));
    assert_eq!(web.health, Some(ContainerHealth::Starting));
    assert_eq!(web.project.as_deref(), Some("shop"));
    assert_eq!(web.created_at, 1_798_186_344_000);
    assert_eq!(web.ports[0].private_port, 53);
    assert_eq!(web.ports[0].address, None);
    assert_eq!(web.ports[1].public_port, Some(8080));
    assert_eq!(redis.state, ContainerState::Exited);
}

#[tokio::test]
async fn a_stale_connection_only_repeats_what_is_harmless() {
    let turn = AtomicUsize::new(0);
    let fake = Fake::new(move |request| {
        // The second request of the first connection finds it closed.
        if request.starts_with("POST") || turn.fetch_add(1, Ordering::SeqCst) == 1 {
            Say::Die
        } else {
            ok("[]")
        }
    });
    let engine = engine(&fake);
    engine.list(&never()).await.unwrap();
    engine.list(&never()).await.unwrap();
    assert_eq!(fake.dials.load(Ordering::SeqCst), 2);
    let ids = strings(&["aa"]);
    let done = engine.act(&ids, ContainerAction::Start, &never()).await;
    let error = done.unwrap()[0].error.clone().unwrap();
    assert_eq!(error.code, ErrorCode::Network);
    let posts = fake.seen().iter().filter(|r| r.starts_with("POST")).count();
    assert_eq!(posts, 1);
}

#[tokio::test]
async fn errors_have_the_code_that_the_interface_shows() {
    let fake = Fake::new(|request| match request {
        "GET /containers/gone/json" => Say::Json(404, r#"{"message":"No such container"}"#.into()),
        "GET /containers/denied/json" => Say::Json(403, "{}".into()),
        // Podman.
        "GET /containers/improper/json" => Say::Json(
            500,
            r#"{"cause":"container state improper","message":"it is running","response":500}"#
                .into(),
        ),
        "GET /containers/odd/json" => ok("<html>"),
        _ => Say::Json(500, r#"{"message":"boom"}"#.into()),
    });
    let engine = engine(&fake);
    for (id, code) in [
        ("gone", ErrorCode::NotFound),
        ("denied", ErrorCode::PermissionDenied),
        ("improper", ErrorCode::Conflict),
        ("odd", ErrorCode::Corrupted),
        ("other", ErrorCode::Internal),
        ("../../info", ErrorCode::InvalidInput),
    ] {
        let error = engine.inspect(id, &never()).await.unwrap_err();
        assert_eq!(error.code, code, "{id}: {error}");
    }
    assert!(!fake.seen().iter().any(|r| r.contains("info")));
}

#[tokio::test]
async fn a_project_follows_its_dependencies() {
    let all = format!(
        "[{},{},{}]",
        service("web", "api:service_started:true"),
        service("api", "db:service_healthy:true"),
        service("db", "")
    );
    let fake = Fake::new(move |request| match request {
        "GET /containers/json?all=1" => ok(&all),
        "POST /containers/api/start" => Say::Json(304, String::new()),
        r if r.starts_with("GET") => ok(r#"{"Config":{"StopTimeout":1}}"#),
        _ => Say::Json(200, String::new()),
    });
    let engine = engine(&fake);
    let ids = strings(&["web", "db", "api", "db"]);
    let posts = |fake: &Fake| -> Vec<String> {
        let mut seen = fake.seen.lock().unwrap();
        let all = seen.drain(..).filter(|r| r.starts_with("POST"));
        all.map(|r| r.replace("POST /containers/", "")).collect()
    };
    for (action, expected) in [
        (
            ContainerAction::Start,
            vec!["db/start", "api/start", "web/start"],
        ),
        (
            ContainerAction::Stop,
            vec!["web/stop", "api/stop", "db/stop"],
        ),
        (
            ContainerAction::Restart,
            vec![
                "web/stop",
                "api/stop",
                "db/stop",
                "db/start",
                "api/start",
                "web/start",
            ],
        ),
    ] {
        let done = engine.act(&ids, action, &never()).await.unwrap();
        assert_eq!(
            done.iter().map(|o| &o.id).collect::<Vec<_>>(),
            ids.iter().collect::<Vec<_>>()
        );
        assert!(done.iter().all(|o| o.error.is_none()), "{done:?}");
        assert_eq!(posts(&fake), expected);
    }
}

#[tokio::test]
async fn cancelling_does_not_wait_for_the_engine() {
    let fake = Fake::new(|_| Say::Hang);
    let engine = engine(&fake);
    for turn in 0..2 {
        let cancel = never();
        let stop = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            stop.cancel();
        });
        let work = async {
            if turn == 0 {
                engine.list(&cancel).await.map(|_| ())
            } else {
                let ids = strings(&["aa"]);
                engine
                    .act(&ids, ContainerAction::Stop, &cancel)
                    .await
                    .map(|_| ())
            }
        };
        let result = tokio::time::timeout(Duration::from_secs(5), work).await;
        assert_eq!(result.unwrap().unwrap_err().code, ErrorCode::Cancelled);
    }
}

async fn next(events: &mut mpsc::Receiver<ContainerEvent>) -> ContainerEvent {
    tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn watching_groups_the_changes_and_uses_few_connections() {
    let (events, _) = broadcast::channel::<Vec<u8>>(256);
    let count = Arc::new(AtomicUsize::new(0));
    let (source, lists) = (events.clone(), count.clone());
    let fake = Fake::new(move |request| {
        if request.starts_with("GET /events") {
            Say::Stream(source.subscribe())
        } else if request.starts_with("GET /containers/json") {
            let n = lists.fetch_add(1, Ordering::SeqCst);
            let one = |i| format!(r#"{{"Id":"{i}","State":"running","Status":"turn {n}"}}"#);
            ok(&format!(
                "[{}]",
                (0..20).map(one).collect::<Vec<_>>().join(",")
            ))
        } else if request.contains("/stats") {
            ok(
                r#"{"read":"2026-12-25T08:12:28Z","cpu_stats":{"cpu_usage":{"total_usage":1}},"memory_stats":{"usage":100,"limit":1000,"stats":{"inactive_file":30}}}"#,
            )
        } else {
            ok(r#"{"MemTotal":1000}"#)
        }
    });
    let engine = engine(&fake);
    let (sender, mut receiver) = mpsc::channel(8);
    let watching = tokio::spawn(async move { engine.watch(sender, &never()).await });
    assert!(matches!(
        next(&mut receiver).await,
        ContainerEvent::List { .. }
    ));
    let first = fake.seen();
    assert!(first[0].starts_with("GET /events"), "{first:?}");
    assert!(first[0].ends_with("&since=1798186348"), "{first:?}");
    let ContainerEvent::Stats { stats } = next(&mut receiver).await else {
        panic!("expected the use")
    };
    assert_eq!(stats.len(), 20);
    assert_eq!((stats[0].memory_bytes, stats[0].memory_limit), (70, None));
    let say = |kind: &str, action: &str| {
        let line = format!(r#"{{"Type":"{kind}","Action":"{action}","Actor":{{"ID":"1"}}}}"#);
        events.send((line + "\n").into_bytes()).unwrap();
    };
    let before = count.load(Ordering::SeqCst);
    for _ in 0..20 {
        say("container", "start");
        say("container", "exec_start: x");
        say("volume", "create");
    }
    let mut lists = 0;
    loop {
        match next(&mut receiver).await {
            ContainerEvent::List { .. } => lists += 1,
            ContainerEvent::Stats { .. } => {}
            ContainerEvent::Resources => break,
        }
    }
    assert_eq!((lists, count.load(Ordering::SeqCst) - before), (1, 1));
    assert!(fake.most.load(Ordering::SeqCst) <= 3);
    drop(receiver);
    let result = tokio::time::timeout(Duration::from_secs(5), watching).await;
    result.unwrap().unwrap().unwrap();
}

#[tokio::test]
async fn watching_fails_when_the_connection_drops() {
    let fake = Fake::new(|request| {
        if request.starts_with("GET /events") {
            let (sender, chunks) = broadcast::channel(1);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                drop(sender);
            });
            Say::Stream(chunks)
        } else {
            ok("[]")
        }
    });
    let (sender, _receiver) = mpsc::channel(8);
    let result = engine(&fake).watch(sender, &never()).await;
    assert_eq!(result.unwrap_err().code, ErrorCode::Network);
}

#[tokio::test]
async fn a_slow_reader_of_the_log_holds_the_engine_back() {
    let (chunks, _) = broadcast::channel::<Vec<u8>>(4096);
    let source = chunks.clone();
    let fake = Fake::new(move |request| {
        if request.contains("/logs?") {
            Say::Stream(source.subscribe())
        } else {
            ok(r#"{"Config":{"Tty":true}}"#)
        }
    });
    let engine = engine(&fake);
    let (sender, mut receiver) = mpsc::channel(1);
    let reading = tokio::spawn(async move { engine.logs("aa", 10, sender, &never()).await });
    while chunks.receiver_count() == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    for i in 0..2000 {
        let line = format!("2026-12-25T08:12:28Z {i} {}\n", "x".repeat(1000));
        chunks.send(line.into_bytes()).unwrap();
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(chunks.len() > 500, "{}", chunks.len());
    // The last sender, together with the one in the handler.
    drop(chunks);
    drop(fake);
    let mut lines = 0;
    while lines < 2000 {
        let batch = tokio::time::timeout(Duration::from_secs(5), receiver.recv()).await;
        let batch = batch.unwrap().unwrap();
        assert!(batch.len() <= 500);
        for line in batch {
            assert!(line.text.starts_with(&format!("{lines} ")));
            lines += 1;
        }
    }
    drop(receiver);
    reading.await.unwrap().unwrap();
}

#[tokio::test]
async fn an_image_loses_its_names_only_if_it_goes() {
    let fake = Fake::new(|request| match request {
        "GET /containers/json?all=1" => ok(LIST),
        "GET /images/sha256%3A11/json" => ok(r#"{"Id":"sha256:11","RepoTags":["nginx:1"]}"#),
        "GET /images/sha256%3A33/json" => {
            ok(r#"{"Id":"sha256:33","RepoTags":["a/x:1","h:5000/b:2"]}"#)
        }
        "GET /images/sha256%3A44/json" => ok(r#"{"Id":"sha256:44","RepoTags":["c:1","d:2"]}"#),
        "DELETE /images/d%3A2" => Say::Json(409, r#"{"message":"has children"}"#.into()),
        "DELETE /images/sha256%3A33" => Say::Json(404, "{}".into()),
        _ => ok("{}"),
    });
    let ids = strings(&["sha256:11", "sha256:33", "sha256:44"]);
    let done = engine(&fake)
        .remove_resources(ContainerResourceKind::Image, &ids, &never())
        .await
        .unwrap();
    let codes: Vec<_> = done
        .iter()
        .map(|o| o.error.as_ref().map(|e| e.code))
        .collect();
    let conflict = Some(ErrorCode::Conflict);
    assert_eq!(codes, [conflict, None, conflict]);
    let mut changes = fake.seen();
    changes.retain(|r| !r.starts_with("GET"));
    assert_eq!(
        changes,
        [
            "DELETE /images/a/x%3A1",
            "DELETE /images/h%3A5000/b%3A2",
            "DELETE /images/sha256%3A33",
            "DELETE /images/c%3A1",
            "DELETE /images/d%3A2",
            "POST /images/sha256%3A44/tag?repo=c&tag=1",
        ]
    );
}

#[tokio::test]
async fn resources_in_use_or_built_in_stay() {
    let fake = Fake::new(|request| match request {
        "GET /containers/json?all=1" => ok(LIST),
        "GET /images/json" => ok(
            r#"[{"Id":"sha256:22","RepoTags":["<none>:<none>"],"Size":5},
            {"Id":"sha256:55","RepoTags":null,"Size":-1,"Created":-62135596800}]"#,
        ),
        "GET /volumes" => ok(r#"{"Volumes":[{"Name":"data","Labels":null},
            {"Name":"free","CreatedAt":"2026-12-25T05:12:23-03:00"}]}"#),
        "GET /networks" => ok(
            r#"[{"Name":"bridge","Id":"n0"},{"Name":"shop_default","Id":"n1"},
            {"Name":"late","Id":"n2"},{"Name":"old","Id":"n3"}]"#,
        ),
        "GET /networks/n0" => ok(r#"{"Name":"bridge","Id":"n0"}"#),
        "GET /networks/n2" => ok(r#"{"Name":"late","Id":"n2"}"#),
        "GET /networks/n3" => ok(r#"{"Name":"old","Id":"n3"}"#),
        _ => Say::Json(204, String::new()),
    });
    let engine = engine(&fake);
    let all = engine.resources(&never()).await.unwrap();
    let images: Vec<_> = all
        .images
        .iter()
        .map(|i| (i.in_use, i.created_at))
        .collect();
    assert_eq!(images, [(true, 0), (false, 0)]);
    assert!(all.images.iter().all(|i| i.tags.is_empty()));
    let volumes: Vec<_> = all.volumes.iter().map(|v| v.in_use).collect();
    assert_eq!(volumes, [true, false]);
    let networks: Vec<_> = all
        .networks
        .iter()
        .map(|n| (n.name.as_str(), n.in_use, n.built_in))
        .collect();
    assert_eq!(
        networks,
        [
            ("bridge", false, true),
            ("late", true, false),
            ("old", false, false),
            ("shop_default", true, false)
        ]
    );
    for (kind, ids) in [
        (ContainerResourceKind::Network, ["n0", "n2", "n3"]),
        (ContainerResourceKind::Volume, ["data", "a/b", "free"]),
    ] {
        let done = engine
            .remove_resources(kind, &strings(&ids), &never())
            .await;
        let failed: Vec<_> = done.unwrap().iter().map(|o| o.error.is_some()).collect();
        assert_eq!(failed, [true, true, false], "{kind:?}");
    }
    let mut deleted = fake.seen();
    deleted.retain(|r| r.starts_with("DELETE"));
    assert_eq!(deleted, ["DELETE /networks/n3", "DELETE /volumes/free"]);
}

#[tokio::test]
async fn the_detail_never_has_the_values_of_the_variables() {
    let fake = Fake::new(|_| {
        ok(
            r#"{"Id":"aa","Name":"/web","Path":"sh","Args":["-c","x"],"Created":"2026-12-25T08:12:28Z",
        "State":{"Running":false,"ExitCode":137,"StartedAt":"2026-12-25T08:12:29Z","FinishedAt":"0001-01-01T00:00:00Z"},
        "Config":{"Env":["TOKEN=s3cret=","EMPTY="],"Image":"nginx"},
        "HostConfig":{"RestartPolicy":{"Name":""},"Tmpfs":{"/run":"ro,size=1m"}},
        "Mounts":[{"Type":"volume","Name":"data","Source":"/var/lib","Destination":"/data","RW":true}],
        "NetworkSettings":{"Networks":{"n":{"IPAddress":"","GlobalIPv6Address":"fd00::2"}}}}"#,
        )
    });
    let engine = engine(&fake);
    let detail = engine.inspect("aa", &never()).await.unwrap();
    assert!(!serde_json::to_string(&detail).unwrap().contains("s3cret"));
    assert_eq!(detail.env, ["EMPTY", "TOKEN"]);
    assert_eq!(detail.command, ["sh", "-c", "x"]);
    assert_eq!((detail.exit_code, detail.finished_at), (Some(137), None));
    assert_eq!(detail.restart_policy, "no");
    assert_eq!(detail.mounts[0].source, "data");
    assert!(detail.mounts[1].read_only);
    assert_eq!(detail.networks[0].ip_address.as_deref(), Some("fd00::2"));
    let value = engine.env("aa", "TOKEN", &never()).await.unwrap();
    assert_eq!(value, "s3cret=");
    let error = engine.env("aa", "NOPE", &never()).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::NotFound);
}

/// Host with the programs in `programs`. Docker answers and Podman is off.
struct Host {
    fake: Arc<Fake>,
    programs: &'static str,
    ended: mpsc::UnboundedSender<()>,
}

#[async_trait]
impl SshChannels for Host {
    async fn open_subsystem(&self, _: &str) -> Result<BoxStream> {
        unreachable!()
    }
    async fn open_tcp(&self, _: &str, _: u16) -> Result<BoxStream> {
        unreachable!()
    }
    async fn exec(&self, command: &str) -> Result<RemoteProcess> {
        assert!(command.starts_with("sh -c '") && command.matches('\'').count() == 2);
        let (exit, code) = oneshot::channel();
        let process = |stdin, stdout, stderr: &'static str| RemoteProcess {
            stdin,
            stdout,
            stderr: Box::new(stderr.as_bytes()),
            exit: code,
        };
        if command.contains("dial-stdio") && command.contains("exec docker") {
            let (stdout, stdin) = tokio::io::split(self.fake.connect());
            let ended = self.ended.clone();
            let mut exit = exit;
            tokio::spawn(async move {
                exit.closed().await;
                let _ = ended.send(());
            });
            return Ok(process(Box::new(stdin), Box::new(stdout), "warning"));
        }
        let _ = exit.send(Some(125));
        let (stdout, stderr) = if command.contains("dial-stdio") {
            (
                "",
                "dial unix /run/user/1/podman.sock: connect: no such file or directory",
            )
        } else {
            (self.programs, "")
        };
        Ok(process(
            Box::new(tokio::io::sink()),
            Box::new(stdout.as_bytes()),
            stderr,
        ))
    }
}

#[tokio::test]
async fn detects_a_host_and_leaves_nothing_running() {
    let (ended, mut gone) = mpsc::unbounded_channel();
    let mut host = Host {
        fake: Fake::new(|_| Say::Die),
        programs: "portopus:docker:Docker version 29\nportopus:podman:podman version 5\nportopus:end\n",
        ended,
    };
    let found = detect_remote(&host, &never()).await.unwrap();
    let states: Vec<_> = found.iter().map(|f| (f.engine, f.state)).collect();
    assert_eq!(
        states,
        [
            (ContainerEngine::Docker, ContainerEngineState::Ready),
            (ContainerEngine::Podman, ContainerEngineState::Stopped)
        ]
    );
    assert_eq!(found[0].version.as_deref(), Some("29.1.3"));
    tokio::time::timeout(Duration::from_secs(5), gone.recv())
        .await
        .unwrap();
    host.programs = "portopus:end\n";
    assert!(detect_remote(&host, &never()).await.unwrap().is_empty());
    host.programs = "";
    assert!(detect_remote(&host, &never()).await.is_err());
}

#[tokio::test]
async fn reaches_a_service_of_this_computer() {
    let name = format!("portopus-containers-{}", std::process::id());
    let local = |path: &str| Engine::new(Arc::new(LocalDial { path: path.into() }));
    #[cfg(windows)]
    let path = format!("//./pipe/{name}");
    #[cfg(unix)]
    let path = format!("{}/{name}", std::env::temp_dir().display());
    let off = local(&path).version(&never()).await.unwrap_err();
    assert_eq!(off.code, ErrorCode::Network);

    #[cfg(windows)]
    {
        use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};
        let first = ServerOptions::new().create(&path).unwrap();
        // It takes the only instance, so the next one has to wait.
        let _busy = ClientOptions::new().open(&path).unwrap();
        let next = path.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let pipe = ServerOptions::new().create(&next).unwrap();
            pipe.connect().await.unwrap();
            serve(pipe, &|_| Say::Die, &Mutex::default()).await;
            drop(first);
        });
        let far = local("//server/pipe/docker").version(&never()).await;
        assert_eq!(far.unwrap_err().code, ErrorCode::InvalidInput);
    }
    #[cfg(unix)]
    {
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            serve(socket, &|_| Say::Die, &Mutex::default()).await;
        });
    }
    let version = local(&path).version(&never()).await;
    #[cfg(unix)]
    std::fs::remove_file(&path).unwrap();
    assert_eq!(version.unwrap(), "29.1.3");
}
