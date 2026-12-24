//! Transfer queue against the real OpenSSH.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use hostdeck_core::ErrorCode;
use hostdeck_core::files::*;
use hostdeck_transfer::{TransferManager, TransferOptions};
use std::time::{Duration, Instant};

const BIG: usize = 200 * 1024 * 1024;

fn options(parallel: usize, auto_retries: u32) -> TransferOptions {
    TransferOptions {
        parallel,
        auto_retries,
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker/compose.yml"]
async fn big_file_both_ways() {
    let env = Env::new().await;
    let data = random(BIG, 1);
    let hash = sha(&data);
    env.put("big.bin", &data);
    drop(data);
    let size = BIG as u64;

    let start = Instant::now();
    env.copy(env.l("big.bin"), env.r("a.bin")).await;
    println!("upload 200 MB: {:.0} MiB/s", mbps(size, start.elapsed()));
    assert_eq!(env.remote_sha("a.bin").await, hash);

    let start = Instant::now();
    env.copy(env.r("a.bin"), env.l("back.bin")).await;
    println!("download 200 MB: {:.0} MiB/s", mbps(size, start.elapsed()));
    assert_eq!(sha_file(&env.path("back.bin")), hash);

    // The modification date travels along.
    let local = std::fs::metadata(env.path("big.bin"))
        .unwrap()
        .modified()
        .unwrap();
    let local = local
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let remote = env.files.stat(&env.r("a.bin")).await.unwrap();
    assert_eq!(remote.modified.unwrap() / 1000, local);
    env.finish().await;
}

/// On Windows, WSL's localhost forwarding hangs under heavy traffic in both directions; see
/// docs/decisions/0034.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker/compose.yml"]
async fn big_file_between_servers() {
    let env = Env::new().await;
    let size = BIG as u64;
    env.sh(&format!(
        "head -c {BIG} /dev/urandom > '{}/a.bin'",
        env.remote
    ))
    .await;
    let hash = env.remote_sha("a.bin").await;
    let start = Instant::now();
    env.copy(env.r("a.bin"), env.r("b.bin")).await;
    println!(
        "remote->remote 200 MB: {:.0} MiB/s",
        mbps(size, start.elapsed())
    );
    assert_eq!(env.remote_sha("b.bin").await, hash);
    env.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker/compose.yml"]
async fn throughput_with_latency() {
    // 25 ms each way: 50 ms round trip.
    let env = Env::with(None, 25, options(3, 0)).await;
    let size = 64 * 1024 * 1024;
    let data = random(size, 2);
    env.put("a", &data);
    let start = Instant::now();
    env.copy(env.l("a"), env.r("a")).await;
    println!(
        "upload, 50 ms: {:.1} MiB/s",
        mbps(size as u64, start.elapsed())
    );
    assert_eq!(env.remote_sha("a").await, sha(&data));
    let start = Instant::now();
    env.copy(env.r("a"), env.l("b")).await;
    println!(
        "download, 50 ms: {:.1} MiB/s",
        mbps(size as u64, start.elapsed())
    );
    assert!(env.get("b") == data);

    for i in 0..500 {
        env.put(&format!("p/{}/f{i}", i % 10), format!("file {i}"));
    }
    let start = Instant::now();
    env.copy(env.l("p"), env.r("p")).await;
    println!(
        "upload of 500 small files, 50 ms: {:.1} s",
        start.elapsed().as_secs_f64()
    );
    let start = Instant::now();
    env.copy(env.r("p"), env.l("q")).await;
    println!(
        "download of 500 small files, 50 ms: {:.1} s",
        start.elapsed().as_secs_f64()
    );
    assert_eq!(env.get("q/3/f13"), b"file 13");
    env.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker/compose.yml"]
async fn thousands_of_small_files() {
    let env = Env::new().await;
    const COUNT: usize = 5000;
    for i in 0..COUNT {
        let name = format!("many/d{}/sub {}/file {i} é.txt", i % 25, i % 4);
        env.put(&name, format!("content {i}").repeat(i % 50));
    }
    let start = Instant::now();
    let info = env.copy(env.l("many"), env.r("many")).await;
    println!(
        "upload of {COUNT} files: {:.1} s",
        start.elapsed().as_secs_f64()
    );
    assert_eq!(info.total_files as usize, COUNT);
    let start = Instant::now();
    env.copy(env.r("many"), env.l("back")).await;
    println!(
        "download of {COUNT} files: {:.1} s",
        start.elapsed().as_secs_f64()
    );
    for i in 0..COUNT {
        let name = format!("d{}/sub {}/file {i} é.txt", i % 25, i % 4);
        let expected = format!("content {i}").repeat(i % 50).into_bytes();
        assert!(env.get(&format!("back/{name}")) == expected, "{name}");
    }
    let start = Instant::now();
    env.files.delete(&[env.r("many")], &NEVER()).await.unwrap();
    println!(
        "deletion of {COUNT} files: {:.1} s",
        start.elapsed().as_secs_f64()
    );
    assert!(env.remote_names().await.is_empty());
    env.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker/compose.yml"]
async fn dropped_connection_resumes_and_keeps_the_original() {
    let env = Env::with(None, 5, options(2, 0)).await;
    let data = random(120 * 1024 * 1024, 4);
    env.put("new.bin", &data);
    env.sh(&format!("printf original > '{}/target.bin'", env.remote))
        .await;
    let half = 40 * 1024 * 1024;

    let id = env.start(
        env.l("new.bin"),
        env.r("target.bin"),
        OverwritePolicy::Overwrite,
    );
    env.until(&id, |t| t.done_bytes > half).await;
    env.proxy.cut();
    let info = env.settled(&id).await;
    assert_eq!(info.state, TransferState::Failed, "{info:?}");
    assert_eq!(info.error.unwrap().code, ErrorCode::Network);
    assert_eq!(
        env.sh(&format!("cat '{}/target.bin'", env.remote)).await,
        "original"
    );
    env.manager.retry(&id).unwrap();
    let resumed = env
        .until(&id, |t| {
            t.state == TransferState::Running && t.done_bytes > 0
        })
        .await;
    assert!(resumed.done_bytes > half / 2, "{resumed:?}");
    assert_eq!(env.settled(&id).await.state, TransferState::Done);
    assert_eq!(env.remote_sha("target.bin").await, sha(&data));

    // In the other direction, with a new task in `Resume`, as after reopening the app.
    let id = env.start(env.r("target.bin"), env.l("back"), OverwritePolicy::Ask);
    env.until(&id, |t| t.done_bytes > half).await;
    env.proxy.cut();
    assert_eq!(env.settled(&id).await.state, TransferState::Failed);
    assert!(!env.path("back").exists());
    let id = env.start(env.r("target.bin"), env.l("back"), OverwritePolicy::Resume);
    let first = env
        .until(&id, |t| {
            t.state == TransferState::Running && t.done_bytes > 0
        })
        .await;
    assert!(first.done_bytes > half / 2, "{first:?}");
    assert_eq!(env.settled(&id).await.state, TransferState::Done);
    assert!(env.get("back") == data);
    assert_eq!(env.remote_names().await, ["target.bin"]);
    env.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker/compose.yml"]
async fn reconnects_alone_in_the_middle_of_a_folder() {
    let env = Env::with(None, 5, options(2, 3)).await;
    for i in 0..1500 {
        env.put(&format!("p/{i}"), random(5000, i));
    }
    let id = env.start(env.l("p"), env.r("p"), OverwritePolicy::Ask);
    for n in [200, 700] {
        env.until(&id, |t| t.done_files > n).await;
        env.proxy.cut();
    }
    let info = env.settled(&id).await;
    assert_eq!(info.state, TransferState::Done, "{info:?}");
    assert_eq!(info.done_files, 1500);
    env.copy(env.r("p"), env.l("q")).await;
    for i in 0..1500 {
        assert!(env.get(&format!("q/{i}")) == random(5000, i), "{i}");
    }
    let left = format!("find '{}' -name '.hostdeck*' | wc -l", env.remote);
    assert_eq!(env.sh(&left).await, "0");
    env.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker/compose.yml"]
async fn pause_resume_cancel() {
    let env = Env::with(None, 5, options(1, 0)).await;
    let data = random(100 * 1024 * 1024, 5);
    env.put("a", &data);
    env.sh(&format!("printf original > '{}/c'", env.remote))
        .await;
    let mut updates = env.manager.subscribe();
    assert!(updates.next().await.unwrap().is_empty());
    let id = env.start(env.l("a"), env.r("a"), OverwritePolicy::Ask);
    let waiting = env.start(env.l("a"), env.r("b"), OverwritePolicy::Ask);
    env.until(&id, |t| t.done_bytes > 30 * 1024 * 1024).await;
    assert_eq!(env.info(&waiting).state, TransferState::Queued);
    env.manager.cancel(&waiting).unwrap();
    env.manager.pause(&id).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let paused = env.info(&id);
    assert_eq!(paused.state, TransferState::Paused);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(env.info(&id).done_bytes, paused.done_bytes);
    env.manager.resume(&id).unwrap();
    let info = env.settled(&id).await;
    assert_eq!(info.state, TransferState::Done);
    assert_eq!(env.remote_sha("a").await, sha(&data));

    // Pause and resume right away, without waiting.
    let id = env.start(env.r("a"), env.l("v"), OverwritePolicy::Ask);
    for _ in 0..5 {
        tokio::time::sleep(Duration::from_millis(60)).await;
        env.manager.pause(&id).unwrap();
        env.manager.resume(&id).unwrap();
    }
    assert_eq!(env.settled(&id).await.state, TransferState::Done);
    assert!(env.get("v") == data);

    let id = env.start(env.l("a"), env.r("c"), OverwritePolicy::Overwrite);
    env.until(&id, |t| t.done_bytes > 30 * 1024 * 1024).await;
    env.manager.cancel(&id).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(env.info(&id).state, TransferState::Cancelled);
    assert_eq!(env.remote_names().await, ["a", "c"]);
    assert_eq!(env.sh(&format!("cat '{}/c'", env.remote)).await, "original");

    // Accumulated updates arrive together and respect the interval.
    let first = updates.next().await.unwrap();
    assert_eq!(first.len(), 4);
    env.manager.retry(&id).unwrap();
    let start = Instant::now();
    let mut count = 0;
    let last = loop {
        let items = updates.next().await.unwrap();
        count += 1;
        assert!(items.iter().all(|t| t.id == id));
        if items[0].state == TransferState::Done {
            break items[0].clone();
        }
        assert!(items[0].bytes_per_second < 10 * 1024 * 1024 * 1024);
    };
    assert_eq!(last.done_bytes, last.total_bytes);
    let limit = start.elapsed().as_millis() / 200 + 2;
    assert!(count <= limit, "{count} updates, limit {limit}");
    assert_eq!(env.remote_sha("c").await, sha(&data));
    env.manager.clear_finished();
    assert!(env.manager.list().is_empty());
    env.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker/compose.yml"]
async fn conflicts() {
    let env = Env::new().await;
    for name in ["p/a.txt", "p/b.txt", "p/c.txt", "p/new.txt"] {
        env.put(name, "local");
    }
    let reset = format!(
        "cd '{0}' && rm -rf p && mkdir p && cd p && for f in a b c; do echo remote > $f.txt; done",
        env.remote
    );
    let dump = format!("cd '{}/p' && ls && cat a.txt b.txt c.txt", env.remote);
    env.sh(&reset).await;

    let id = env.start(env.l("p"), env.r("p"), OverwritePolicy::Ask);
    let info = env.settled(&id).await;
    assert_eq!(info.state, TransferState::Conflict);
    assert_eq!(info.current_file.as_deref(), Some("a.txt"));
    env.manager
        .resolve(&id, OverwritePolicy::Overwrite, false)
        .unwrap();
    let info = env.settled(&id).await;
    assert_eq!(info.current_file.as_deref(), Some("b.txt"));
    env.manager
        .resolve(&id, OverwritePolicy::Skip, false)
        .unwrap();
    env.manager
        .resolve(&id, OverwritePolicy::Rename, true)
        .unwrap();
    let info = env.settled(&id).await;
    assert_eq!(info.state, TransferState::Done, "{info:?}");
    assert_eq!((info.done_files, info.total_files), (4, 4));
    assert_eq!(info.done_bytes, info.total_bytes);
    assert_eq!(
        env.sh(&dump).await,
        "a.txt\nb.txt\nc (2).txt\nc.txt\nnew.txt\nlocalremote\nremote"
    );

    // Several tasks from the same call answer together.
    env.sh(&reset).await;
    let requests = ["a.txt", "b.txt", "c.txt"].map(|n| TransferRequest {
        source: env.l(&format!("p/{n}")),
        target: env.r(&format!("p/{n}")),
        policy: OverwritePolicy::Ask,
    });
    let ids = env.manager.enqueue(requests.to_vec());
    env.settled(&ids[0]).await;
    env.manager
        .resolve(&ids[0], OverwritePolicy::Overwrite, true)
        .unwrap();
    for id in &ids {
        let done = env.until(id, |t| t.state == TransferState::Done).await;
        assert!(done.error.is_none());
    }
    let id = env.start(env.l("p/a.txt"), env.r("p/a.txt"), OverwritePolicy::Skip);
    assert_eq!(env.settled(&id).await.state, TransferState::Skipped);
    // Same call repeated for the same destination: the second must not overwrite silently.
    let twice = TransferRequest {
        source: env.l("p/a.txt"),
        target: env.r("dup"),
        policy: OverwritePolicy::Ask,
    };
    let ids = env.manager.enqueue(vec![twice.clone(), twice]);
    let mut states = Vec::new();
    for id in &ids {
        states.push(env.settled(id).await.state);
    }
    assert!(states.contains(&TransferState::Done) && states.contains(&TransferState::Conflict));
    env.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker/compose.yml"]
async fn permissions_links_and_failures() {
    let env = Env::new().await;
    env.sh(&format!(
        "cd '{}' && mkdir -p o/ro o/closed && echo x > o/ro/f && chmod 750 o/ro/f && \
         chmod 555 o/ro && echo s > o/secret && chmod 600 o/secret && ln -s secret o/link && \
         ln -s /etc o/etc && touch -d '2021-02-03 04:05:06' o/secret o/ro && \
         mkfifo o/fifo && echo n > o/no && chmod 000 o/no",
        env.remote
    ))
    .await;
    let id = env.start(env.r("o"), env.r("d"), OverwritePolicy::Ask);
    let info = env.settled(&id).await;
    // The unreadable one fails alone; the rest is copied.
    assert_eq!(info.state, TransferState::Failed);
    let error = info.error.unwrap();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
    assert_eq!(error.detail.as_deref(), Some("no"));
    env.sh(&format!("chmod 644 '{}/o/no'", env.remote)).await;
    env.manager.retry(&id).unwrap();
    let info = env.settled(&id).await;
    assert_eq!(info.state, TransferState::Done, "{info:?}");
    assert_eq!(
        info.error.unwrap().detail.as_deref(),
        Some("etc\nfifo"),
        "reports what was not copied"
    );
    let stat = env
        .sh(&format!(
            "cd '{}/d' && stat -c '%a %F' ro ro/f secret link && stat -c %y ro secret && ls",
            env.remote
        ))
        .await;
    let lines: Vec<_> = stat.lines().collect();
    assert_eq!(
        &lines[..4],
        [
            "555 directory",
            "750 regular file",
            "600 regular file",
            "600 regular file"
        ]
    );
    assert!(
        lines[4..6]
            .iter()
            .all(|l| l.starts_with("2021-02-03 04:05:06"))
    );
    assert_eq!(&lines[6..], ["closed", "link", "no", "ro", "secret"]);

    // Destination without permission: clear error, no automatic retry.
    env.put("x", "x");
    let mut target = env.r("");
    target.path = "/etc/hostdeck-test".into();
    let id = env.start(env.l("x"), target, OverwritePolicy::Ask);
    let info = env.settled(&id).await;
    assert_eq!(info.error.unwrap().code, ErrorCode::PermissionDenied);
    // Folder into itself.
    let id = env.start(env.r("o"), env.r("o/ro/x"), OverwritePolicy::Ask);
    let info = env.settled(&id).await;
    assert_eq!(info.error.unwrap().code, ErrorCode::InvalidInput);
    // Existing file in a folder without write permission: write directly and keep the mode.
    let id = env.start(env.l("x"), env.r("o/ro/f"), OverwritePolicy::Overwrite);
    assert_eq!(env.settled(&id).await.state, TransferState::Done);
    let check = format!("cat '{0}/o/ro/f'; stat -c ' %a' '{0}/o/ro/f'", env.remote);
    assert_eq!(env.sh(&check).await, "x 750");
    env.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker/compose.yml"]
async fn hostile_and_odd_names() {
    let env = Env::new().await;
    env.sh(&format!(
        "cd '{}' && mkdir o && cd o && echo 1 > '..\\..\\escape.txt' && echo 2 > 'C:\\escape2.txt' && \
         echo 3 > 'nul' && echo 4 > 'a:b' && echo 5 > 'end.' && echo 6 > A.txt && \
         echo 7 > a.txt && echo 8 > 'quotes \" and ação.txt' && mkdir '..\\folder' && \
         echo 9 > '..\\folder/x'",
        env.remote
    ))
    .await;
    env.copy(env.r("o"), env.l("downloaded/o")).await;
    let count = |dir: &str| std::fs::read_dir(env.path(dir)).unwrap().count();
    assert_eq!(count(""), 1, "nothing outside the folder");
    assert_eq!(count("downloaded"), 1);
    assert_eq!(count("downloaded/o"), 9);
    if cfg!(windows) {
        assert_eq!(env.get("downloaded/o/..%5C..%5Cescape.txt"), b"1\n");
        assert_eq!(env.get("downloaded/o/a%3Ab"), b"4\n");
        assert_eq!(env.get("downloaded/o/..%5Cfolder/x"), b"9\n");
        let pair = [
            env.get("downloaded/o/A.txt"),
            env.get("downloaded/o/a (2).txt"),
        ];
        assert_eq!(pair, [b"6\n", b"7\n"]);

        // Single item, with the destination built by the UI from the server's name.
        let mut target = env.l("downloaded");
        target.path.push_str("\\..\\..\\escape.txt");
        let info = env.copy(env.r("o/..\\..\\escape.txt"), target).await;
        assert!(
            info.target
                .path
                .ends_with("downloaded\\..%5C..%5Cescape.txt")
        );
        assert_eq!(count(""), 1);
    }
    env.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker/compose.yml"]
async fn parallelism_changes_at_runtime() {
    let env = Env::with(None, 5, options(1, 0)).await;
    env.put("a", random(40 * 1024 * 1024, 9));
    let requests = (0..6).map(|i| TransferRequest {
        source: env.l("a"),
        target: env.r(&i.to_string()),
        policy: OverwritePolicy::Ask,
    });
    let ids = env.manager.enqueue(requests.collect());
    let running = || {
        let list = env.manager.list();
        list.iter()
            .filter(|t| t.state == TransferState::Running)
            .count()
    };
    env.until(&ids[0], |t| t.done_bytes > 0).await;
    assert_eq!(running(), 1);
    env.manager.set_parallel(4);
    env.until(&ids[3], |t| t.state == TransferState::Running)
        .await;
    assert!(running() >= 2);
    for id in &ids {
        let info = env.settled(id).await;
        assert_eq!(info.state, TransferState::Done, "{info:?}");
    }
    let hash = sha_file(&env.path("a"));
    for i in 0..6 {
        assert_eq!(env.remote_sha(&i.to_string()).await, hash);
    }
    env.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker/compose.yml"]
async fn shutdown_keeps_partials_for_the_next_run() {
    let env = Env::with(None, 5, options(2, 0)).await;
    let data = random(60 * 1024 * 1024, 7);
    env.put("a", &data);
    let request = TransferRequest {
        source: env.l("a"),
        target: env.r("a"),
        policy: OverwritePolicy::Ask,
    };
    let id = env.manager.enqueue(vec![request.clone()]).remove(0);
    env.until(&id, |t| t.done_bytes > 30 * 1024 * 1024).await;
    env.manager.shutdown().await;
    assert_eq!(env.info(&id).state, TransferState::Paused);
    let names = env.remote_names().await;
    assert!(names.len() == 1 && names[0].ends_with(".part"), "{names:?}");

    let next = TransferManager::new(env.files.clone(), options(2, 0));
    let mut updates = next.subscribe();
    next.enqueue(vec![TransferRequest {
        policy: OverwritePolicy::Resume,
        ..request
    }]);
    let mut first = 0;
    loop {
        let items = updates.next().await.unwrap();
        let Some(item) = items.first() else { continue };
        if first == 0 {
            first = item.done_bytes;
        }
        if item.state == TransferState::Done {
            break;
        }
        assert!(item.error.is_none(), "{item:?}");
    }
    assert!(
        first > 15 * 1024 * 1024,
        "started over from scratch: {first}"
    );
    assert_eq!(env.remote_sha("a").await, sha(&data));
    assert_eq!(env.remote_names().await, ["a"]);
    env.finish().await;
}
