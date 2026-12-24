use hostdeck_core::model::{EntityKind, VaultState};
use hostdeck_core::{Error, ErrorCode};
use hostdeck_store::StoreEvent;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::SyncEngine;

const FIRST_RETRY: Duration = Duration::from_secs(30);
const MAX_RETRY: Duration = Duration::from_secs(15 * 60);

/// Sincroniza ao iniciar, ao destrancar o cofre, após mudanças locais, no intervalo das
/// preferências e quando pedido. Descartar encerra a tarefa.
pub struct SyncScheduler {
    cancel: CancellationToken,
}

impl Drop for SyncScheduler {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl SyncEngine {
    /// Inicia o agendador (dentro de um runtime Tokio). `debounce` é o silêncio esperado depois
    /// de uma mudança local; edições contínuas adiam no máximo dez vezes esse tempo.
    pub fn start(&self, debounce: Duration) -> SyncScheduler {
        let cancel = CancellationToken::new();
        tokio::spawn(run(self.clone(), debounce, cancel.clone()));
        SyncScheduler { cancel }
    }

    /// `None` quando o usuário desligou o intervalo (0 minutos) ou o cofre está trancado.
    async fn interval(&self) -> Option<Duration> {
        let minutes = self.store().preferences().await.ok()?.sync_interval_minutes;
        (minutes > 0).then(|| Duration::from_secs(u64::from(minutes) * 60))
    }
}

async fn run(engine: SyncEngine, debounce: Duration, cancel: CancellationToken) {
    let mut events = engine.store().subscribe();
    let mut due = Some(Instant::now());
    // Primeira mudança local ainda não enviada.
    let mut changed_at: Option<Instant> = None;
    let mut last_run = Instant::now();
    let mut failures = 0u32;
    loop {
        let timer = async {
            match due {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            biased;
            () = cancel.cancelled() => return,
            () = engine.kicked() => due = Some(Instant::now()),
            event = events.recv() => match event {
                Ok(StoreEvent::Outbox) | Err(RecvError::Lagged(_)) => {
                    refresh(&engine).await;
                    let now = Instant::now();
                    let first = *changed_at.get_or_insert(now);
                    let at = (now + debounce).min(first + debounce * 10);
                    due = Some(at);
                }
                Ok(StoreEvent::Vault(VaultState::Unlocked)) => due = Some(Instant::now()),
                Ok(StoreEvent::Vault(_)) => due = None,
                Ok(StoreEvent::Changed { kind: EntityKind::Setting, .. })
                    if changed_at.is_none() && failures == 0 =>
                {
                    due = engine.interval().await.map(|i| last_run + i);
                }
                Ok(_) => {}
                Err(RecvError::Closed) => return,
            },
            () = timer => {
                changed_at = None;
                last_run = Instant::now();
                due = match attempt(&engine, &cancel).await {
                    Ok(()) => {
                        failures = 0;
                        engine.interval().await.map(|i| last_run + i)
                    }
                    Err(e) => {
                        failures += 1;
                        next_try(&e, failures, engine.interval().await)
                    }
                };
            }
        }
    }
}

async fn refresh(engine: &SyncEngine) {
    if let Err(e) = engine.refresh_status().await {
        tracing::warn!(code = ?e.code, "sync status could not be refreshed");
    }
}

async fn attempt(engine: &SyncEngine, cancel: &CancellationToken) -> Result<(), Error> {
    refresh(engine).await;
    // Trancado ou desligado: um evento vai acordar o agendador quando isso mudar.
    match engine.is_configured().await {
        Ok(true) => engine.sync_once(cancel).await.map(drop),
        Ok(false) => Ok(()),
        Err(e) if e.code == ErrorCode::VaultLocked => Ok(()),
        Err(e) => Err(e),
    }
}

/// Falhas passageiras são repetidas com espera crescente. As que dependem do usuário aguardam o
/// intervalo normal.
fn next_try(e: &Error, failures: u32, interval: Option<Duration>) -> Option<Instant> {
    let transient = matches!(
        e.code,
        ErrorCode::Network | ErrorCode::Timeout | ErrorCode::Io
    );
    let backoff = transient.then(|| {
        FIRST_RETRY
            .saturating_mul(1 << (failures - 1).min(10))
            .min(MAX_RETRY)
    });
    backoff.or(interval).map(|wait| Instant::now() + wait)
}
