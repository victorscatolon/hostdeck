use portopus_core::model::{EntityKind, VaultState};
use portopus_core::{Error, ErrorCode};
use portopus_store::StoreEvent;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::SyncEngine;

const FIRST_RETRY: Duration = Duration::from_secs(30);
const MAX_RETRY: Duration = Duration::from_secs(15 * 60);

/// Syncs on startup, when the vault is unlocked, after local changes, at the interval in the
/// preferences and when requested. Dropping it ends the task.
pub struct SyncScheduler {
    cancel: CancellationToken,
}

impl Drop for SyncScheduler {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl SyncEngine {
    /// Starts the scheduler (inside a Tokio runtime). `debounce` is the silence expected after a
    /// local change; continuous edits postpone it by at most ten times that.
    pub fn start(&self, debounce: Duration) -> SyncScheduler {
        let cancel = CancellationToken::new();
        tokio::spawn(run(self.clone(), debounce, cancel.clone()));
        SyncScheduler { cancel }
    }

    /// `None` when the user turned the interval off (0 minutes) or the vault is locked.
    async fn interval(&self) -> Option<Duration> {
        let minutes = self.store().preferences().await.ok()?.sync_interval_minutes;
        (minutes > 0).then(|| Duration::from_secs(u64::from(minutes) * 60))
    }
}

async fn run(engine: SyncEngine, debounce: Duration, cancel: CancellationToken) {
    let mut events = engine.store().subscribe();
    let mut due = Some(Instant::now());
    // First local change not yet sent.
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
    // Locked or off: an event will wake the scheduler when that changes.
    match engine.is_configured().await {
        Ok(true) => engine.sync_once(cancel).await.map(drop),
        Ok(false) => Ok(()),
        Err(e) if e.code == ErrorCode::VaultLocked => Ok(()),
        Err(e) => Err(e),
    }
}

/// Transient failures are retried with increasing delay. Those that depend on the user wait for the
/// normal interval.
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
