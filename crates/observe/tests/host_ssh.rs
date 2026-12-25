//! A real host: the SSH container (Alpine, without docker or systemd), through the `ssh` command.
#![allow(clippy::unwrap_used, clippy::panic)]
use async_trait::async_trait;
use hostdeck_core::observe::*;
use hostdeck_core::ssh::{BoxStream, RemoteProcess, SshChannels};
use hostdeck_core::{Error, ErrorCode, Result};
use hostdeck_observe::TelemetrySource;
use hostdeck_observe::host::HostSource;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::process::Command;

struct Ssh {
    key: PathBuf,
    ran: AtomicU32,
}

impl Ssh {
    fn new(test: &str) -> Arc<Self> {
        // `ssh` refuses a key that others can read, as it may be in the repository.
        let key =
            std::env::temp_dir().join(format!("hostdeck-observe-{}-{test}", std::process::id()));
        let original = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docker/sshd/id_test");
        let text = std::fs::read_to_string(original)
            .unwrap()
            .replace("\r\n", "\n");
        std::fs::write(&key, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        Arc::new(Self {
            key,
            ran: AtomicU32::new(0),
        })
    }
}

impl Ssh {
    /// Of its own, because the one of the user may have another key for this port.
    fn known_hosts(&self) -> PathBuf {
        self.key.with_extension("known_hosts")
    }
}

impl Drop for Ssh {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.key);
        let _ = std::fs::remove_file(self.known_hosts());
    }
}

fn port() -> String {
    ["HOSTDECK_TEST_SSH_PORT", "HOSTDECK_SSH_PORT"]
        .iter()
        .find_map(|name| std::env::var(name).ok())
        .unwrap_or_else(|| "42022".into())
}

#[async_trait]
impl SshChannels for Ssh {
    async fn open_subsystem(&self, _: &str) -> Result<BoxStream> {
        Err(Error::internal("not used"))
    }
    async fn open_tcp(&self, _: &str, _: u16) -> Result<BoxStream> {
        Err(Error::internal("not used"))
    }
    async fn exec(&self, command: &str) -> Result<RemoteProcess> {
        self.ran.fetch_add(1, Ordering::SeqCst);
        let mut child = Command::new("ssh")
            .args(["-F", "none", "-p", &port(), "-i"])
            .arg(&self.key)
            .args(["-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes"])
            .args(["-o", "StrictHostKeyChecking=no", "-o", "LogLevel=ERROR"])
            .args([
                "-o",
                &format!("UserKnownHostsFile={}", self.known_hosts().display()),
            ])
            .args(["deck@127.0.0.1", command])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let (stdin, stdout, stderr) = (
            child.stdin.take().unwrap(),
            child.stdout.take().unwrap(),
            child.stderr.take().unwrap(),
        );
        let (tx, exit) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let code = child.wait().await.ok().and_then(|s| s.code());
            let _ = tx.send(code.and_then(|c| u32::try_from(c).ok()));
        });
        Ok(RemoteProcess {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
            exit,
        })
    }
}

async fn ask(
    host: &HostSource,
    signal: Signal,
    preset: &str,
    service: &str,
) -> Result<QueryResult> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let to_ms = u64::try_from(now.as_millis()).unwrap();
    let range = TimeRange {
        from_ms: to_ms - 600_000,
        to_ms,
    };
    let query = ObserveQuery {
        signal,
        preset: preset.into(),
        filters: QueryFilters {
            service: service.into(),
            ..QueryFilters::default()
        },
        ..ObserveQuery::default()
    };
    host.query(&query, range, 200, 50).await
}

async fn series(host: &HostSource, preset: &str) -> Vec<Series> {
    match ask(host, Signal::Metrics, preset, "").await.unwrap() {
        QueryResult::Series { series } => series,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn reads_a_real_host() {
    let ssh = Ssh::new("reads");
    let host = HostSource::new(ssh.clone());
    let (cpu, memory, disk, load, network, uptime) = tokio::join!(
        series(&host, "cpu"),
        series(&host, "memory"),
        series(&host, "disk"),
        series(&host, "load"),
        series(&host, "network"),
        series(&host, "uptime"),
    );
    assert_eq!(ssh.ran.load(Ordering::SeqCst), 1);
    for one in cpu.iter().chain(&memory).chain(&disk) {
        let value = one.points[0].1.unwrap();
        assert!((0.0..=100.0).contains(&value), "{one:?}");
    }
    assert_eq!(disk[0].name, "/");
    assert_eq!((load.len(), network.len()), (3, 2));
    assert!(network[0].points[0].1.is_some());
    assert!(uptime[0].points[0].1.unwrap() > 0.0);
    println!("{cpu:?}\n{memory:?}\n{disk:?}\n{network:?}");

    tokio::time::sleep(Duration::from_millis(3200)).await;
    let cpu = series(&host, "cpu").await;
    assert_eq!(cpu[0].points.len(), 2, "the series grows");
    assert!(cpu[0].points[1].1.is_some());
    assert!(host.summary().await.unwrap().memory.unwrap() > 0.0);
    assert_eq!(ssh.ran.load(Ordering::SeqCst), 2);
    let info = host.test().await.unwrap();
    assert!(info.description.starts_with("Linux "), "{info:?}");

    let QueryResult::Table { rows, .. } =
        ask(&host, Signal::Metrics, "processes", "").await.unwrap()
    else {
        panic!()
    };
    println!("{rows:?}");
    let sshd = rows
        .iter()
        .find(|r| r[0].as_deref().unwrap().starts_with("sshd"));
    assert!(sshd.is_some_and(|r| r[3].as_deref() == Some("root")));
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn says_what_the_host_does_not_have() {
    let host = HostSource::new(Ssh::new("missing"));
    for (signal, preset, service, name) in [
        (Signal::Metrics, "containers", "", "docker"),
        (Signal::Metrics, "failedUnits", "", "systemd"),
        (Signal::Logs, "", "web", "docker"),
        (Signal::Logs, "", "unit:a'; echo x", "the systemd journal"),
        (Signal::Errors, "", "", "the systemd journal"),
    ] {
        let e = ask(&host, signal, preset, service).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported, "{e:?}");
        assert_eq!(e.message, format!("{name} is not installed on this host"));
    }
    assert!(host.resources("").await.unwrap().is_empty());
}
