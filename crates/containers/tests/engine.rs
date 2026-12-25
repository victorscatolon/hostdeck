//! Real Docker and Podman. Docker is the one that runs `docker/compose.yml`, on Windows inside
//! WSL, and it may be in use: everything here has a name of its own and nothing else is touched.
#![allow(clippy::unwrap_used, clippy::panic)]
use hostdeck_containers::{Engine, StdioDial, detect_local, detect_wsl, wsl_distros};
use hostdeck_core::ErrorCode;
use hostdeck_core::containers::{
    ContainerAction, ContainerEngine, ContainerEngineState, ContainerEvent, ContainerHealth,
    ContainerItem, ContainerLogLine, ContainerOutcome, ContainerResourceKind, ContainerState,
    ContainerStats, ContainerStream,
};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

const LIMIT: Duration = Duration::from_secs(40);

fn distro() -> String {
    std::env::var("HOSTDECK_TEST_WSL").unwrap_or_else(|_| "Ubuntu-24.04".into())
}

/// Runs where Docker is.
fn there(args: &[&str]) -> (String, Vec<String>) {
    let mut all: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    if cfg!(windows) {
        let before = ["-d", &distro(), "-e"].map(String::from);
        all.splice(0..0, before);
        return ("wsl.exe".into(), all);
    }
    let program = all.remove(0);
    (program, all)
}

fn run(args: &[&str]) -> Result<String, String> {
    let (program, args) = there(args);
    let output = Command::new(program).args(args).output().unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
    if output.status.success() {
        Ok(text(&output.stdout))
    } else {
        Err(text(&output.stderr))
    }
}

/// An engine and what the test creates in it, removed at the end even if it fails.
struct Lab {
    engine: Engine,
    cli: Vec<String>,
    image: &'static str,
    name: String,
    own: Vec<(&'static str, String)>,
}

impl Lab {
    fn new(kind: ContainerEngine) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let (cli, image) = match kind {
            ContainerEngine::Docker => (vec!["docker".to_owned()], "busybox:1.37"),
            ContainerEngine::Podman => {
                let filter = "label=hostdeck.test=podman";
                let id = run(&["docker", "ps", "-q", "--filter", filter]).unwrap();
                let id = id
                    .lines()
                    .next()
                    .unwrap_or_else(|| panic!("start the service `podman` of docker/compose.yml"));
                let cli = ["docker", "exec", "-i", id, "podman"].map(String::from);
                (cli.to_vec(), "docker.io/library/busybox:1.37")
            }
        };
        let mut dial: Vec<&str> = cli.iter().map(String::as_str).collect();
        dial.extend(["system", "dial-stdio"]);
        let (program, args) = there(&dial);
        let next = NEXT.fetch_add(1, Ordering::SeqCst);
        let lab = Self {
            engine: Engine::new(Arc::new(StdioDial { program, args })),
            cli,
            image,
            name: format!("hostdeck-test-{}-{next}", std::process::id()),
            own: Vec::new(),
        };
        if lab.try_cli(&["image", "inspect", image]).is_err() {
            lab.cli(&["pull", "-q", image]);
        }
        lab
    }

    fn try_cli(&self, args: &[&str]) -> Result<String, String> {
        let mut all: Vec<&str> = self.cli.iter().map(String::as_str).collect();
        all.extend(args);
        run(&all)
    }

    fn cli(&self, args: &[&str]) -> String {
        self.try_cli(args)
            .unwrap_or_else(|e| panic!("{args:?}: {e}"))
    }

    fn own(&mut self, kind: &'static str, suffix: &str) -> String {
        let name = format!("{}-{suffix}", self.name);
        self.own.push((kind, name.clone()));
        name
    }

    /// `run -d` with a name of its own. Gives the id.
    fn start(&mut self, suffix: &str, options: &[&str], script: &str) -> String {
        let name = self.own("container", suffix);
        let mut args = vec!["run", "-d", "--name", &name];
        args.extend(options);
        args.extend([self.image, "sh", "-c", script]);
        let id = self.cli(&args);
        id.lines().last().unwrap().trim().to_owned()
    }

    async fn item(&self, id: &str) -> Option<ContainerItem> {
        let list = self.engine.list(&never()).await.unwrap();
        list.into_iter().find(|c| c.id == id)
    }

    async fn act(&self, ids: &[&String], action: ContainerAction) -> Vec<ContainerOutcome> {
        let ids: Vec<String> = ids.iter().map(|i| (*i).clone()).collect();
        let done = timeout(LIMIT, self.engine.act(&ids, action, &never())).await;
        let done = done.unwrap().unwrap();
        assert!(done.iter().map(|o| &o.id).eq(&ids));
        done
    }

    async fn works(&self, ids: &[&String], action: ContainerAction) {
        let done = self.act(ids, action).await;
        assert!(
            done.iter().all(|o| o.error.is_none()),
            "{action:?}: {done:?}"
        );
    }

    async fn logs(&self, id: &str, tail: u32) -> Vec<ContainerLogLine> {
        let (sender, mut receiver) = mpsc::channel(4);
        let cancel = never();
        let (result, lines) = tokio::join!(
            timeout(LIMIT, self.engine.logs(id, tail, sender, &cancel)),
            async {
                let mut lines = Vec::new();
                while let Some(batch) = receiver.recv().await {
                    lines.extend(batch);
                }
                lines
            }
        );
        result.unwrap().unwrap();
        lines
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        // Containers first: they use the others.
        for (kind, name) in &self.own {
            if *kind == "container" {
                let _ = self.try_cli(&["rm", "-f", name]);
            }
        }
        for (kind, name) in &self.own {
            match *kind {
                "container" => {}
                "image" => drop(self.try_cli(&["rmi", name])),
                other => drop(self.try_cli(&[other, "rm", name])),
            }
        }
    }
}

fn never() -> CancellationToken {
    CancellationToken::new()
}

const PATIENT: &str = "trap 'exit 0' TERM; while :; do sleep 0.2; done";

async fn follows_a_project(kind: ContainerEngine) {
    let mut lab = Lab::new(kind);
    let project = lab.name.clone();
    let engine = lab.engine.clone();
    let (sender, mut events) = mpsc::channel(64);
    let cancel = never();
    let stop = cancel.clone();
    let watching = tokio::spawn(async move { engine.watch(sender, &stop).await });
    let first = timeout(LIMIT, events.recv()).await.unwrap().unwrap();
    assert!(matches!(first, ContainerEvent::List { .. }));

    let label = |key: &str, value: &str| format!("com.docker.compose.{key}={value}");
    let project_label = label("project", &project);
    let mut ids = Vec::new();
    for (service, needs) in [("web", "db:service_started:false"), ("db", "")] {
        let (service_label, needs) = (label("service", service), label("depends_on", needs));
        let labels = ["-l", &project_label, "-l", &service_label, "-l", &needs];
        // The first one is busy, with half a core.
        let options = [&labels[..], &["--cpus", "0.5", "-m", "64m"]].concat();
        let script = if service == "web" {
            "trap 'exit 0' TERM; while :; do :; done"
        } else {
            PATIENT
        };
        ids.push(lab.start(service, &options, script));
    }
    let (web, db) = (ids[0].clone(), ids[1].clone());

    let (mut listed, mut busy, mut resources) = (false, None::<ContainerStats>, false);
    let wait = async {
        while !(listed && resources && busy.is_some()) {
            match events.recv().await.unwrap() {
                ContainerEvent::List { containers } => {
                    listed |= [&web, &db].iter().all(|id| {
                        containers.iter().any(|c| {
                            c.id == **id
                                && c.state == ContainerState::Running
                                && c.project.as_ref() == Some(&project)
                        })
                    });
                }
                ContainerEvent::Stats { stats } => {
                    let own = stats.into_iter().find(|s| s.id == web);
                    if let Some(own) = own.filter(|s| s.cpu_percent.is_some()) {
                        busy.get_or_insert(own);
                    }
                }
                ContainerEvent::Resources => resources = true,
            }
        }
    };
    timeout(LIMIT, wait).await.unwrap();
    let busy = busy.unwrap();
    let percent = busy.cpu_percent.unwrap();
    assert!((15.0..80.0).contains(&percent), "{percent}");
    assert_eq!(busy.memory_limit, Some(64 * 1024 * 1024));
    assert!((1..64 * 1024 * 1024).contains(&busy.memory_bytes));

    let detail = async |id: &str| lab.engine.inspect(id, &never()).await.unwrap();
    lab.works(&[&db, &web], ContainerAction::Stop).await;
    let (w, d) = (detail(&web).await, detail(&db).await);
    assert!(w.finished_at.unwrap() <= d.finished_at.unwrap());
    assert_eq!(w.exit_code, Some(0));
    // Already stopped.
    lab.works(&[&db, &web], ContainerAction::Stop).await;
    lab.works(&[&web, &db], ContainerAction::Start).await;
    let (w, d) = (detail(&web).await, detail(&db).await);
    assert!(d.started_at.unwrap() <= w.started_at.unwrap());
    assert_eq!((w.exit_code, w.finished_at), (None, None));
    lab.works(&[&web, &db], ContainerAction::Start).await;
    lab.works(&[&web, &db], ContainerAction::Restart).await;
    let (w2, d2) = (detail(&web).await, detail(&db).await);
    assert!(d2.started_at.unwrap() <= w2.started_at.unwrap());
    assert!(d2.started_at.unwrap() > w.started_at.unwrap());
    lab.works(&[&web], ContainerAction::Restart).await;

    let gently = ContainerAction::Remove { force: false };
    let kept = lab.act(&[&web], gently).await;
    assert_eq!(kept[0].error.as_ref().unwrap().code, ErrorCode::Conflict);
    assert_eq!(lab.item(&web).await.unwrap().state, ContainerState::Running);
    lab.works(&[&web, &db], ContainerAction::Remove { force: true })
        .await;
    let gone = lab.act(&[&web], ContainerAction::Start).await;
    assert_eq!(gone[0].error.as_ref().unwrap().code, ErrorCode::NotFound);

    let wait = async {
        loop {
            if let ContainerEvent::List { containers } = events.recv().await.unwrap()
                && !containers.iter().any(|c| c.id == web || c.id == db)
            {
                break;
            }
        }
    };
    timeout(LIMIT, wait).await.unwrap();
    cancel.cancel();
    timeout(LIMIT, watching).await.unwrap().unwrap().unwrap();
}

async fn reads_logs(kind: ContainerEngine) {
    let mut lab = Lab::new(kind);
    let script = "echo 'olá ação'; echo bad >&2; head -c 40000 /dev/zero | tr '\\0' x; echo; \
                  for i in 1 2 3; do sleep 0.5; echo line $i; done; printf end";
    let id = lab.start("logs", &[], script);
    let lines = lab.logs(&id, 100).await;
    let of = |stream| {
        let lines = lines.iter().filter(move |l| l.stream == stream);
        lines.map(|l| l.text.as_str()).collect::<Vec<_>>()
    };
    let long = "x".repeat(40_000);
    assert_eq!(
        of(ContainerStream::Stdout),
        ["olá ação", &long, "line 1", "line 2", "line 3", "end"]
    );
    assert_eq!(of(ContainerStream::Stderr), ["bad"]);
    assert!(lines.iter().all(|l| l.time.is_some()));
    // One that has already stopped also ends.
    let last = lab.logs(&id, 2).await;
    let last: Vec<_> = last.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(last, ["line 3", "end"]);
    assert!(lab.logs(&id, 0).await.is_empty());

    let id = lab.start("tty", &["-t"], "echo one; echo; echo dois é; sleep 1");
    let lines = lab.logs(&id, 100).await;
    let text: Vec<_> = lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(text, ["one", "", "dois é"]);

    let id = lab.start("quiet", &[], PATIENT);
    let (sender, _receiver) = mpsc::channel(1);
    let cancel = never();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        stop.cancel();
    });
    timeout(LIMIT, lab.engine.logs(&id, 10, sender, &cancel))
        .await
        .unwrap()
        .unwrap();
}

async fn shows_the_detail(kind: ContainerEngine) {
    let mut lab = Lab::new(kind);
    let volume = lab.own("volume", "data");
    let network = lab.own("network", "net");
    lab.cli(&["network", "create", &network]);
    let options = [
        "-e",
        "TOKEN=s3cret=x",
        "-v",
        &format!("{volume}:/data:ro"),
        "--network",
        &network,
        "--restart",
        "on-failure:3",
        "--expose",
        "9000",
        "--health-cmd",
        "true",
        "--health-interval",
        "1s",
        "-p",
        "127.0.0.1::8000",
    ];
    let id = lab.start("detail", &options, PATIENT);
    let detail = lab.engine.inspect(&id, &never()).await.unwrap();
    assert_eq!((&detail.id, &detail.image), (&id, &lab.image.to_owned()));
    assert_eq!(detail.command, ["sh", "-c", PATIENT]);
    assert!(detail.env.contains(&"TOKEN".to_owned()));
    assert!(!serde_json::to_string(&detail).unwrap().contains("s3cret"));
    let token = lab.engine.env(&id, "TOKEN", &never()).await.unwrap();
    assert_eq!(token, "s3cret=x");
    assert_eq!(detail.restart_policy, "on-failure");
    let mount = &detail.mounts[0];
    assert_eq!(
        (mount.source.as_str(), mount.target.as_str()),
        (volume.as_str(), "/data")
    );
    assert!(mount.read_only);
    assert_eq!(detail.networks[0].network, network);
    assert!(detail.networks[0].ip_address.is_some());
    assert!(detail.started_at.unwrap() >= detail.created_at);
    let item = lab.item(&id).await.unwrap();
    let port = item.ports.iter().find(|p| p.private_port == 8000).unwrap();
    assert_eq!(port.address.as_deref(), Some("127.0.0.1"));
    assert!(port.public_port.is_some());
    // Without systemd, Podman does not run the checks by itself.
    if kind == ContainerEngine::Podman {
        lab.cli(&["healthcheck", "run", &id]);
    }
    let healthy = async {
        while lab.item(&id).await.unwrap().health != Some(ContainerHealth::Healthy) {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    };
    timeout(LIMIT, healthy).await.unwrap();
    let missing = lab.engine.inspect("hostdeck-test-nothing", &never()).await;
    assert_eq!(missing.unwrap_err().code, ErrorCode::NotFound);
}

async fn removes_only_what_is_free(kind: ContainerEngine) {
    let mut lab = Lab::new(kind);
    let volume = lab.own("volume", "data");
    let network = lab.own("network", "net");
    lab.cli(&["network", "create", &network]);
    // An image of its own, with two names.
    let base = lab.start("base", &[], "echo own > /own");
    let (one, two) = (
        format!("{}-image:1", lab.name),
        format!("{}-image:2", lab.name),
    );
    lab.own.push(("image", one.clone()));
    lab.own.push(("image", two.clone()));
    lab.cli(&["wait", &base]);
    lab.cli(&["commit", &base, &one]);
    lab.cli(&["tag", &one, &two]);
    let user = lab.own("container", "user");
    let mount = format!("{volume}:/data");
    // It never runs: what it uses is in use anyway.
    let create = [
        "create",
        "--name",
        &user,
        "-v",
        &mount,
        "--network",
        &network,
        &two,
        "true",
    ];
    lab.cli(&create);

    let find = async || {
        let all = lab.engine.resources(&never()).await.unwrap();
        let image = all
            .images
            .into_iter()
            .find(|i| i.tags.iter().any(|t| t.contains(&one)));
        let volume = all.volumes.into_iter().find(|v| v.name == volume);
        let built_in = all.networks.iter().any(|n| n.built_in);
        assert!(built_in);
        let network = all.networks.into_iter().find(|n| n.name == network);
        (image, volume, network)
    };
    let (image, v, n) = find().await;
    let (image, v, n) = (image.unwrap(), v.unwrap(), n.unwrap());
    assert!(image.in_use && v.in_use && n.in_use);
    assert_eq!(image.tags.len(), 2);
    assert!(!n.built_in && image.size > 0 && image.created_at > 0 && v.created_at.is_some());
    let all = [
        (ContainerResourceKind::Image, image.id),
        (ContainerResourceKind::Volume, v.name),
        (ContainerResourceKind::Network, n.id),
    ];
    let remove = async |kind, id: &String| {
        let ids = std::slice::from_ref(id);
        let done = lab.engine.remove_resources(kind, ids, &never()).await;
        done.unwrap().remove(0).error
    };
    for (kind, id) in &all {
        let error = remove(*kind, id).await.unwrap();
        assert_eq!(error.code, ErrorCode::Conflict, "{kind:?}: {error}");
    }
    let (image, v, n) = find().await;
    assert_eq!(image.unwrap().tags.len(), 2);
    assert!(v.is_some() && n.is_some());

    // Removing the container keeps the volume.
    let own = lab.engine.list(&never()).await.unwrap();
    let id = &own.iter().find(|c| c.name == user).unwrap().id;
    lab.works(&[id], ContainerAction::Remove { force: false })
        .await;
    let (image, v, n) = find().await;
    assert!(!image.unwrap().in_use && !v.unwrap().in_use && !n.unwrap().in_use);
    for (kind, id) in &all {
        assert_eq!(remove(*kind, id).await, None, "{kind:?}");
    }
    assert_eq!(find().await, (None, None, None));
    let gone = remove(all[1].0, &all[1].1).await.unwrap();
    assert_eq!(gone.code, ErrorCode::NotFound);
}

macro_rules! on_both {
    ($($test:ident)*) => {
        mod docker {
            $(#[tokio::test(flavor = "multi_thread")]
            #[ignore = "requires docker/compose.yml"]
            async fn $test() { super::$test(super::ContainerEngine::Docker).await })*
        }
        mod podman {
            $(#[tokio::test(flavor = "multi_thread")]
            #[ignore = "requires docker/compose.yml"]
            async fn $test() { super::$test(super::ContainerEngine::Podman).await })*
        }
    };
}
on_both!(follows_a_project reads_logs shows_the_detail removes_only_what_is_free);

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn says_why_an_engine_does_not_answer() {
    let of = async |args: &[&str]| {
        let (program, args) = there(args);
        let engine = Engine::new(Arc::new(StdioDial { program, args }));
        let result = timeout(LIMIT, engine.version(&never())).await.unwrap();
        result.unwrap_err()
    };
    let off = [
        "env",
        "DOCKER_HOST=unix:///hostdeck-test.sock",
        "docker",
        "system",
        "dial-stdio",
    ];
    let error = of(&off).await;
    assert_eq!(error.code, ErrorCode::Network, "{error:?}");
    let error = of(&["hostdeck-test-missing", "system", "dial-stdio"]).await;
    assert_eq!(error.code, ErrorCode::Unsupported, "{error:?}");
    if cfg!(windows) {
        let args = [
            "-d",
            &distro(),
            "-u",
            "nobody",
            "-e",
            "docker",
            "system",
            "dial-stdio",
        ];
        let denied = StdioDial {
            program: "wsl.exe".into(),
            args: args.map(String::from).to_vec(),
        };
        let error = Engine::new(Arc::new(denied))
            .version(&never())
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::PermissionDenied, "{error:?}");
        let engine = StdioDial::wsl("hostdeck-test-missing", ContainerEngine::Docker);
        let error = Engine::new(Arc::new(engine))
            .version(&never())
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound, "{error:?}");
    }
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn finds_docker() {
    let local = timeout(LIMIT, detect_local(&never()))
        .await
        .unwrap()
        .unwrap();
    let found = if cfg!(windows) {
        let distros = wsl_distros(&never()).await.unwrap();
        let own = distros.iter().find(|d| d.name == distro()).unwrap();
        assert!(own.running);
        assert!(detect_wsl("hostdeck-test-missing", &never()).await.is_err());
        detect_wsl(&distro(), &never()).await.unwrap()
    } else {
        assert!(
            local
                .iter()
                .any(|f| f.local.is_some() && f.program.is_some())
        );
        local
    };
    let docker: Vec<_> = found
        .iter()
        .filter(|f| f.engine == ContainerEngine::Docker)
        .collect();
    assert_eq!(docker.len(), 1, "{found:?}");
    assert_eq!(docker[0].state, ContainerEngineState::Ready);
    assert!(docker[0].version.is_some());
}
