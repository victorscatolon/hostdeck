use serde::{Deserialize, Serialize};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};
use ts_rs::TS;

/// Hybrid logical clock. The derived order (ms, counter, device) is total and the same on all
/// devices.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Hlc {
    pub ms: u64,
    pub counter: u32,
    pub device: String,
}

/// Generates ever-increasing instants, even if the system clock goes backwards.
pub struct Clock {
    device: String,
    last: Mutex<(u64, u32)>,
    now: Box<dyn Fn() -> u64 + Send + Sync>,
}

impl Clock {
    pub fn new(device: impl Into<String>, last: Option<&Hlc>) -> Self {
        Self::with_source(device, last, || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64)
        })
    }

    /// Injectable time source, to simulate wrong clocks in tests.
    pub fn with_source(
        device: impl Into<String>,
        last: Option<&Hlc>,
        now: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Self {
        Self {
            device: device.into(),
            last: Mutex::new(last.map_or((0, 0), |h| (h.ms, h.counter))),
            now: Box::new(now),
        }
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    pub fn tick(&self) -> Hlc {
        let wall = (self.now)();
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        *last = if wall > last.0 {
            (wall, 0)
        } else {
            next(*last)
        };
        Hlc {
            ms: last.0,
            counter: last.1,
            device: self.device.clone(),
        }
    }

    /// Incorporates a remote instant: the next `tick` will be greater than it.
    pub fn observe(&self, remote: &Hlc) {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        *last = (*last).max((remote.ms, remote.counter));
    }
}

fn next((ms, counter): (u64, u32)) -> (u64, u32) {
    counter.checked_add(1).map_or((ms + 1, 0), |c| (ms, c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn stays_monotonic_when_wall_clock_goes_back() {
        let t = Arc::new(AtomicU64::new(1000));
        let src = t.clone();
        let c = Clock::with_source("a", None, move || src.load(Ordering::SeqCst));
        let first = c.tick();
        t.store(10, Ordering::SeqCst);
        assert!(c.tick() > first);
    }

    #[test]
    fn tick_after_observe_is_greater() {
        let c = Clock::with_source("a", None, || 5);
        let remote = Hlc {
            ms: 900,
            counter: u32::MAX,
            device: "z".into(),
        };
        c.observe(&remote);
        assert!(c.tick() > remote);
    }
}
