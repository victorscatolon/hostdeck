//! Operações de arquivo, texto, edição externa e comparação contra o OpenSSH real.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use hostdeck_core::ErrorCode;
use hostdeck_core::files::*;
#[cfg(feature = "external-edit")]
use hostdeck_transfer::{ExternalEditStatus, ExternalEditor};
use hostdeck_transfer::{TransferOptions, folder_apply, folder_compare};
use std::time::Duration;

const NAMES: [&str; 5] = [
    "com espaço.txt",
    "ação 日本 🚀.txt",
    "aspas 'simples'.txt",
    "$(touch x) `y` & ;.txt",
    "-rf",
];

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requer docker/compose.yml"]
async fn browse_create_rename_delete() {
    let env = Env::new().await;
    let mut home = env.r("");
    home.path = String::new();
    let listing = env.files.list(&home).await.unwrap();
    assert_eq!(listing.path, "/home/deck");
    assert_eq!(listing.parent.as_deref(), Some("/home"));

    for name in NAMES {
        env.files.create_file(&env.r(name)).await.unwrap();
    }
    env.files.create_file(&env.r("a \"b\"")).await.unwrap();
    env.files.create_dir(&env.r(".pasta")).await.unwrap();
    let again = env.files.create_dir(&env.r(".pasta")).await.unwrap_err();
    assert_eq!(again.code, ErrorCode::AlreadyExists);
    let again = env.files.create_file(&env.r("-rf")).await.unwrap_err();
    assert_eq!(again.code, ErrorCode::AlreadyExists);

    let listing = env.files.list(&env.r("")).await.unwrap();
    assert_eq!(listing.entries.len(), NAMES.len() + 2);
    assert_eq!(listing.entries[0].name, ".pasta");
    assert!(listing.entries[0].hidden);
    for name in NAMES {
        let entry = listing.entries.iter().find(|e| e.name == name).unwrap();
        assert_eq!(entry.kind, FileKind::File);
        assert_eq!(entry.owner.as_deref(), Some("deck"));
        assert_eq!(entry.group.as_deref(), Some("deck"));
    }

    let to = env.r("-rf").path;
    let taken = env.files.rename(&env.r(NAMES[0]), &to).await.unwrap_err();
    assert_eq!(taken.code, ErrorCode::AlreadyExists);
    let to = env.r("novo 'nome'").path;
    env.files.rename(&env.r(NAMES[0]), &to).await.unwrap();
    let entry = env.files.stat(&env.r("novo 'nome'")).await.unwrap();
    assert_eq!(entry.name, "novo 'nome'");
    let gone = env.files.stat(&env.r(NAMES[0])).await.unwrap_err();
    assert_eq!(gone.code, ErrorCode::NotFound);

    // Nome que não é UTF-8 precisa continuar utilizável.
    env.sh(&format!("touch \"$(printf '{}/caf\\351')\"", env.remote))
        .await;
    let listing = env.files.list(&env.r("")).await.unwrap();
    let raw = listing
        .entries
        .iter()
        .find(|e| e.name.starts_with("caf"))
        .unwrap();
    env.files
        .delete(&[env.r(&raw.name)], &NEVER())
        .await
        .unwrap();
    assert!(
        !env.remote_names()
            .await
            .iter()
            .any(|n| n.starts_with("caf"))
    );

    // Queda com a sessão ociosa: a próxima leitura reconecta sozinha.
    env.proxy.cut();
    tokio::time::sleep(Duration::from_millis(100)).await;
    env.files.list(&env.r("")).await.unwrap();
    assert_eq!(
        env.provider
            .connections
            .load(std::sync::atomic::Ordering::Relaxed),
        2
    );
    env.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requer docker/compose.yml"]
async fn delete_and_chmod_never_follow_symlinks() {
    let env = Env::new().await;
    env.sh(&format!(
        "cd '{}' && mkdir -p fora a/b/c && echo x > fora/x && chmod 600 fora/x && \
         for i in $(seq 300); do echo $i > a/b/f$i; done && ln -s ../../fora a/b/link && \
         ln -s ../fora/x a/arquivo && ln -s nada a/quebrado && ln -s . a/ciclo && chmod 000 a/b/c",
        env.remote
    ))
    .await;
    let listing = env.files.list(&env.r("a")).await.unwrap();
    let find = |n: &str| listing.entries.iter().find(|e| e.name == n).unwrap();
    assert!(find("ciclo").target_is_dir);
    assert_eq!(find("quebrado").kind, FileKind::Symlink);
    assert!(!find("arquivo").target_is_dir);

    env.files
        .chmod(&env.r("a"), 0o640, true, &NEVER())
        .await
        .unwrap();
    let modes = env
        .sh(&format!(
            "cd '{}' && stat -c %a a a/b a/b/c a/b/f1 a/b/f300 fora/x",
            env.remote
        ))
        .await;
    assert_eq!(modes.replace('\n', " "), "750 750 750 640 640 600");

    env.files.delete(&[env.r("a")], &NEVER()).await.unwrap();
    assert_eq!(env.remote_names().await, ["fora"]);
    assert_eq!(env.sh(&format!("cat '{}/fora/x'", env.remote)).await, "x");
    env.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requer docker/compose.yml"]
async fn search_streams_and_cancels() {
    let env = Env::new().await;
    env.sh(&format!(
        "cd '{}' && for d in $(seq 40); do mkdir -p d$d/sub; touch d$d/sub/Alvo-$d.txt; done; \
         ln -s . laço; mkdir proibida; chmod 000 proibida",
        env.remote
    ))
    .await;
    let mut found = Vec::new();
    env.files
        .search(&env.r(""), "alvo", &NEVER(), |batch| found.extend(batch))
        .await
        .unwrap();
    assert_eq!(found.len(), 40);
    let cancel = NEVER();
    let (stop, mut batches) = (cancel.clone(), 0);
    let result = env
        .files
        .search(
            &FileRef {
                path: "/usr".into(),
                ..env.r("")
            },
            "e",
            &cancel,
            |_| {
                batches += 1;
                stop.cancel();
            },
        )
        .await;
    assert_eq!(result.unwrap_err().code, ErrorCode::Cancelled);
    assert_eq!(batches, 1);
    env.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requer docker/compose.yml"]
async fn text_versions() {
    let env = Env::new().await;
    let file = env.r("conf 'a'.txt");
    env.sh(&format!(
        "cd '{}' && printf 'um' > \"conf 'a'.txt\" && chmod 640 \"conf 'a'.txt\" && \
         ln -s \"conf 'a'.txt\" link && printf 'a\\0b' > bin && printf 'caf\\351' > latin && \
         head -c 11000000 /dev/zero | tr '\\0' a > grande && mkdir so && printf velho > so/f && \
         chmod 555 so",
        env.remote
    ))
    .await;
    let text = env.files.read_text(&file).await.unwrap();
    assert_eq!(text.content, "um");

    let v2 = env
        .files
        .write_text(&file, "dois é".into(), Some(&text.version))
        .await
        .unwrap();
    let stat = format!("cd '{}' && stat -c %a \"conf 'a'.txt\"", env.remote);
    assert_eq!(env.sh(&stat).await, "640");
    assert_eq!(env.files.read_text(&file).await.unwrap().version, v2);

    // Mesmo tamanho e mesmo segundo: só o conteúdo revela a mudança.
    env.sh(&format!(
        "cd '{}' && T=$(stat -c %Y \"conf 'a'.txt\") && printf 'DOIS é' > \"conf 'a'.txt\" && \
         touch -d @$T \"conf 'a'.txt\"",
        env.remote
    ))
    .await;
    let stale = env.files.write_text(&file, "tres".into(), Some(&v2)).await;
    assert_eq!(stale.unwrap_err().code, ErrorCode::RemoteChanged);
    assert_eq!(env.files.read_text(&file).await.unwrap().content, "DOIS é");

    // Pelo link, grava no arquivo apontado; sem versão, força.
    env.files
        .write_text(&env.r("link"), "forçado".into(), None)
        .await
        .unwrap();
    assert_eq!(env.files.read_text(&file).await.unwrap().content, "forçado");
    let link = env.files.stat(&env.r("link")).await.unwrap();
    assert_eq!(link.kind, FileKind::Symlink);

    for (name, detail) in [
        ("bin", "binaryFile"),
        ("latin", "unsupportedEncoding"),
        ("grande", "fileTooLarge"),
    ] {
        let err = env.files.read_text(&env.r(name)).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::Unsupported);
        assert_eq!(err.detail.as_deref(), Some(detail));
    }

    // Pasta sem permissão para o temporário: grava direto.
    let direct = env.r("so/f");
    let version = env.files.read_text(&direct).await.unwrap().version;
    env.files
        .write_text(&direct, "novo".into(), Some(&version))
        .await
        .unwrap();
    assert_eq!(env.files.read_text(&direct).await.unwrap().content, "novo");
    assert!(!env.remote_names().await.iter().any(|n| n.contains(".part")));

    env.sh(&format!("rm \"{}/conf 'a'.txt\"", env.remote)).await;
    let gone = env.files.write_text(&file, "x".into(), Some(&v2)).await;
    assert_eq!(gone.unwrap_err().code, ErrorCode::RemoteChanged);
    env.finish().await;
}

#[cfg(feature = "external-edit")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requer docker/compose.yml"]
async fn external_edit() {
    let env = Env::new().await;
    env.sh(&format!(
        "cd '{0}' && printf v1 > 'meu site.conf' && chmod 640 'meu site.conf' && printf z > z",
        env.remote
    ))
    .await;
    let base = env.path("edits");
    let (editor, mut events) = ExternalEditor::new(env.files.clone(), Some(base.clone())).unwrap();
    let file = env.r("meu site.conf");
    let path = editor.open(&file, &NEVER()).await.unwrap();
    assert_eq!(path.file_name().unwrap(), "meu site.conf");
    assert_eq!(std::fs::read(&path).unwrap(), b"v1");
    assert_eq!(editor.open(&file, &NEVER()).await.unwrap(), path);
    let mut next = async || {
        tokio::time::timeout(Duration::from_secs(15), events.recv())
            .await
            .expect("sem evento")
            .unwrap()
    };

    // Gravação direta.
    std::fs::write(&path, "v2").unwrap();
    assert_eq!(next().await.status, ExternalEditStatus::Uploaded);
    let read = async || env.files.read_text(&file).await.unwrap().content;
    assert_eq!(read().await, "v2");

    // Editor que grava um temporário e renomeia por cima.
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, "v3").unwrap();
    std::fs::rename(&temp, &path).unwrap();
    assert_eq!(next().await.status, ExternalEditStatus::Uploaded);
    assert_eq!(read().await, "v3");
    // Editor que move o original para backup e cria outro.
    let backup = path.with_extension("bak");
    std::fs::rename(&path, &backup).unwrap();
    std::fs::write(&path, "v4").unwrap();
    std::fs::remove_file(&backup).unwrap();
    assert_eq!(next().await.status, ExternalEditStatus::Uploaded);
    assert_eq!(read().await, "v4");
    let mode = format!("stat -c %a '{}/meu site.conf'", env.remote);
    assert_eq!(env.sh(&mode).await, "640");

    // Mudou no servidor: avisa e não sobrescreve.
    env.sh(&format!("printf outro > '{}/meu site.conf'", env.remote))
        .await;
    std::fs::write(&path, "v5").unwrap();
    assert_eq!(next().await.status, ExternalEditStatus::RemoteChanged);
    assert_eq!(read().await, "outro");
    editor.upload(&file, true).await.unwrap();
    assert_eq!(next().await.status, ExternalEditStatus::Uploaded);
    assert_eq!(read().await, "v5");

    // Alteração salva logo antes de encerrar ainda é enviada, e nada sobra no disco.
    let other = env.r("z");
    let other_path = editor.open(&other, &NEVER()).await.unwrap();
    std::fs::write(&other_path, "z2").unwrap();
    assert!(editor.shutdown().await.is_empty());
    assert_eq!(env.files.read_text(&other).await.unwrap().content, "z2");
    assert_eq!(std::fs::read_dir(&base).unwrap().count(), 0);

    // Sem conseguir enviar, a cópia do usuário não é apagada.
    let (editor, _events) = ExternalEditor::new(env.files.clone(), Some(base.clone())).unwrap();
    let path = editor.open(&other, &NEVER()).await.unwrap();
    env.sh(&format!("printf diferente > '{}/z'", env.remote))
        .await;
    std::fs::write(&path, "minha").unwrap();
    assert_eq!(editor.shutdown().await, std::slice::from_ref(&path));
    drop(editor);
    let (_again, _) = ExternalEditor::new(env.files.clone(), Some(base)).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"minha");
    env.finish().await;
}

fn summary(changes: &[FolderChange]) -> Vec<(String, FolderAction)> {
    changes
        .iter()
        .map(|c| (c.relative_path.clone(), c.action))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requer docker/compose.yml"]
async fn folder_sync() {
    use FolderAction::*;
    let env = Env::new().await;
    for (path, data) in [
        ("o/igual", "1"),
        ("o/mudou", "novo conteúdo"),
        ("o/sub dir/ação", "2"),
        ("o/sub dir/fundo/x", "3"),
    ] {
        env.put(path, data);
    }
    std::fs::create_dir(env.path("o/vazia")).unwrap();
    env.copy(env.l("o"), env.r("d")).await;
    env.sh(&format!(
        "cd '{}/d' && rm -r 'sub dir/fundo' vazia && touch -d '2020-01-01' mudou && \
         printf velho > mudou && touch -d '2020-01-01' mudou && mkdir -p extra/dentro && \
         echo a > extra/dentro/a && echo b > extra/b && ln -s /etc atalho && echo c > sobra",
        env.remote
    ))
    .await;
    let (source, target) = (env.l("o"), env.r("d"));
    let compare = async |direction| {
        folder_compare(&env.files, &source, &target, direction, &NEVER())
            .await
            .unwrap()
    };
    let mirror = [
        ("mudou", CopyToTarget),
        ("sub dir/fundo", CopyToTarget),
        ("sub dir/fundo/x", CopyToTarget),
        ("vazia", CopyToTarget),
    ];
    let expected = |list: &[(&str, FolderAction)]| -> Vec<(String, FolderAction)> {
        let mut list: Vec<_> = list.iter().map(|(p, a)| (p.to_string(), *a)).collect();
        list.sort_by(|a, b| a.0.cmp(&b.0));
        list
    };
    let changes = compare(SyncDirection::Mirror).await;
    assert_eq!(summary(&changes), expected(&mirror));
    let changes = compare(SyncDirection::MirrorDelete).await;
    let mut all = mirror.to_vec();
    all.extend([
        ("extra", DeleteInTarget),
        ("extra/b", DeleteInTarget),
        ("extra/dentro", DeleteInTarget),
        ("extra/dentro/a", DeleteInTarget),
        ("sobra", DeleteInTarget),
    ]);
    assert_eq!(summary(&changes), expected(&all));

    // Depois da prévia: um item a excluir muda e surge outro na pasta condenada.
    env.sh(&format!(
        "cd '{}/d' && echo mudei > sobra && echo novo > extra/dentro/novo",
        env.remote
    ))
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
    let mut kept: Vec<_> = applied.kept.iter().map(|k| k.0.as_str()).collect();
    kept.sort_unstable();
    assert_eq!(kept, ["extra", "extra/dentro", "sobra"]);
    assert_eq!(applied.deleted, 2);
    assert_eq!(applied.transfers.len(), 1);
    let info = env.settled(&applied.transfers[0]).await;
    assert_eq!(info.state, TransferState::Done, "{info:?}");
    assert_eq!(info.total_files, 2);
    assert_eq!(
        env.sh(&format!("cat '{}/d/mudou'", env.remote)).await,
        "novo conteúdo"
    );
    env.sh(&format!(
        "test -d '{0}/d/vazia' && test -e '{0}/d/extra/dentro/novo'",
        env.remote
    ))
    .await;
    assert!(compare(SyncDirection::Mirror).await.is_empty());

    // Nos dois sentidos, o que falta na origem volta para ela.
    let changes = compare(SyncDirection::Both).await;
    assert!(changes.iter().all(|c| c.action == CopyToSource));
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
    assert_eq!(
        env.settled(&applied.transfers[0]).await.state,
        TransferState::Done
    );
    assert_eq!(env.get("o/extra/dentro/novo"), b"novo\n");
    assert!(compare(SyncDirection::Both).await.is_empty());

    // Caminho adulterado não sai da pasta.
    let mut evil = changes[0].clone();
    evil.relative_path = "../../evil".into();
    evil.source = None;
    let result = folder_apply(
        &env.manager,
        &env.files,
        &source,
        &target,
        &[evil],
        &NEVER(),
    )
    .await;
    assert_eq!(result.unwrap_err().code, ErrorCode::InvalidInput);

    // Pasta ilegível não pode passar por vazia.
    env.sh(&format!("chmod 000 '{}/d/sub dir'", env.remote))
        .await;
    let unreadable = folder_compare(
        &env.files,
        &target,
        &source,
        SyncDirection::MirrorDelete,
        &NEVER(),
    )
    .await;
    assert_eq!(unreadable.unwrap_err().code, ErrorCode::PermissionDenied);
    env.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requer docker/compose.yml"]
async fn server_without_extensions() {
    // Sem posix-rename nem limits: troca com cópia de segurança e blocos de 32 KiB.
    let command = "/usr/lib/ssh/sftp-server -P posix-rename,limits,fsync";
    let env = Env::with(Some(command), 0, TransferOptions::default()).await;
    let hello = r"{ printf '\000\000\000\005\001\000\000\000\003'; sleep 1; } | ";
    let offered = env.sh(&format!("{hello}{command} | tr -d '\\000'")).await;
    assert!(offered.contains("statvfs@openssh.com"), "{offered}");
    assert!(!offered.contains("posix-rename") && !offered.contains("limits"));
    env.sh(&format!(
        "printf antigo > '{}/f' && chmod 600 '{0}/f'",
        env.remote
    ))
    .await;
    let file = env.r("f");
    let version = env.files.read_text(&file).await.unwrap().version;
    env.files
        .write_text(&file, "novo".into(), Some(&version))
        .await
        .unwrap();
    assert_eq!(env.files.read_text(&file).await.unwrap().content, "novo");
    let data = random(5_000_000, 3);
    env.put("g", &data);
    let id = env.start(env.l("g"), env.r("f"), OverwritePolicy::Overwrite);
    assert_eq!(env.settled(&id).await.state, TransferState::Done);
    assert_eq!(env.remote_sha("f").await, sha(&data));
    assert_eq!(env.remote_names().await, ["f"]);
    assert_eq!(
        env.sh(&format!("stat -c %a '{}/f'", env.remote)).await,
        "600"
    );
    env.finish().await;
}
