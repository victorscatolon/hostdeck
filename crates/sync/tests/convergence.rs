//! Três dispositivos com edições concorrentes, relógios errados, falhas de rede e quedas.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;

use common::{Cloud, Device, NOW, Rng, assert_converged};
use hostdeck_core::model::{Host, Keymap};
use std::sync::Arc;
use std::sync::atomic::Ordering;

const YEAR: u64 = 365 * 24 * 3600 * 1000;

async fn random_edit(d: &Device, rng: &mut Rng, step: u64) {
    let id = format!("host-{}", rng.below(4));
    match rng.below(10) {
        0 => {
            // Excluir o que não existe é um erro esperado aqui.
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

/// Devolve quantas falhas a simulação provocou, para o teste provar que elas ocorreram.
async fn simulate(seed: u64) -> usize {
    let mut rng = Rng::new(seed);
    let cloud = Arc::new(Cloud::default());
    let mut devices = Vec::new();
    // Um dez anos adiantado, um dez atrasado, um certo.
    for (i, now) in [NOW + 10 * YEAR, NOW - 10 * YEAR, NOW]
        .into_iter()
        .enumerate()
    {
        let d = Device::with(&cloud, &format!("d{i}"), seed * 10 + i as u64, now, |o| {
            o.compact_after = 4;
            o.batch_bytes = 1500;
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
        // Relógio que anda, para ou volta.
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
    // Quem deixou um envio pela metade o refaz aqui; até lá os outros acusam o dano.
    for d in &devices {
        let _ = d.sync().await;
    }
    for _ in 0..2 {
        for d in &devices {
            d.sync()
                .await
                .unwrap_or_else(|e| panic!("semente {seed}: {e}"));
        }
    }
    assert_converged(&devices.iter().collect::<Vec<_>>()).await;
    let names = devices[0].host_names().await;
    for d in &devices {
        assert_eq!(d.host_names().await, names, "semente {seed}");
        assert_eq!(d.store.pending_ops().await.unwrap(), 0);
    }
    // Quem entra agora, só com snapshots e o fim dos logs, vê o mesmo.
    let late = Device::new(&cloud, "late").await;
    late.join().await;
    assert_converged(&[&devices[0], &late]).await;
    failures
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn three_devices_converge_despite_faults_and_wrong_clocks() {
    // HOSTDECK_SEEDS amplia a busca fora da execução normal.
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
        "só {failures} falhas simuladas"
    );
}
