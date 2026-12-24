#![allow(dead_code)]
use async_trait::async_trait;
use hostdeck_core::ssh::*;
use hostdeck_core::{Error, Result, Secret, new_id};
use hostdeck_ssh::*;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

pub const PORT: u16 = 42022;
pub const PASSWORD: &str = "deck-test";

#[derive(Default)]
pub struct Delegate {
    pub known: Mutex<HashMap<(String, u16), Vec<String>>>,
    pub confirmed: Mutex<Vec<HostKeyInfo>>,
    pub prompts: Mutex<Vec<AuthPrompt>>,
    pub answers: Mutex<Vec<Secret>>,
    pub reject: AtomicBool,
    pub confirm_delay_ms: AtomicUsize,
}

#[async_trait]
impl SshDelegate for Delegate {
    async fn known_keys(&self, address: &str, port: u16) -> Result<Vec<String>> {
        let known = self.known.lock().unwrap();
        Ok(known
            .get(&(address.into(), port))
            .cloned()
            .unwrap_or_default())
    }
    async fn confirm_new_key(&self, info: HostKeyInfo) -> Result<HostKeyDecision> {
        let delay = self.confirm_delay_ms.load(Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(delay as u64)).await;
        self.confirmed.lock().unwrap().push(info);
        Ok(if self.reject.load(Ordering::Relaxed) {
            HostKeyDecision::Reject
        } else {
            HostKeyDecision::Accept
        })
    }
    async fn remember_key(&self, info: HostKeyInfo) -> Result<()> {
        let mut known = self.known.lock().unwrap();
        known
            .entry((info.address, info.port))
            .or_default()
            .push(info.public_key);
        Ok(())
    }
    async fn answer_prompts(&self, prompt: AuthPrompt) -> Result<Vec<Secret>> {
        let answers = self.answers.lock().unwrap().clone();
        let n = prompt.prompts.len();
        self.prompts.lock().unwrap().push(prompt);
        if answers.is_empty() {
            return Err(Error::cancelled());
        }
        Ok(answers.into_iter().cycle().take(n).collect())
    }
}

pub fn target(port: u16, auth: Vec<SshAuth>) -> SshTarget {
    SshTarget {
        host_id: new_id(),
        label: "test".into(),
        address: "127.0.0.1".into(),
        port,
        username: "deck".into(),
        auth,
        jumps: vec![],
        keepalive_secs: 15,
        auto_reconnect: true,
    }
}

pub fn password() -> Vec<SshAuth> {
    vec![SshAuth::Password(Secret::new(PASSWORD))]
}

pub fn test_key() -> SshAuth {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docker/sshd/id_test");
    SshAuth::PrivateKey {
        pem: Secret::new(std::fs::read_to_string(path).unwrap()),
        passphrase: None,
    }
}

pub fn manager() -> (SshManager, Arc<Delegate>) {
    let delegate = Arc::new(Delegate::default());
    let options = SshOptions {
        reconnect_base: Duration::from_millis(100),
        ..SshOptions::default()
    };
    (
        SshManager::with_options(delegate.clone(), options),
        delegate,
    )
}

pub async fn connect(m: &SshManager, t: SshTarget) -> Result<SshConnection> {
    m.connect(t, &CancellationToken::new()).await
}

pub async fn run(c: &SshConnection, command: &str) -> String {
    let out = exec_collect(
        c,
        command,
        ExecOptions::default(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(
        out.exit_code,
        Some(0),
        "{command}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

pub async fn within<T>(secs: u64, what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(secs), f)
        .await
        .unwrap_or_else(|_| panic!("timed out: {what}"))
}

/// Our own TCP proxy: drops connections or refuses new ones, without touching the server.
pub struct Proxy {
    pub port: u16,
    pub accepted: Arc<AtomicUsize>,
    pub refuse: Arc<AtomicBool>,
    drop_all: Arc<Mutex<CancellationToken>>,
    _stop: tokio_util::sync::DropGuard,
}

impl Proxy {
    pub async fn new(upstream: u16) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepted = Arc::new(AtomicUsize::new(0));
        let refuse = Arc::new(AtomicBool::new(false));
        let drop_all = Arc::new(Mutex::new(CancellationToken::new()));
        let stop = CancellationToken::new();
        let (a, r, d, s) = (
            accepted.clone(),
            refuse.clone(),
            drop_all.clone(),
            stop.clone(),
        );
        tokio::spawn(async move {
            loop {
                let (mut client, _) = tokio::select! {
                    c = listener.accept() => c.unwrap(),
                    () = s.cancelled() => return,
                };
                if r.load(Ordering::Relaxed) {
                    continue;
                }
                a.fetch_add(1, Ordering::Relaxed);
                let cut = d.lock().unwrap().clone();
                tokio::spawn(async move {
                    let up = SocketAddr::from(([127, 0, 0, 1], upstream));
                    let mut server = TcpStream::connect(up).await.unwrap();
                    client.set_nodelay(true).unwrap();
                    server.set_nodelay(true).unwrap();
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut client, &mut server) => {}
                        () = cut.cancelled() => {}
                    }
                });
            }
        });
        Self {
            port,
            accepted,
            refuse,
            drop_all,
            _stop: stop.drop_guard(),
        }
    }

    pub fn cut(&self) {
        let old = std::mem::take(&mut *self.drop_all.lock().unwrap());
        old.cancel();
    }
}

/// Reads and acknowledges the output until `needle` appears.
pub async fn read_until(s: &TerminalSession, rx: &mut TerminalReceiver, needle: &str) -> String {
    let mut all = Vec::new();
    within(30, needle, async {
        while let Some(out) = rx.recv().await {
            if let TerminalOutput::Data(d) = out {
                s.ack(d.len());
                all.extend(d);
                // ConPTY asks for the cursor position and waits for the answer, which xterm.js
                // would give.
                if all.ends_with(b"\x1b[6n") {
                    s.write(b"\x1b[1;1R").await.unwrap();
                }
                let tail = all.len().saturating_sub(70_000);
                if String::from_utf8_lossy(&all[tail..]).contains(needle) {
                    return;
                }
            }
        }
        panic!(
            "output ended without {needle:?}: {}",
            String::from_utf8_lossy(&all)
        );
    })
    .await;
    String::from_utf8_lossy(&all).into_owned()
}
