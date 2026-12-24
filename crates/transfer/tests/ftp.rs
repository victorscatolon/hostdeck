//! FTP e FTPS contra o vsftpd (só `LIST`) e o ProFTPD (`MLSD`) reais.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use async_trait::async_trait;
use common::*;
use hostdeck_core::files::*;
use hostdeck_core::ssh::*;
use hostdeck_core::{ErrorCode, Result, Secret};
use hostdeck_transfer::{FtpTarget, FtpTls, TransferOptions, folder_apply, folder_compare};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as ModeLock, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

const MB: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug)]
enum Server {
    Vs,
    VsTls,
    VsImplicit,
    Pro,
    ProTls,
}
use Server::*;

impl Server {
    fn container(self) -> &'static str {
        match self {
            Vs | VsTls | VsImplicit => "hostdeck-test-vsftpd-1",
            Pro | ProTls => "hostdeck-test-proftpd-1",
        }
    }
    fn target(self) -> FtpTarget {
        let (port, tls) = match self {
            Vs => (42121, FtpTls::None),
            VsTls => (42121, FtpTls::Explicit),
            VsImplicit => (42990, FtpTls::Implicit),
            Pro => (42221, FtpTls::None),
            ProTls => (42221, FtpTls::Explicit),
        };
        FtpTarget {
            // Ver docs/decisions/0034.
            address: std::env::var("HOSTDECK_TEST_FTP").unwrap_or_else(|_| "127.0.0.1".into()),
            port,
            username: "deck".into(),
            password: Secret::new("deck-test"),
            tls,
        }
    }
    /// Um teste por modo de cada vez, porque as portas de dados são poucas. Os que derrubam as
    /// conexões do servidor ficam com ele só para si.
    async fn turn(self, name: &str) -> Turn {
        static MODES: [ModeLock<()>; 5] = [const { ModeLock::const_new(()) }; 5];
        static SERVERS: [RwLock<()>; 2] = [const { RwLock::const_new(()) }; 2];
        let server = &SERVERS[usize::from(matches!(self, Pro | ProTls))];
        let mode = MODES[self as usize].lock().await;
        let (alone, shared) = match name {
            "browse" | "interrupted" => (Some(server.write().await), None),
            _ => (None, Some(server.read().await)),
        };
        Turn(mode, alone, shared)
    }
}

/// Só guarda as travas até o fim do teste.
#[allow(dead_code)]
struct Turn(
    MutexGuard<'static, ()>,
    Option<RwLockWriteGuard<'static, ()>>,
    Option<RwLockReadGuard<'static, ()>>,
);

/// Certificados conhecidos e quantas vezes se perguntou por um novo.
#[derive(Default)]
struct Keys {
    known: Mutex<Vec<String>>,
    asked: AtomicUsize,
    reject: bool,
}

#[async_trait]
impl SshDelegate for Keys {
    async fn known_keys(&self, _: &str, _: u16) -> Result<Vec<String>> {
        Ok(self.known.lock().unwrap().clone())
    }
    async fn confirm_new_key(&self, info: HostKeyInfo) -> Result<HostKeyDecision> {
        assert_eq!(info.algorithm, "X.509");
        assert_eq!(info.fingerprint.len(), 32 * 3 - 1);
        self.asked.fetch_add(1, Ordering::Relaxed);
        Ok(match self.reject {
            true => HostKeyDecision::Reject,
            false => HostKeyDecision::Accept,
        })
    }
    async fn remember_key(&self, info: HostKeyInfo) -> Result<()> {
        self.known.lock().unwrap().push(info.public_key);
        Ok(())
    }
    async fn answer_prompts(&self, _: AuthPrompt) -> Result<Vec<Secret>> {
        unreachable!()
    }
}

async fn env_with(server: Server, target: FtpTarget, keys: Arc<Keys>, retries: u32) -> Env {
    let ftp = Ftp {
        target,
        delegate: keys,
        container: server.container(),
    };
    let options = TransferOptions {
        parallel: 3,
        auto_retries: retries,
    };
    Env::ftp(ftp, options).await
}

async fn env(server: Server) -> Env {
    env_with(server, server.target(), Arc::default(), 0).await
}

macro_rules! each_server {
    ($($name:ident),*) => {$(
        mod $name {
            use super::*;
            each_server!(@ $name vsftpd Vs);
            each_server!(@ $name vsftpd_tls VsTls);
            each_server!(@ $name vsftpd_implicit VsImplicit);
            each_server!(@ $name proftpd Pro);
            each_server!(@ $name proftpd_tls ProTls);
        }
    )*};
    (@ $name:ident $test:ident $server:ident) => {
        #[tokio::test(flavor = "multi_thread")]
        #[ignore = "requer docker/compose.yml"]
        async fn $test() {
            let _turn = $server.turn(stringify!($name)).await;
            super::$name($server).await;
        }
    };
}
each_server!(
    browse,
    links,
    text,
    transfers,
    folders,
    interrupted,
    sync,
    certificate
);

fn code<T: std::fmt::Debug>(result: Result<T>) -> ErrorCode {
    result.unwrap_err().code
}

async fn browse(server: Server) {
    const NAMES: [&str; 6] = [
        "com espaço.txt",
        "ação 日本 🚀.txt",
        "aspas \"duplas\" 'simples'",
        " espaço antes",
        "a -> b",
        "-rf",
    ];
    let env = env(server).await;
    let mut home = env.r("");
    home.path = String::new();
    let listing = env.files.list(&home).await.unwrap();
    assert_eq!(listing.path, "/home/deck");
    assert_eq!(env.provider.connections.load(Ordering::Relaxed), 1);

    for name in NAMES {
        env.files.create_file(&env.r(name)).await.unwrap();
    }
    env.files.create_dir(&env.r(".pasta")).await.unwrap();
    let again = env.files.create_dir(&env.r(".pasta")).await;
    assert_eq!(code(again), ErrorCode::AlreadyExists);
    let again = env.files.create_file(&env.r("-rf")).await;
    assert_eq!(code(again), ErrorCode::AlreadyExists);
    let orphan = env.files.create_dir(&env.r("falta/x")).await;
    assert_eq!(code(orphan), ErrorCode::NotFound);
    let orphan = env.files.create_file(&env.r("falta/x")).await;
    assert_eq!(code(orphan), ErrorCode::NotFound);
    assert_eq!(
        code(env.files.list(&env.r("falta")).await),
        ErrorCode::NotFound
    );
    assert_eq!(
        code(env.files.stat(&env.r("falta")).await),
        ErrorCode::NotFound
    );
    let broken = env.files.create_file(&env.r("a\r\nDELE b")).await;
    assert_eq!(code(broken), ErrorCode::InvalidInput);

    let listing = env.files.list(&env.r("")).await.unwrap();
    let names: Vec<_> = listing.entries.iter().map(|e| &e.name).collect();
    assert_eq!(names.len(), NAMES.len() + 1, "{names:?}");
    assert_eq!(listing.entries[0].name, ".pasta");
    for name in NAMES {
        let entry = listing.entries.iter().find(|e| e.name == name);
        let entry = entry.unwrap_or_else(|| panic!("{name}: {names:?}"));
        assert_eq!(entry.kind, FileKind::File);
        assert_eq!(entry.mode, Some(0o644));
    }

    let to = env.r("-rf").path;
    let taken = env.files.rename(&env.r(NAMES[0]), &to).await;
    assert_eq!(code(taken), ErrorCode::AlreadyExists);
    let to = env.r("novo 'nome'").path;
    env.files.rename(&env.r(NAMES[0]), &to).await.unwrap();
    assert_eq!(
        code(env.files.stat(&env.r(NAMES[0])).await),
        ErrorCode::NotFound
    );

    env.sh(&format!(
        "cd '{}' && touch \"$(printf 'caf\\351')\" && printf 12345 > cinco && \
         mkdir fechada && touch fechada/x && chmod 000 fechada && mkdir so && touch so/x && \
         chmod 555 so && touch -d '2020-03-04 05:06:07 UTC' cinco",
        env.remote
    ))
    .await;
    let entry = env.files.stat(&env.r("cinco")).await.unwrap();
    assert_eq!((entry.size, entry.modified), (5, Some(1_583_298_367_000)));
    env.files
        .chmod(&env.r("cinco"), 0o600, false, &NEVER())
        .await
        .unwrap();
    let listing = env.files.list(&env.r("")).await.unwrap();
    let find = |n: &str| {
        listing
            .entries
            .iter()
            .find(|e| e.name.starts_with(n))
            .unwrap()
    };
    assert_eq!(find("cinco").mode, Some(0o600));
    let raw = find("caf").name.clone();
    env.files.delete(&[env.r(&raw)], &NEVER()).await.unwrap();
    let closed = env.files.list(&env.r("fechada")).await;
    assert_eq!(code(closed), ErrorCode::PermissionDenied);
    for denied in [
        env.files.create_file(&env.r("so/y")).await,
        env.files.create_dir(&env.r("so/y")).await,
        env.files.delete(&[env.r("so/x")], &NEVER()).await,
    ] {
        assert_eq!(code(denied), ErrorCode::PermissionDenied);
    }
    env.sh(&format!(
        "cd '{}' && test ! -e caf* && test -e so/x",
        env.remote
    ))
    .await;

    // Sessão derrubada enquanto parada: a próxima leitura reconecta sozinha.
    env.killer().await.fire().await;
    env.files.list(&env.r("")).await.unwrap();
    env.finish().await;
}

async fn links(server: Server) {
    let env = env(server).await;
    env.sh(&format!(
        "cd '{}' && mkdir -p fora a/b && echo x > fora/x && ln -s ../../fora a/b/link && \
         ln -s ../fora/x a/arquivo && ln -s nada a/quebrado && ln -s . a/ciclo && \
         for i in $(seq 200); do echo $i > a/b/f$i; done",
        env.remote
    ))
    .await;
    let listing = env.files.list(&env.r("a")).await.unwrap();
    let find = |n: &str| listing.entries.iter().find(|e| e.name == n).unwrap();
    let mut expected = vec![("ciclo", true), ("arquivo", false)];
    if server.container().contains("vsftpd") {
        // O ProFTPD não mostra links quebrados.
        expected.push(("quebrado", false));
    }
    for (name, dir) in expected {
        assert_eq!(find(name).kind, FileKind::Symlink, "{name}");
        assert_eq!(find(name).target_is_dir, dir, "{name}");
    }
    assert_eq!(find("arquivo").size, 2);
    let entry = env.files.stat(&env.r("a/ciclo")).await.unwrap();
    assert_eq!((entry.kind, entry.target_is_dir), (FileKind::Symlink, true));

    // Gravar por cima do link atualiza o arquivo apontado.
    env.put("novo", "conteúdo novo");
    let id = env.start(
        env.l("novo"),
        env.r("a/arquivo"),
        OverwritePolicy::Overwrite,
    );
    let info = env.settled(&id).await;
    assert_eq!(info.state, TransferState::Done, "{info:?}");
    let check = format!("cd '{}' && test -L a/arquivo && cat fora/x", env.remote);
    assert_eq!(env.sh(&check).await, "conteúdo novo");

    // Excluir a pasta apaga os links, não o que eles apontam.
    env.files.delete(&[env.r("a")], &NEVER()).await.unwrap();
    assert_eq!(env.remote_names().await, ["fora"]);
    env.sh(&format!("test -e '{}/fora/x'", env.remote)).await;
    env.finish().await;
}

async fn text(server: Server) {
    let env = env(server).await;
    env.sh(&format!(
        "cd '{}' && printf 'a\\nb\\n' > t && : > vazio && chmod 640 t",
        env.remote
    ))
    .await;
    let file = env.files.read_text(&env.r("vazio")).await.unwrap();
    assert_eq!(file.content, "");
    let file = env.files.read_text(&env.r("t")).await.unwrap();
    assert_eq!(file.content, "a\nb\n");
    let saved = env
        .files
        .write_text(&env.r("t"), "mudou é\n".into(), Some(&file.version))
        .await
        .unwrap();
    let show = format!("cd '{}' && cat t && stat -c %a t", env.remote);
    assert_eq!(env.sh(&show).await, "mudou é\n640");
    // Outra pessoa muda o arquivo: não pode ser sobrescrito em silêncio.
    env.sh(&format!("cd '{}' && printf 'mudou e!\n' > t", env.remote))
        .await;
    let lost = env
        .files
        .write_text(&env.r("t"), "perdido".into(), Some(&saved))
        .await;
    assert_eq!(code(lost), ErrorCode::RemoteChanged);
    assert_eq!(env.remote_names().await, ["t", "vazio"]);
    env.finish().await;
}

async fn transfers(server: Server) {
    let env = env(server).await;
    let data = random(60 * MB + 123, 1);
    env.put("grande", &data);
    env.put("vazio", "");
    let start = std::time::Instant::now();
    env.copy(env.l("grande"), env.r("g")).await;
    let sent = mbps(data.len() as u64, start.elapsed());
    assert_eq!(env.remote_sha("g").await, sha(&data));
    let start = std::time::Instant::now();
    env.copy(env.r("g"), env.l("volta")).await;
    let received = mbps(data.len() as u64, start.elapsed());
    println!("{server:?}: envio {sent:.0} MiB/s, download {received:.0} MiB/s");
    assert!(env.get("volta") == data);
    env.copy(env.l("vazio"), env.r("vazio")).await;
    env.copy(env.r("vazio"), env.l("vazio2")).await;
    assert!(env.get("vazio2").is_empty());

    // A data de modificação viaja junto.
    let local = std::fs::metadata(env.path("grande")).unwrap();
    let local = local.modified().unwrap();
    let local = local.duration_since(std::time::UNIX_EPOCH).unwrap();
    let remote = env.files.stat(&env.r("g")).await.unwrap();
    assert_eq!(remote.modified.unwrap() / 1000, local.as_secs());

    // Dentro do mesmo servidor, várias ao mesmo tempo.
    let ids: Vec<_> = (0..4)
        .map(|i| env.start(env.r("g"), env.r(&format!("c{i}")), OverwritePolicy::Ask))
        .collect();
    for (i, id) in ids.iter().enumerate() {
        let info = env.settled(id).await;
        assert_eq!(info.state, TransferState::Done, "{info:?}");
        assert_eq!(env.remote_sha(&format!("c{i}")).await, sha(&data));
    }
    let id = env.start(env.l("vazio"), env.r("c0"), OverwritePolicy::Ask);
    assert_eq!(env.settled(&id).await.state, TransferState::Conflict);
    env.sh(&format!("chmod 555 '{}'", env.remote)).await;
    let id = env.start(env.l("grande"), env.r("negado"), OverwritePolicy::Ask);
    let info = env.settled(&id).await;
    assert_eq!(info.error.unwrap().code, ErrorCode::PermissionDenied);
    env.finish().await;
}

async fn folders(server: Server) {
    let env = env(server).await;
    for i in 0..300 {
        env.put(&format!("p/{}/{i}", i % 7), random(3000 + i, i as u64));
    }
    std::fs::create_dir(env.path("p/só pasta")).unwrap();
    let start = std::time::Instant::now();
    env.copy(env.l("p"), env.r("p")).await;
    println!("{server:?}: 300 arquivos enviados em {:?}", start.elapsed());
    let start = std::time::Instant::now();
    env.copy(env.r("p"), env.l("q")).await;
    println!("{server:?}: 300 arquivos baixados em {:?}", start.elapsed());
    for i in 0..300 {
        assert!(env.get(&format!("q/{}/{i}", i % 7)) == random(3000 + i, i as u64));
    }
    assert!(env.path("q/só pasta").is_dir());
    let left = format!("find '{}' -name '.hostdeck*' | wc -l", env.remote);
    assert_eq!(env.sh(&left).await, "0");
    let mut found = 0;
    env.files
        .search(&env.r(""), "29", &NEVER(), |batch| found += batch.len())
        .await
        .unwrap();
    // 29, 129, 229 e 290 a 299.
    assert_eq!(found, 13);
    env.files.delete(&[env.r("p")], &NEVER()).await.unwrap();
    assert!(env.remote_names().await.is_empty());
    env.finish().await;
}

async fn interrupted(server: Server) {
    let env = env(server).await;
    let data = random(160 * MB, 4);
    env.put("novo", &data);
    env.sh(&format!("printf original > '{}/alvo'", env.remote))
        .await;
    let half = 24 * MB as u64;
    let drop_at = async |id: &str, killer: Killer| {
        env.until(id, |t| t.done_bytes > half).await;
        killer.fire().await;
        let info = env.settled(id).await;
        assert_eq!(info.state, TransferState::Failed, "{info:?}");
        assert_eq!(
            info.error.clone().unwrap().code,
            ErrorCode::Network,
            "{info:?}"
        );
    };
    let resumed = async |id: &str| {
        let first = env
            .until(id, |t| {
                t.state == TransferState::Running && t.done_bytes > 0
            })
            .await;
        assert!(first.done_bytes > half / 2, "{first:?}");
        assert_eq!(env.settled(id).await.state, TransferState::Done);
    };

    let killer = env.killer().await;
    let id = env.start(env.l("novo"), env.r("alvo"), OverwritePolicy::Overwrite);
    drop_at(&id, killer).await;
    let kept = env.sh(&format!("cat '{}/alvo'", env.remote)).await;
    assert_eq!(kept, "original");
    env.manager.retry(&id).unwrap();
    resumed(&id).await;
    assert_eq!(env.remote_sha("alvo").await, sha(&data));

    let killer = env.killer().await;
    let id = env.start(env.r("alvo"), env.l("volta"), OverwritePolicy::Ask);
    drop_at(&id, killer).await;
    assert!(!env.path("volta").exists());
    let id = env.start(env.r("alvo"), env.l("volta"), OverwritePolicy::Resume);
    resumed(&id).await;
    assert!(env.get("volta") == data);

    // Cancelar não deixa restos nem toca no original.
    let id = env.start(env.l("vazio"), env.r("x"), OverwritePolicy::Ask);
    assert_eq!(env.settled(&id).await.state, TransferState::Failed);
    env.sh(&format!("printf original > '{}/alvo'", env.remote))
        .await;
    let id = env.start(env.l("novo"), env.r("alvo"), OverwritePolicy::Overwrite);
    env.until(&id, |t| t.done_bytes > half).await;
    env.manager.cancel(&id).unwrap();
    env.settled(&id).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(env.remote_names().await, ["alvo"]);
    let kept = env.sh(&format!("cat '{}/alvo'", env.remote)).await;
    assert_eq!(kept, "original");
    env.finish().await;
}

async fn sync(server: Server) {
    use FolderAction::*;
    let env = env(server).await;
    for (path, data) in [("o/igual", "1"), ("o/mudou", "novo"), ("o/sub/x", "3")] {
        env.put(path, data);
    }
    env.copy(env.l("o"), env.r("d")).await;
    let (source, target) = (env.l("o"), env.r("d"));
    let compare = async |direction| {
        folder_compare(&env.files, &source, &target, direction, &NEVER())
            .await
            .unwrap()
    };
    // Sem a data exata, os segundos que faltam em `LIST` pareceriam uma diferença.
    assert!(compare(SyncDirection::Both).await.is_empty());
    env.sh(&format!(
        "cd '{}/d' && printf velh > mudou && touch -d '2020-01-01' mudou && mkdir extra && \
         echo a > extra/a && echo b > sobra && echo c > muda",
        env.remote
    ))
    .await;
    let changes = compare(SyncDirection::MirrorDelete).await;
    let found: Vec<_> = changes
        .iter()
        .map(|c| (c.relative_path.as_str(), c.action))
        .collect();
    let expected = [
        ("extra", DeleteInTarget),
        ("extra/a", DeleteInTarget),
        ("muda", DeleteInTarget),
        ("mudou", CopyToTarget),
        ("sobra", DeleteInTarget),
    ];
    assert_eq!(found, expected);
    env.sh(&format!("echo outra coisa > '{}/d/muda'", env.remote))
        .await;
    let applied = folder_apply(
        &env.manager,
        &env.files,
        &source,
        &target,
        &changes,
        &NEVER(),
    )
    .await
    .unwrap();
    assert_eq!(applied.deleted, 3, "{:?}", applied.kept);
    assert_eq!(applied.kept[0].0, "muda");
    let info = env.settled(&applied.transfers[0]).await;
    assert_eq!(info.state, TransferState::Done, "{info:?}");
    assert!(compare(SyncDirection::Mirror).await.is_empty());
    env.finish().await;
}

async fn certificate(server: Server) {
    let keys: Arc<Keys> = Arc::default();
    let secure = !matches!(server, Vs | Pro);
    let env = env_with(server, server.target(), keys.clone(), 0).await;
    let (dir, asked) = (env.r(""), || keys.asked.load(Ordering::Relaxed));
    env.files.list(&dir).await.unwrap();
    assert_eq!(asked(), usize::from(secure));
    env.files.close_host("h");
    env.files.list(&dir).await.unwrap();
    assert_eq!(asked(), usize::from(secure));
    if secure {
        env.files.close_host("h");
        *keys.known.lock().unwrap() = vec!["x509 AA:BB".into()];
        let changed = env.files.list(&dir).await.unwrap_err();
        assert_eq!(changed.code, ErrorCode::HostKeyChanged);
        let detail = changed.detail.unwrap();
        assert!(detail.starts_with("expected X.509 AA:BB\nreceived X.509 "));

        let keys = Arc::new(Keys {
            reject: true,
            ..Keys::default()
        });
        let other = env_with(server, server.target(), keys, 0).await;
        let refused = other.files.list(&other.r("")).await;
        assert_eq!(code(refused), ErrorCode::HostKeyUnknown);
        other.finish().await;
    }
    let mut target = server.target();
    target.password = Secret::new("errada");
    let wrong = env_with(server, target, Arc::default(), 0).await;
    let denied = wrong.files.list(&wrong.r("")).await;
    assert_eq!(code(denied), ErrorCode::AuthFailed);
    wrong.finish().await;
    env.finish().await;
}

/// Encaminha no máximo `max` conexões de controle; às demais responde como um servidor lotado.
async fn crowded(target: &FtpTarget, max: usize) -> u16 {
    let (address, port) = (target.address.clone(), target.port);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let own = listener.local_addr().unwrap().port();
    let open = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let (open, address) = (open.clone(), address.clone());
            tokio::spawn(async move {
                if open.fetch_add(1, Ordering::SeqCst) < max {
                    let mut server = TcpStream::connect((address.as_str(), port)).await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
                } else {
                    let full = b"421 Too many connections from this address.\r\n";
                    let _ = client.write_all(full).await;
                }
                open.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    own
}

/// Hospedagens costumam aceitar poucas conexões por endereço.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requer docker/compose.yml"]
async fn works_with_few_connections() {
    let _turn = VsTls.turn("").await;
    for max in [1, 2] {
        let mut target = VsTls.target();
        target.port = crowded(&target, max).await;
        target.address = "127.0.0.1".into();
        let env = env_with(VsTls, target, Arc::default(), 0).await;
        for i in 0..40 {
            env.put(&format!("p/{}/{i}", i % 3), random(200_000, i));
        }
        env.copy(env.l("p"), env.r("p")).await;
        env.copy(env.r("p"), env.l("q")).await;
        for i in 0..40 {
            assert!(env.get(&format!("q/{}/{i}", i % 3)) == random(200_000, i));
        }
        env.finish().await;
    }
}

/// Um servidor que não oferece TLS nunca recebe a senha de um host FTPS.
#[tokio::test]
async fn never_falls_back_to_plain_text() {
    use tokio::io::AsyncReadExt;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = tokio::spawn(async move {
        let (mut client, _) = listener.accept().await.unwrap();
        client.write_all(b"220 oi\r\n").await.unwrap();
        let mut seen = vec![0; 100];
        let n = client.read(&mut seen).await.unwrap();
        client.write_all(b"502 AUTH?\r\n").await.unwrap();
        let mut rest = Vec::new();
        let _ = client.read_to_end(&mut rest).await;
        seen.truncate(n);
        [seen, rest].concat()
    });
    let ftp = Ftp {
        target: FtpTarget {
            address: "127.0.0.1".into(),
            port,
            ..VsTls.target()
        },
        delegate: Arc::new(Keys::default()),
        container: "",
    };
    let provider = provider(ftp);
    let files = hostdeck_transfer::Files::new(provider);
    let dir = FileRef {
        side: FileSide::Remote {
            host_id: "h".into(),
        },
        path: String::new(),
    };
    assert_eq!(code(files.list(&dir).await), ErrorCode::Unsupported);
    assert_eq!(seen.await.unwrap(), b"AUTH TLS\r\n");
}

/// Servidor no estilo do IIS: sem `EPSV`, com lista no formato do DOS e datas no fuso dele.
async fn iis() -> u16 {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (reader, mut out) = client.into_split();
                let mut lines = BufReader::new(reader).lines();
                let mut data = None;
                out.write_all(b"220 IIS\r\n").await.unwrap();
                while let Ok(Some(line)) = lines.next_line().await {
                    let reply = match line.as_str() {
                        "USER deck" => "331 senha",
                        "PASS deck-test" => "230-oi\r\n 230 ainda nao\r\n230 pronto",
                        "FEAT" => "211-Extended features supported:\r\n SIZE\r\n MDTM\r\n211 END",
                        "TYPE I" | "NOOP" => "200 ok",
                        "PWD" => "257 \"/\" is current directory.",
                        "CWD /" => "250 ok",
                        "SIZE /a b.txt" => "213 5",
                        "MDTM /a b.txt" => "213 20240102180427",
                        "PASV" => {
                            let passive = TcpListener::bind("127.0.0.1:0").await.unwrap();
                            let p = passive.local_addr().unwrap().port();
                            data = Some(passive);
                            // Endereço interno errado, como atrás de um NAT.
                            let reply = format!(
                                "227 Entering Passive Mode (10,9,8,7,{},{}).\r\n",
                                p >> 8,
                                p & 255
                            );
                            out.write_all(reply.as_bytes()).await.unwrap();
                            continue;
                        }
                        "LIST" => {
                            let (mut to, _) = data.take().unwrap().accept().await.unwrap();
                            out.write_all(b"125 abrindo\r\n").await.unwrap();
                            let list = "01-02-24  03:04PM       <DIR>          uma pasta\r\n\
                                        01-02-24  03:04PM                    5 a b.txt\r\n";
                            to.write_all(list.as_bytes()).await.unwrap();
                            drop(to);
                            "226 ok"
                        }
                        l if l.starts_with("LIST -a") => "550 The system cannot find the file.",
                        l if l.starts_with("CWD") || l.starts_with("SIZE") => "550 cannot find",
                        _ => "500 Command not understood",
                    };
                    let reply = format!("{reply}\r\n");
                    out.write_all(reply.as_bytes()).await.unwrap();
                }
            });
        }
    });
    port
}

#[tokio::test]
async fn minimal_server_with_dos_listing() {
    let files = hostdeck_transfer::Files::new(provider(Ftp {
        target: FtpTarget {
            address: "127.0.0.1".into(),
            port: iis().await,
            ..Vs.target()
        },
        delegate: Arc::new(Keys::default()),
        container: "",
    }));
    let at = |path: &str| FileRef {
        side: FileSide::Remote {
            host_id: "h".into(),
        },
        path: path.into(),
    };
    let listing = files.list(&at("")).await.unwrap();
    let found: Vec<_> = listing
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.kind, e.size, e.modified.unwrap() / 1000))
        .collect();
    // 15:04 no servidor, três horas atrás do UTC.
    let time = 1_704_218_640;
    assert_eq!(
        found,
        [
            ("uma pasta", FileKind::Dir, 0, time),
            ("a b.txt", FileKind::File, 5, time)
        ]
    );
    let file = files.stat(&at("/a b.txt")).await.unwrap();
    assert_eq!(file.modified, Some((time + 27) * 1000));
    assert_eq!(code(files.stat(&at("/x")).await), ErrorCode::NotFound);
}
