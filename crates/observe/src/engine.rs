//! Shares identical queries and holds back a source that asked for a pause. Nothing goes to disk.
use hostdeck_core::{Error, ErrorCode, Result};
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::{OnceCell, Semaphore};

/// Shortest interval between two identical queries.
pub const MIN_INTERVAL: Duration = Duration::from_secs(5);
const PARALLEL_PER_SOURCE: usize = 4;
const DEFAULT_PAUSE: Duration = Duration::from_secs(30);
const MAX_PAUSE: Duration = Duration::from_secs(600);
const MAX_ENTRIES: usize = 400;

struct Entry<T> {
    cell: OnceCell<Arc<T>>,
    finished: Mutex<Option<Instant>>,
}

struct Gate {
    slots: Arc<Semaphore>,
    paused_until: Option<Instant>,
}

type Key = (String, String);

/// Cache of the answers of one kind, by source and query.
pub struct Engine<T> {
    entries: Mutex<HashMap<Key, Arc<Entry<T>>>>,
    gates: Mutex<HashMap<String, Gate>>,
}

impl<T> Default for Engine<T> {
    fn default() -> Self {
        Self {
            entries: Mutex::default(),
            gates: Mutex::default(),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T: Send + Sync> Engine<T> {
    /// Answer of `load`, or one from less than `fresh` ago. Whoever asks for the same thing meanwhile
    /// waits for the same request; if the first one gives up, the next takes over. Failures are not
    /// kept.
    pub async fn get<F, Fut>(
        &self,
        source: &str,
        query: &str,
        fresh: Duration,
        load: F,
    ) -> Result<Arc<T>>
    where
        F: FnOnce() -> Fut + Send,
        Fut: Future<Output = Result<T>> + Send,
    {
        let key = (source.to_owned(), query.to_owned());
        let entry = {
            let mut entries = lock(&self.entries);
            if entries.len() >= MAX_ENTRIES {
                entries.retain(|_, e| lock(&e.finished).is_none_or(|at| at.elapsed() < fresh));
            }
            let expired = entries
                .get(&key)
                .is_some_and(|e| lock(&e.finished).is_some_and(|at| at.elapsed() >= fresh));
            if expired {
                entries.remove(&key);
            }
            entries
                .entry(key)
                .or_insert_with(|| {
                    Arc::new(Entry {
                        cell: OnceCell::new(),
                        finished: Mutex::new(None),
                    })
                })
                .clone()
        };
        entry
            .cell
            .get_or_try_init(|| async {
                let slots = self.enter(source)?;
                let _slot = slots
                    .acquire_owned()
                    .await
                    .map_err(|_| Error::cancelled())?;
                // The pause may have started while waiting for the turn.
                self.enter(source)?;
                match load().await {
                    Ok(value) => {
                        *lock(&entry.finished) = Some(Instant::now());
                        Ok(Arc::new(value))
                    }
                    Err(e) => {
                        self.note_failure(source, &e);
                        Err(e)
                    }
                }
            })
            .await
            .cloned()
    }

    fn enter(&self, source: &str) -> Result<Arc<Semaphore>> {
        let mut gates = lock(&self.gates);
        let gate = gates.entry(source.to_owned()).or_insert_with(|| Gate {
            slots: Arc::new(Semaphore::new(PARALLEL_PER_SOURCE)),
            paused_until: None,
        });
        if let Some(left) = gate
            .paused_until
            .and_then(|t| t.checked_duration_since(Instant::now()))
        {
            return Err(Error::new(
                ErrorCode::RateLimited,
                "the source asked to wait before the next query",
            )
            .with_detail(left.as_secs().max(1).to_string()));
        }
        gate.paused_until = None;
        Ok(gate.slots.clone())
    }

    fn note_failure(&self, source: &str, error: &Error) {
        if error.code != ErrorCode::RateLimited {
            return;
        }
        let pause = error
            .detail
            .as_deref()
            .and_then(|d| d.parse().ok())
            .map_or(DEFAULT_PAUSE, Duration::from_secs)
            .min(MAX_PAUSE);
        if let Some(gate) = lock(&self.gates).get_mut(source) {
            gate.paused_until = Some(Instant::now() + pause);
        }
    }

    /// Forgets a source that was edited or deleted.
    pub fn forget(&self, source: &str) {
        lock(&self.entries).retain(|(s, _), _| s != source);
        lock(&self.gates).remove(source);
    }

    /// Forgets everything, when the vault locks.
    pub fn clear(&self) {
        lock(&self.entries).clear();
        lock(&self.gates).clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[tokio::test]
    async fn identical_queries_run_once() {
        let engine = Engine::<u32>::default();
        let runs = AtomicU32::new(0);
        let ask = || {
            engine.get("s", "q", MIN_INTERVAL, || async {
                tokio::time::sleep(Duration::from_millis(20)).await;
                Ok(runs.fetch_add(1, Ordering::SeqCst))
            })
        };
        let (a, b) = tokio::join!(ask(), ask());
        assert_eq!((*a.unwrap(), *b.unwrap(), *ask().await.unwrap()), (0, 0, 0));
        engine.forget("s");
        assert_eq!(*ask().await.unwrap(), 1);
        let old = engine
            .get("s", "q", Duration::ZERO, || async { Ok(9) })
            .await;
        assert_eq!(*old.unwrap(), 9);
    }

    #[tokio::test]
    async fn giving_up_does_not_take_the_others_down() {
        let engine = Engine::<u32>::default();
        let slow = engine.get("s", "q", MIN_INTERVAL, || async {
            tokio::time::sleep(Duration::from_secs(60)).await;
            Ok(1)
        });
        let other = async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            engine.get("s", "q", MIN_INTERVAL, || async { Ok(2) }).await
        };
        let gives_up = tokio::time::timeout(Duration::from_millis(30), slow);
        let (first, second) = tokio::join!(gives_up, other);
        assert!(first.is_err());
        assert_eq!(*second.unwrap(), 2);
    }

    #[tokio::test]
    async fn a_failure_is_not_kept_and_a_limit_pauses_only_its_source() {
        let engine = Engine::<u32>::default();
        let fail = |code| async move { Err(Error::new(code, "x").with_detail("60")) };
        let e = engine
            .get("s", "q", MIN_INTERVAL, || fail(ErrorCode::Network))
            .await;
        assert_eq!(e.unwrap_err().code, ErrorCode::Network);
        let e = engine
            .get("s", "q", MIN_INTERVAL, || fail(ErrorCode::RateLimited))
            .await;
        assert_eq!(e.unwrap_err().code, ErrorCode::RateLimited);
        let held = engine
            .get("s", "other", MIN_INTERVAL, || async { Ok(1) })
            .await
            .unwrap_err();
        assert_eq!(held.code, ErrorCode::RateLimited);
        let free = engine.get("t", "q", MIN_INTERVAL, || async { Ok(3) }).await;
        assert_eq!(*free.unwrap(), 3);
    }
}
