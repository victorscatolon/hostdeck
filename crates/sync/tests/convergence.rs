//! Three devices with concurrent edits, wrong clocks, network failures and crashes.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;

use common::{Cloud, Device, NOW, Rng, assert_converged};
use hostdeck_core::model::{Host, Keymap};
use hostdeck_core::notes::{NoteFile, NoteRecord};
use std::sync::Arc;
use std::sync::atomic::Ordering;

const YEAR: u64 = 365 * 24 * 3600 * 1000;

async fn random_edit(d: &Device, rng: &mut Rng, step: u64) {
    if rng.below(2) == 0 {
        return random_note_edit(d, rng, step).await;
    }
    let id = format!("host-{}", rng.below(4));
    match rng.below(10) {
        0 => {
            // Deleting what does not exist is an expected error here.
            let _ = d.store.delete::<Host>(&id).await;
        }
        1 => {
            let mut keys: Keymap = d.store.keymap().await.unwrap();
            keys.insert(format!("action{}", rng.below(3)), format!("Mod+{step}"));
            d.store.set_keymap(&keys).await.unwrap();
        }
        2 => {
            let mut p = d.store.preferences().await.unwrap();
            p.terminal_scrollback = step as u32;
            d.store.set_preferences(&p).await.unwrap();
        }
        n => {
            d.save_host(&id, |h| match n {
                3..=5 => h.name = format!("{}-{step}", d.name),
                6 | 7 => h.address = format!("10.0.0.{step}"),
                _ => h.tags.push(format!("t{step}")),
            })
            .await;
        }
    }
}

async fn random_note_edit(d: &Device, rng: &mut Rng, step: u64) {
    let (note, file) = (format!("n{}", rng.below(3)), format!("f{}", rng.below(4)));
    let trash = (rng.below(2) == 0).then_some(step);
    match rng.below(9) {
        0 => {
            let mut records = Vec::new();
            records.extend(d.store.get(&note).await.map(NoteRecord::Note));
            records.extend(d.store.get(&file).await.map(NoteRecord::File));
            d.store.notes_delete(&records).await.unwrap();
        }
        1..=3 => {
            // Between nothing and several parts; the size tells nothing about who wrote it.
            let size = [0, 300, 700, 2000][rng.below(4) as usize];
            let mut data = vec![step as u8; size];
            data.extend(d.name.bytes().take(size));
            d.add_file(&file, &data).await;
        }
        4 | 5 => {
            if let Ok(mut f) = d.store.get::<NoteFile>(&file).await {
                f.name = format!("{}-{step}", d.name);
                f.trashed_at = trash;
                d.store.save(&f).await.unwrap();
            }
        }
        6 => d.save_note(&note, |n| n.trashed_at = trash).await,
        _ => {
            d.save_note(&note, |n| n.body = format!("{} {step}", d.name))
                .await;
        }
    }
}

/// Every attachment in use has its content, whatever happened to the device that had it.
async fn assert_contents(devices: &[&Device], seed: u64) {
    for d in devices {
        for content in d.store.note_contents().await.unwrap() {
            // A conflict may be about a content its author replaced before sending it.
            if content.files.is_empty() {
                continue;
            }
            let data = d.store.blob(&content.id).await.unwrap();
            let data = data.unwrap_or_else(|| panic!("seed {seed}: {} has no content", d.name));
            assert_eq!(data.len() as u64, content.size, "seed {seed}");
        }
        assert_eq!(d.store.pending_blobs().await.unwrap(), 0, "seed {seed}");
    }
}

/// Returns how many failures the simulation caused, so the test can prove they happened.
async fn simulate(seed: u64) -> usize {
    let mut rng = Rng::new(seed);
    let cloud = Arc::new(Cloud::default());
    let mut devices = Vec::new();
    // One ten years ahead, one ten years behind, one right.
    for (i, now) in [NOW + 10 * YEAR, NOW - 10 * YEAR, NOW]
        .into_iter()
        .enumerate()
    {
        let d = Device::with(&cloud, &format!("d{i}"), seed * 10 + i as u64, now, |o| {
            o.compact_after = 4;
            o.batch_bytes = 1500;
            o.blob_part_bytes = 700;
        })
        .await;
        if i == 0 {
            d.create().await;
        } else {
            d.join().await;
        }
        d.link.fault_rate.store(12, Ordering::SeqCst);
        devices.push(d);
    }
    let mut failures = 0;
    for step in 0..60 {
        let d = &mut devices[rng.below(3) as usize];
        // Clock that moves, stops or goes back.
        let now = d.clock.load(Ordering::SeqCst);
        let moved = now + rng.below(5000) - rng.below(5000).min(now);
        d.clock.store(moved, Ordering::SeqCst);
        if rng.below(100) < 60 {
            random_edit(d, &mut rng, step).await;
        } else {
            if d.sync().await.is_err() {
                failures += 1;
            }
            if rng.below(3) == 0 {
                d.restart().await;
            }
        }
    }
    for d in &devices {
        d.link.fault_rate.store(0, Ordering::SeqCst);
    }
    // Whoever left an upload halfway redoes it here; until then the others report the damage.
    for d in &devices {
        let _ = d.sync().await;
    }
    for _ in 0..2 {
        for d in &devices {
            d.sync()
                .await
                .unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        }
    }
    assert_converged(&devices.iter().collect::<Vec<_>>()).await;
    assert_contents(&devices.iter().collect::<Vec<_>>(), seed).await;
    let names = devices[0].host_names().await;
    for d in &devices {
        assert_eq!(d.host_names().await, names, "seed {seed}");
        assert_eq!(d.store.pending_ops().await.unwrap(), 0);
    }
    // Whoever joins now, with only snapshots and the ends of the logs, sees the same.
    let late = Device::new(&cloud, "late").await;
    late.join().await;
    assert_converged(&[&devices[0], &late]).await;
    assert_contents(&[&late], seed).await;
    failures
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn three_devices_converge_despite_faults_and_wrong_clocks() {
    // HOSTDECK_SEEDS widens the search outside the normal run.
    let seeds = std::env::var("HOSTDECK_SEEDS").map_or(40, |s| s.parse().unwrap());
    let runs: Vec<_> = (1..=seeds)
        .map(|seed| tokio::spawn(simulate(seed)))
        .collect();
    let mut failures = 0;
    for run in runs {
        failures += run.await.unwrap();
    }
    assert!(
        failures as u64 > seeds * 2,
        "only {failures} simulated failures"
    );
}
