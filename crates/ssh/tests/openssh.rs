//! Against the real OpenSSH of `docker/compose.yml`.
// The helper functions stay outside `#[test]`, where clippy does not apply the exception for tests.
#![allow(clippy::unwrap_used, clippy::panic)]
mod common;
use common::*;
use hostdeck_core::model::{Forward, ForwardKind};
use hostdeck_core::ssh::*;
use hostdeck_core::{ErrorCode, Secret, new_id};
use hostdeck_ssh::*;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

const OTHER_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIA6rWI3G1sz07DnfFlrouTcysQlj2P+jpNSOEWD9OJ3X";

// ---------------------------------------------------------------- authentication

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn password_and_key() {
    for auth in [password(), vec![test_key()]] {
        let (m, d) = manager();
        let c = connect(&m, target(PORT, auth)).await.unwrap();
        assert_eq!(run(&c, "whoami").await, "deck");
        assert_eq!(d.confirmed.lock().unwrap().len(), 1);
        assert!(d.prompts.lock().unwrap().is_empty());
    }
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn keyboard_interactive() {
    let (m, d) = manager();
    d.answers.lock().unwrap().push(Secret::new(PASSWORD));
    let c = connect(&m, target(PORT, vec![SshAuth::KeyboardInteractive]))
        .await
        .unwrap();
    assert_eq!(run(&c, "whoami").await, "deck");
    let prompts = d.prompts.lock().unwrap();
    assert!(!prompts[0].prompts[0].echo);
    assert_eq!(prompts[0].host_label, "test");
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn cancelled_prompt_aborts() {
    let (m, _) = manager();
    let e = connect(&m, target(PORT, vec![SshAuth::KeyboardInteractive]))
        .await
        .err()
        .unwrap();
    assert_eq!(e.code, ErrorCode::Cancelled);
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn agent() {
    use russh::keys::agent::{client::AgentClient, server};
    #[cfg(windows)]
    let path = {
        use tokio::net::windows::named_pipe::ServerOptions;
        let path = format!(r"\\.\pipe\hostdeck-test-{}", new_id());
        let first = ServerOptions::new().create(&path).unwrap();
        let name = path.clone();
        let pipes = futures::stream::unfold(first, move |pipe| {
            let name = name.clone();
            async move {
                pipe.connect().await.unwrap();
                Some((Ok(pipe), ServerOptions::new().create(&name).unwrap()))
            }
        });
        tokio::spawn(server::serve(Box::pin(pipes), ()));
        path
    };
    #[cfg(unix)]
    let path = {
        let path = std::env::temp_dir().join(format!("hostdeck-{}", new_id()));
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let conns = futures::stream::unfold(listener, |l| async move {
            Some((l.accept().await.map(|(s, _)| s), l))
        });
        tokio::spawn(server::serve(Box::pin(conns), ()));
        path.into_os_string()
    };
    #[cfg(windows)]
    let mut client = AgentClient::connect_named_pipe(&path).await.unwrap();
    #[cfg(unix)]
    let mut client = AgentClient::connect_uds(&path).await.unwrap();

    let d = std::sync::Arc::new(Delegate::default());
    let options = SshOptions {
        agent_path: Some(path.into()),
        ..SshOptions::default()
    };
    let m = SshManager::with_options(d, options);
    // Empty: explains and fails.
    let e = connect(&m, target(PORT, vec![SshAuth::Agent]))
        .await
        .err()
        .unwrap();
    assert_eq!(e.code, ErrorCode::AuthFailed);
    assert!(e.message.contains("no usable key"), "{e}");

    let SshAuth::PrivateKey { pem, .. } = test_key() else {
        unreachable!()
    };
    let key = russh::keys::decode_secret_key(pem.expose(), None).unwrap();
    client.add_identity(&key, &[]).await.unwrap();
    let c = connect(&m, target(PORT, vec![SshAuth::Agent]))
        .await
        .unwrap();
    assert_eq!(run(&c, "whoami").await, "deck");
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn failure_lists_accepted_methods_and_order_falls_through() {
    let (m, _) = manager();
    let wrong = SshAuth::Password(Secret::new("wrong-xyz"));
    let e = connect(&m, target(PORT, vec![wrong.clone()]))
        .await
        .err()
        .unwrap();
    assert_eq!(e.code, ErrorCode::AuthFailed);
    let detail = e.detail.clone().unwrap();
    for method in ["publickey", "password", "keyboard-interactive"] {
        assert!(detail.contains(method), "{detail}");
    }
    assert!(!format!("{e:?}").contains("wrong-xyz"));
    let c = connect(&m, target(PORT, vec![wrong, test_key()]))
        .await
        .unwrap();
    assert_eq!(run(&c, "whoami").await, "deck");
}

/// An extra sshd, without root and on its own port inside the container, with the test's keys and
/// rules.
struct PrivateSshd {
    dir: String,
    port: u16,
    admin: SshConnection,
}

impl PrivateSshd {
    async fn start(admin: &SshConnection, extra: &str) -> Self {
        let dir = format!("/tmp/hd-{}", new_id());
        let port = 20000 + (u16::from_str_radix(&dir[dir.len() - 4..], 16).unwrap() % 20000);
        run(
            admin,
            &format!(
                "mkdir -p {dir} && cd {dir} && ssh-keygen -q -t rsa -b 2048 -N 'secret phrase' -f rsa && \
                 ssh-keygen -q -t ed25519 -N '' -f host_ed && ssh-keygen -q -t ecdsa -N '' -f host_ec && \
                 cp rsa.pub auth && printf '%s\\n' 'Port {port}' 'ListenAddress 127.0.0.1' \
                 'HostKey {dir}/host_ed' 'HostKey {dir}/host_ec' 'AuthorizedKeysFile {dir}/auth' \
                 'StrictModes no' 'PidFile {dir}/pid' {extra} > conf && /usr/sbin/sshd -f conf"
            ),
        )
        .await;
        Self {
            dir,
            port,
            admin: admin.clone(),
        }
    }
    async fn target(&self, passphrase: &str) -> SshTarget {
        let pem = run(&self.admin, &format!("cat {}/rsa", self.dir)).await;
        let mut t = target(
            self.port,
            vec![SshAuth::PrivateKey {
                pem: Secret::new(pem + "\n"),
                passphrase: (!passphrase.is_empty()).then(|| Secret::new(passphrase)),
            }],
        );
        t.jumps = vec![target(PORT, password())];
        t
    }
    async fn stop(self) {
        run(
            &self.admin,
            &format!("kill $(cat {0}/pid); rm -rf {0}", self.dir),
        )
        .await;
    }
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn rsa_with_passphrase_uses_sha2() {
    let (m, _) = manager();
    let admin = connect(&m, target(PORT, password())).await.unwrap();
    let sshd = PrivateSshd::start(
        &admin,
        "'PubkeyAcceptedAlgorithms rsa-sha2-512,rsa-sha2-256'",
    )
    .await;
    let ok = connect(&m, sshd.target("secret phrase").await).await;
    let wrong = connect(&m, sshd.target("other").await).await;
    let none = connect(&m, sshd.target("").await).await;
    let who = match &ok {
        Ok(c) => run(c, "whoami").await,
        Err(e) => format!("{e:?}"),
    };
    sshd.stop().await;
    assert_eq!(who, "deck");
    let wrong = wrong.err().unwrap();
    assert_eq!(wrong.code, ErrorCode::AuthFailed);
    assert!(wrong.message.contains("wrong passphrase"), "{wrong}");
    assert!(none.err().unwrap().message.contains("passphrase required"));
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn server_without_x11_still_opens_the_terminal() {
    let (m, _) = manager();
    let admin = connect(&m, target(PORT, password())).await.unwrap();
    let sshd = PrivateSshd::start(&admin, "'X11Forwarding no'").await;
    let c = connect(&m, sshd.target("secret phrase").await).await;
    let options = TerminalOptions {
        x11: Some(X11Server::new("localhost:0", None)),
        ..Default::default()
    };
    let (s, mut rx) = c.unwrap().open_terminal(options).await.unwrap();
    read_until(&s, &mut rx, "the server refused").await;
    s.write(b"echo fi''m\r").await.unwrap();
    read_until(&s, &mut rx, "fim").await;
    sshd.stop().await;
}

// ---------------------------------------------------------------- server key

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn changed_key_is_blocked_without_asking() {
    let (m, d) = manager();
    d.known
        .lock()
        .unwrap()
        .insert(("127.0.0.1".into(), PORT), vec![OTHER_KEY.into()]);
    let e = connect(&m, target(PORT, password())).await.err().unwrap();
    assert_eq!(e.code, ErrorCode::HostKeyChanged);
    assert_eq!(e.detail.unwrap().matches("SHA256:").count(), 2);
    assert!(d.confirmed.lock().unwrap().is_empty());
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn rejected_key_does_not_connect_and_accepted_key_is_remembered() {
    let (m, d) = manager();
    d.reject.store(true, Ordering::Relaxed);
    let e = connect(&m, target(PORT, password())).await.err().unwrap();
    assert_eq!(e.code, ErrorCode::HostKeyUnknown);
    assert!(d.known.lock().unwrap().is_empty());
    d.reject.store(false, Ordering::Relaxed);
    for _ in 0..2 {
        connect(&m, target(PORT, password())).await.unwrap();
    }
    assert_eq!(
        d.confirmed.lock().unwrap().len(),
        2,
        "the second connection does not ask"
    );
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn known_algorithm_is_preferred_and_others_are_blocked() {
    let (m, d) = manager();
    let admin = connect(&m, target(PORT, password())).await.unwrap();
    let sshd = PrivateSshd::start(&admin, "").await;
    let key = |k: &str| format!("cat {}/{k}.pub", sshd.dir);
    let (ec, ed) = (
        run(&admin, &key("host_ec")).await,
        run(&admin, &key("host_ed")).await,
    );
    let place = ("127.0.0.1".to_owned(), sshd.port);
    let set = |k: String| d.known.lock().unwrap().insert(place.clone(), vec![k]);
    // Only the ECDSA one is known: without reordering, the negotiation would choose Ed25519.
    set(ec.clone());
    let known = connect(&m, sshd.target("secret phrase").await)
        .await
        .map(|_| ());
    // Known RSA, which the server does not have: blocks, without asking.
    set(run(&admin, &key("rsa")).await);
    let other = connect(&m, sshd.target("secret phrase").await).await.err();
    let asked = d
        .confirmed
        .lock()
        .unwrap()
        .iter()
        .any(|i| i.port == sshd.port);
    sshd.stop().await;
    known.unwrap();
    assert_eq!(other.unwrap().code, ErrorCode::HostKeyChanged);
    assert!(!asked);
    assert!(ed.starts_with("ssh-ed25519"));
}

// ---------------------------------------------------------------- pool, jumps and cancellation

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn jump_host_verifies_every_hop() {
    let (m, d) = manager();
    let mut t = target(22, vec![test_key()]);
    t.address = "ssh-inner".into();
    t.label = "internal".into();
    t.jumps = vec![target(PORT, password())];
    let c = connect(&m, t.clone()).await.unwrap();
    let outer = connect(&m, target(PORT, password())).await.unwrap();
    assert_ne!(run(&c, "hostname").await, run(&outer, "hostname").await);
    let hops: Vec<String> = d
        .confirmed
        .lock()
        .unwrap()
        .iter()
        .map(|i| i.address.clone())
        .collect();
    assert_eq!(hops, ["127.0.0.1", "ssh-inner"]);
    m.disconnect_all().await;
    // Changed key on the second jump.
    d.known
        .lock()
        .unwrap()
        .insert(("ssh-inner".into(), 22), vec![OTHER_KEY.into()]);
    let e = connect(&m, t).await.err().unwrap();
    assert_eq!(e.code, ErrorCode::HostKeyChanged);
    assert!(e.message.starts_with("internal: "), "{e}");
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn concurrent_opens_share_one_connection() {
    let proxy = Proxy::new(PORT).await;
    let (m, d) = manager();
    let mut events = m.subscribe();
    let t = target(proxy.port, password());
    let all = futures::future::join_all((0..20).map(|_| connect(&m, t.clone()))).await;
    assert!(all.iter().all(Result::is_ok));
    assert_eq!(proxy.accepted.load(Ordering::Relaxed), 1);
    assert_eq!(d.confirmed.lock().unwrap().len(), 1);
    let latency = within(5, "latency", async {
        loop {
            let info = events.recv().await.unwrap();
            if let Some(ms) = info.latency_ms {
                assert_eq!(info.state, ConnectionState::Connected);
                break ms;
            }
        }
    })
    .await;
    assert!(latency < 1000);
    assert_eq!(m.connections().len(), 1);

    m.disconnect(&t.host_id).await;
    assert!(m.connections().is_empty());
    let c = all.into_iter().next().unwrap().unwrap();
    assert_eq!(
        c.info().state,
        ConnectionState::Disconnected { reason: None }
    );
    assert_eq!(
        c.exec("true").await.err().unwrap().code,
        ErrorCode::Cancelled
    );
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn cancelling_one_waiter_keeps_the_others() {
    let (m, d) = manager();
    d.confirm_delay_ms.store(1000, Ordering::Relaxed);
    let t = target(PORT, password());
    let cancel = CancellationToken::new();
    let (first, second, ()) = tokio::join!(
        m.connect(t.clone(), &cancel),
        connect(&m, t.clone()),
        async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            cancel.cancel();
        }
    );
    assert_eq!(first.err().unwrap().code, ErrorCode::Cancelled);
    second.unwrap();
    m.disconnect_all().await;
    // With nobody waiting, the attempt dies.
    let t = target(PORT, password());
    d.known.lock().unwrap().clear();
    let r = tokio::time::timeout(Duration::from_millis(300), connect(&m, t)).await;
    assert!(r.is_err());
    assert!(m.connections().is_empty());
}

// ---------------------------------------------------------------- exec

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn exec_streams_and_limits() {
    let (m, _) = manager();
    let c = connect(&m, target(PORT, password())).await.unwrap();
    let none = CancellationToken::new();
    let out = exec_collect(
        &c,
        "cat; echo error >&2; exit 7",
        ExecOptions {
            stdin: b"input".to_vec(),
            ..ExecOptions::default()
        },
        &none,
    )
    .await
    .unwrap();
    assert_eq!(out.stdout, b"input");
    assert_eq!(out.stderr, b"error\n");
    assert_eq!(out.exit_code, Some(7));

    let big = ExecOptions {
        max_output: 100_000,
        ..ExecOptions::default()
    };
    let out = exec_collect(&c, "yes", big, &none).await.unwrap();
    assert!(out.truncated && out.stdout.len() == 100_000);

    // Small echo: WSL's localhost relay hangs with volume in both directions, even with the native
    // `ssh`. Volume is tested in `offline.rs`.
    let data: Vec<u8> = (0..500_000u32).map(|i| (i % 251) as u8).collect();
    let echo = ExecOptions {
        stdin: data.clone(),
        max_output: 10_000_000,
        ..ExecOptions::default()
    };
    assert_eq!(
        exec_collect(&c, "cat", echo, &none).await.unwrap().stdout,
        data
    );

    let slow = ExecOptions {
        timeout: Duration::from_millis(500),
        ..ExecOptions::default()
    };
    // The sleep time is unique: it serves to find the process and prove it was ended.
    let seconds = 100_000 + std::process::id();
    let e = exec_collect(&c, &format!("exec sleep {seconds}"), slow, &none)
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Timeout);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        run(&c, &format!("ps | grep -c '[s]leep {seconds}' || true")).await,
        "0"
    );

    let cancel = CancellationToken::new();
    cancel.cancel();
    let e = exec_collect(&c, "true", ExecOptions::default(), &cancel)
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Cancelled);
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn subsystem_opens() {
    let (m, _) = manager();
    let c = connect(&m, target(PORT, password())).await.unwrap();
    let mut sftp = c.open_subsystem("sftp").await.unwrap();
    // SSH_FXP_INIT v3 -> SSH_FXP_VERSION.
    sftp.write_all(&[0, 0, 0, 5, 1, 0, 0, 0, 3]).await.unwrap();
    let mut head = [0; 9];
    sftp.read_exact(&mut head).await.unwrap();
    assert_eq!(head[4], 2);
    assert_eq!(
        c.open_subsystem("missing").await.err().unwrap().code,
        ErrorCode::Unsupported
    );
}

// ---------------------------------------------------------------- terminal

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn terminal_cwd_resize_startup_and_exit() {
    let (m, _) = manager();
    let c = connect(&m, target(PORT, password())).await.unwrap();
    let dir = format!("/tmp/it's a \"$(touch pwned)\" {}", new_id());
    run(&c, &format!("mkdir -p {}", shell_quote(&dir))).await;
    let (s, mut rx) = c
        .open_terminal(TerminalOptions {
            cwd: Some(dir.clone()),
            startup_command: Some("echo beg''in".into()),
            size: TerminalSize {
                cols: 200,
                rows: 24,
            },
            ..TerminalOptions::default()
        })
        .await
        .unwrap();
    read_until(&s, &mut rx, "begin").await;
    s.write(b"echo \"<$PWD>\"\r").await.unwrap();
    read_until(&s, &mut rx, &format!("<{dir}>")).await;
    s.resize(TerminalSize {
        cols: 123,
        rows: 45,
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    s.write(b"echo size $(stty size)\r").await.unwrap();
    read_until(&s, &mut rx, "size 45 123").await;
    s.write(b"exit 3\r").await.unwrap();
    let code = within(5, "exit", async {
        loop {
            match rx.recv().await {
                Some(TerminalOutput::Event(TerminalEvent::Exit { code })) => break code,
                Some(_) => {}
                None => panic!("no Exit"),
            }
        }
    })
    .await;
    assert_eq!(code, Some(3));
    assert!(rx.recv().await.is_none());
    assert!(s.write(b"x").await.is_err());
    assert_eq!(
        run(&c, "ls ~/pwned /tmp/pwned 2>/dev/null | wc -l").await,
        "0"
    );
    run(&c, &format!("rmdir {}", shell_quote(&dir))).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn terminal_runs_a_command_again_after_a_drop() {
    let proxy = Proxy::new(PORT).await;
    let (m, _) = manager();
    let c = connect(&m, target(proxy.port, password())).await.unwrap();
    let script = r#"test -t 0 && echo "<$1>"; read line; echo "got $line"; exit 4"#;
    let command = ["sh", "-c", script, "sh", "it's $HOME; `id`"];
    let (s, mut rx) = c
        .open_terminal(TerminalOptions {
            command: Some(command.map(str::to_owned).to_vec()),
            ..TerminalOptions::default()
        })
        .await
        .unwrap();
    read_until(&s, &mut rx, "<it's $HOME; `id`>").await;
    proxy.cut();
    read_until(&s, &mut rx, "<it's $HOME; `id`>").await;
    s.write(b"typed\r").await.unwrap();
    read_until(&s, &mut rx, "got typed").await;
    let code = within(5, "exit", async {
        loop {
            match rx.recv().await {
                Some(TerminalOutput::Event(TerminalEvent::Exit { code })) => break code,
                Some(_) => {}
                None => panic!("no Exit"),
            }
        }
    })
    .await;
    assert_eq!(code, Some(4));
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn terminal_flood_is_intact_and_measured() {
    let (m, _) = manager();
    let c = connect(&m, target(PORT, password())).await.unwrap();
    let (s, mut rx) = c.open_terminal(TerminalOptions::default()).await.unwrap();
    s.write(b"stty -echo; PS1=; echo rea''dy\r").await.unwrap();
    read_until(&s, &mut rx, "ready").await;
    // Ready-made file: with `seq` directly, the limit is the line-by-line write to the PTY.
    let (n, file) = (4_000_000, format!("/tmp/hd-{}", new_id()));
    run(&c, &format!("seq 1 {n} > {file}")).await;
    s.write(format!("cat {file}; rm {file}; echo do''ne\r").as_bytes())
        .await
        .unwrap();
    let start = Instant::now();
    let mut all = Vec::new();
    let mut batches = 0u32;
    within(120, "flood", async {
        // After "done" bash still sends prompt sequences.
        while !contains(&all[all.len().saturating_sub(70_000)..], b"done\r\n") {
            if let Some(TerminalOutput::Data(d)) = rx.recv().await {
                assert!(d.len() <= 64 * 1024);
                s.ack(d.len());
                batches += 1;
                all.extend(d);
            }
        }
    })
    .await;
    let time = start.elapsed();
    let first = all.windows(3).position(|w| w == b"1\r\n").unwrap();
    let mut expected = String::with_capacity(all.len());
    for i in 1..=n {
        expected.push_str(&i.to_string());
        expected.push_str("\r\n");
    }
    expected.push_str("done\r\n");
    assert!(
        all[first..].starts_with(expected.as_bytes()),
        "corrupted output"
    );
    let mb = all.len() as f64 / 1e6;
    println!(
        "terminal: {mb:.1} MB in {time:.2?} = {:.1} MB/s, {batches} batches ({:.1} KB/batch)",
        mb / time.as_secs_f64(),
        mb * 1000.0 / f64::from(batches)
    );
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn backpressure_stops_the_server_and_ctrl_c_still_works() {
    let (m, _) = manager();
    let c = connect(&m, target(PORT, password())).await.unwrap();
    let (s, mut rx) = c.open_terminal(TerminalOptions::default()).await.unwrap();
    s.write(b"echo rea''dy\r").await.unwrap();
    read_until(&s, &mut rx, "ready").await;
    let tag = new_id();
    s.write(format!("yes {tag}\r").as_bytes()).await.unwrap();
    // Receives without acknowledging: it has to stop near the limit.
    let mut held = 0;
    while let Ok(Some(TerminalOutput::Data(d))) =
        tokio::time::timeout(Duration::from_millis(700), rx.recv()).await
    {
        held += d.len();
    }
    let limit = FlowOptions::default().max_unacked;
    assert!(
        held >= limit && held < limit + 64 * 1024,
        "stopped at {held}"
    );
    assert_eq!(s.unacked(), held);
    // Still without acknowledging anything, Ctrl+C arrives and kills the process.
    let probe = format!("ps | grep -c '[y]es {tag}' || true");
    assert_eq!(run(&c, &probe).await, "1");
    let start = Instant::now();
    s.write(b"\x03").await.unwrap();
    while run(&c, &probe).await != "0" {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "Ctrl+C did not arrive"
        );
    }
    let killed = start.elapsed();
    // With the output flowing, measures from Ctrl+C until the prompt responds.
    s.ack(held);
    s.write(b"echo fr''ee\r").await.unwrap();
    read_until(&s, &mut rx, "free").await;
    s.write(format!("yes {tag}\r").as_bytes()).await.unwrap();
    let flood = Instant::now();
    while flood.elapsed() < Duration::from_millis(500) {
        if let Some(TerminalOutput::Data(d)) = rx.recv().await {
            s.ack(d.len());
        }
    }
    let start = Instant::now();
    s.write(b"\x03").await.unwrap();
    s.write(b"echo af''ter\r").await.unwrap();
    let rest = read_until(&s, &mut rx, "after").await;
    println!(
        "Ctrl+C paused: process dead in {killed:.0?}; flowing: prompt in {:.0?}, {} KB behind",
        start.elapsed(),
        rest.len() / 1000
    );
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn closing_the_terminal_kills_the_shell() {
    let (m, _) = manager();
    let c = connect(&m, target(PORT, password())).await.unwrap();
    let seconds = 200_000 + std::process::id();
    let probe = format!("ps | grep -c '[s]leep {seconds}' || true");
    for by_receiver in [false, true] {
        let (s, mut rx) = c.open_terminal(TerminalOptions::default()).await.unwrap();
        s.write(format!("echo rea''dy; sleep {seconds}\r").as_bytes())
            .await
            .unwrap();
        read_until(&s, &mut rx, "ready").await;
        assert_eq!(run(&c, &probe).await, "1");
        if by_receiver {
            drop(rx);
        } else {
            s.close();
        }
        within(5, "end of the process", async {
            while run(&c, &probe).await != "0" {}
        })
        .await;
    }
}

// ---------------------------------------------------------------- reconnection

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn reconnects_terminal_channels_and_forwards() {
    let proxy = Proxy::new(PORT).await;
    let (m, _) = manager();
    let t = target(proxy.port, password());
    let c = connect(&m, t.clone()).await.unwrap();
    let (s, mut rx) = c.open_terminal(TerminalOptions::default()).await.unwrap();
    s.write(b"echo be''fore\r").await.unwrap();
    read_until(&s, &mut rx, "before").await;
    s.resize(TerminalSize { cols: 99, rows: 33 });
    let tunnel = c.open_local_tunnel("127.0.0.1", 22).await.unwrap();
    let echo = echo_server().await;
    let remote = m
        .start_forward(&c, forward(ForwardKind::Remote, "127.0.0.1", echo))
        .await
        .unwrap();
    let mut half = c.exec("sleep 60; echo never").await.unwrap();

    proxy.refuse.store(true, Ordering::Relaxed);
    proxy.cut();
    // An interrupted stream becomes an error, not an EOF that looks like success.
    let mut buf = Vec::new();
    let e = within(10, "drop", half.stdout.read_to_end(&mut buf))
        .await
        .unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset);
    assert_eq!(half.exit.await.unwrap(), None);
    let mut states = Vec::new();
    within(10, "reconnecting", async {
        while states.len() < 2 {
            if let Some(TerminalOutput::Event(TerminalEvent::Connection { state })) =
                rx.recv().await
            {
                states.push(state);
            }
        }
    })
    .await;
    assert!(
        states
            .iter()
            .all(|s| matches!(s, ConnectionState::Reconnecting { .. })),
        "{states:?}"
    );
    assert!(s.write(b"rm -rf /\r").await.is_err(), "blind typing");
    // A channel requested during the drop waits for the return.
    let (out, ()) = tokio::join!(run(&c, "echo back"), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        proxy.refuse.store(false, Ordering::Relaxed);
    });
    assert_eq!(out, "back");
    within(10, "terminal reopened", async {
        loop {
            if let Some(TerminalOutput::Event(TerminalEvent::Connection {
                state: ConnectionState::Connected,
            })) = rx.recv().await
            {
                break;
            }
        }
    })
    .await;
    s.write(b"echo af''ter $(stty size)\r").await.unwrap();
    read_until(&s, &mut rx, "after 33 99").await;

    let mut banner = [0; 7];
    let mut conn = TcpStream::connect(("127.0.0.1", tunnel.port()))
        .await
        .unwrap();
    within(5, "tunnel", conn.read_exact(&mut banner))
        .await
        .unwrap();
    assert_eq!(&banner, b"SSH-2.0");

    // The remote forward rebuilds itself, on the same port if the server has already released it.
    within(15, "remote forward", async {
        loop {
            let port = m.forwards()[0].bind_port;
            let sent = format!("exec 3<>/dev/tcp/127.0.0.1/{port} && echo hi >&3 && head -n1 <&3");
            let (command, none) = (format!("bash -c '{sent}'"), CancellationToken::new());
            let out = exec_collect(&c, &command, ExecOptions::default(), &none).await;
            if out.is_ok_and(|o| o.stdout == b"hi\n") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await;
    m.stop_forward(&remote.id).await.unwrap();
    // Requested disconnection: the terminal reports it and ends.
    m.disconnect(&t.host_id).await;
    let mut last = None;
    while let Some(out) = within(5, "done", rx.recv()).await {
        last = Some(out);
    }
    assert!(matches!(
        last,
        Some(TerminalOutput::Event(TerminalEvent::Connection {
            state: ConnectionState::Disconnected { reason: None }
        }))
    ));
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn without_auto_reconnect_the_drop_is_final() {
    let proxy = Proxy::new(PORT).await;
    let (m, _) = manager();
    let mut t = target(proxy.port, password());
    t.auto_reconnect = false;
    let c = connect(&m, t).await.unwrap();
    let mut events = m.subscribe();
    proxy.cut();
    within(5, "drop", async {
        while !matches!(
            events.recv().await.unwrap().state,
            ConnectionState::Disconnected { .. }
        ) {}
    })
    .await;
    assert!(m.connections().is_empty());
    assert_eq!(c.exec("true").await.err().unwrap().code, ErrorCode::Network);
}

// ---------------------------------------------------------------- tunnels

fn contains(all: &[u8], needle: &[u8]) -> bool {
    all.windows(needle.len()).any(|w| w == needle)
}

async fn echo_server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    port
}

fn forward(kind: ForwardKind, address: &str, port: u16) -> Forward {
    Forward {
        id: new_id(),
        name: "test".into(),
        kind,
        bind_address: "127.0.0.1".into(),
        target_address: address.into(),
        target_port: port,
        ..Forward::default()
    }
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn local_forward_counts_and_stops() {
    let (m, _) = manager();
    let c = connect(&m, target(PORT, password())).await.unwrap();
    let f = forward(ForwardKind::Local, "ssh-inner", 22);
    let active = m.start_forward(&c, f.clone()).await.unwrap();
    assert_ne!(active.bind_port, 0);
    assert_eq!(active.target.as_deref(), Some("ssh-inner:22"));
    assert_eq!(
        m.start_forward(&c, f.clone()).await.unwrap_err().code,
        ErrorCode::AlreadyExists
    );
    let mut conn = TcpStream::connect(("127.0.0.1", active.bind_port))
        .await
        .unwrap();
    let mut banner = [0; 8];
    conn.read_exact(&mut banner).await.unwrap();
    assert_eq!(&banner, b"SSH-2.0-");
    conn.write_all(b"SSH-2.0-x\r\n").await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let now = &m.forwards()[0];
    assert_eq!(now.connections, 1);
    assert!(now.bytes_in >= 8 && now.bytes_out == 11, "{now:?}");
    m.stop_forward(&f.id).await.unwrap();
    assert!(m.forwards().is_empty());
    assert_eq!(
        m.stop_forward(&f.id).await.unwrap_err().code,
        ErrorCode::NotFound
    );
    // The port is free and the connection that was open dropped.
    TcpListener::bind(("127.0.0.1", active.bind_port))
        .await
        .unwrap();
    let mut rest = Vec::new();
    let _ = within(5, "cut", conn.read_to_end(&mut rest)).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn dynamic_forward_speaks_socks5() {
    let (m, _) = manager();
    let c = connect(&m, target(PORT, password())).await.unwrap();
    let f = forward(ForwardKind::Dynamic, "", 0);
    let active = m.start_forward(&c, f).await.unwrap();
    assert_eq!(active.target, None);
    let ask = |request: Vec<u8>| async move {
        let mut s = TcpStream::connect(("127.0.0.1", active.bind_port))
            .await
            .unwrap();
        s.write_all(&[5, 1, 0]).await.unwrap();
        s.write_all(&request).await.unwrap();
        let mut head = [0; 12];
        s.read_exact(&mut head).await.unwrap();
        (head[3], s)
    };
    let mut domain = vec![5, 1, 0, 3, 9];
    domain.extend(b"ssh-inner\x00\x16");
    let v4 = vec![5, 1, 0, 1, 127, 0, 0, 1, 0, 22];
    let mut v6 = vec![5, 1, 0, 4];
    v6.extend([0; 15]);
    v6.extend([1, 0, 22]);
    for request in [domain, v4, v6] {
        let (code, mut s) = ask(request).await;
        assert_eq!(code, 0);
        let mut banner = [0; 8];
        s.read_exact(&mut banner).await.unwrap();
        assert_eq!(&banner, b"SSH-2.0-");
    }
    let (code, _) = ask(vec![5, 1, 0, 1, 127, 0, 0, 1, 0, 1]).await;
    assert_eq!(code, 4);
    assert!(m.forwards()[0].error.is_some());
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn remote_forward_reaches_this_machine_and_stops() {
    let (m, _) = manager();
    let c = connect(&m, target(PORT, password())).await.unwrap();
    let echo = echo_server().await;
    let f = forward(ForwardKind::Remote, "127.0.0.1", echo);
    let active = m.start_forward(&c, f.clone()).await.unwrap();
    let port = active.bind_port;
    let probe =
        format!("bash -c 'exec 3<>/dev/tcp/127.0.0.1/{port} && echo hey >&3 && head -n1 <&3'");
    assert_eq!(run(&c, &probe).await, "hey");
    let now = &m.forwards()[0];
    assert_eq!((now.bytes_in, now.bytes_out), (4, 4));
    // Same port again: the server refuses and nothing is left registered.
    let mut again = forward(ForwardKind::Remote, "127.0.0.1", echo);
    again.bind_port = port;
    let e = m.start_forward(&c, again).await.unwrap_err();
    assert_eq!(e.code, ErrorCode::PermissionDenied);
    assert_eq!(m.forwards().len(), 1);
    m.stop_forward(&f.id).await.unwrap();
    let none = CancellationToken::new();
    let out = exec_collect(&c, &probe, ExecOptions::default(), &none)
        .await
        .unwrap();
    assert_ne!(out.exit_code, Some(0), "the port stayed open on the server");
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn local_tunnel_closes_on_drop() {
    let (m, _) = manager();
    let t = target(PORT, password());
    connect(&m, t.clone()).await.unwrap();
    let tunnel = m
        .open_local_tunnel(&t.host_id, "mysql", 3306)
        .await
        .unwrap();
    let port = tunnel.port();
    let mut conn = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let mut head = [0; 5];
    conn.read_exact(&mut head).await.unwrap();
    assert_eq!(head[4], 10, "MySQL greeting");
    drop(tunnel);
    within(5, "free port", async {
        while TcpListener::bind(("127.0.0.1", port)).await.is_err() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    let bad = m
        .open_local_tunnel(&t.host_id, "127.0.0.1", 1)
        .await
        .unwrap();
    let mut conn = TcpStream::connect(("127.0.0.1", bad.port())).await.unwrap();
    let _ = conn.read(&mut head).await;
    assert!(bad.last_error().unwrap().contains("127.0.0.1:1"));
}

// ---------------------------------------------------------------- throughput

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn channel_throughput() {
    const SIZE: usize = 256 << 20;
    let (m, _) = manager();
    let c = connect(&m, target(PORT, password())).await.unwrap();
    let rate = |t: Instant| SIZE as f64 / 1e6 / t.elapsed().as_secs_f64();

    let mut p = c.exec(&format!("head -c {SIZE} /dev/zero")).await.unwrap();
    let start = Instant::now();
    let n = tokio::io::copy(&mut p.stdout, &mut tokio::io::sink())
        .await
        .unwrap();
    assert_eq!(n as usize, SIZE);
    println!("channel, download: {:.0} MB/s", rate(start));

    let mut p = c.exec("wc -c").await.unwrap();
    let start = Instant::now();
    let block = vec![0; 256 * 1024];
    for _ in 0..SIZE / block.len() {
        p.stdin.write_all(&block).await.unwrap();
    }
    p.stdin.shutdown().await.unwrap();
    let mut count = String::new();
    p.stdout.read_to_string(&mut count).await.unwrap();
    assert_eq!(count.trim(), SIZE.to_string());
    println!("channel, upload: {:.0} MB/s", rate(start));

    println!("latency: {:?} ms", c.info().latency_ms);
}
