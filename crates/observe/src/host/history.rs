//! Readings kept in memory while something is open, so that a current value becomes a series.
use hostdeck_core::observe::{Series, TimeRange, Unit};
use std::collections::{BTreeMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_AGE_MS: u64 = 24 * 3600 * 1000;
/// Without readings for longer than this, the line is interrupted.
const GAP_MS: u64 = 10 * 60 * 1000;
/// A period that ends this close to now includes a reading made after it was asked for.
const LIVE_MS: u64 = 15_000;
/// Difference between the clocks that is only the delay of the command.
const SAME_CLOCK_MS: i64 = 5_000;

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

pub(crate) fn is_live(range: TimeRange) -> bool {
    range.to_ms.saturating_add(LIVE_MS) >= now_ms()
}

pub(crate) struct History<T> {
    items: VecDeque<(u64, T)>,
    max: usize,
    /// How far ahead of this computer the clock of the readings is.
    ahead_ms: i64,
}

impl<T> History<T> {
    pub fn new(max: usize) -> Self {
        Self {
            items: VecDeque::new(),
            max: max.max(4),
            ahead_ms: 0,
        }
    }

    pub fn set_max(&mut self, max: usize) {
        self.max = max.max(4);
        while self.items.len() > self.max {
            self.thin();
        }
    }

    /// `at_ms` is in the clock of whoever was read, just now.
    pub fn push(&mut self, at_ms: u64, item: T) {
        let ahead = i64::try_from(at_ms).unwrap_or(0) - i64::try_from(now_ms()).unwrap_or(0);
        self.ahead_ms = if ahead.abs() > SAME_CLOCK_MS {
            ahead
        } else {
            0
        };
        // The clock may have been set back.
        while self.items.back().is_some_and(|(at, _)| *at >= at_ms) {
            self.items.pop_back();
        }
        self.items.push_back((at_ms, item));
        while self
            .items
            .front()
            .is_some_and(|(at, _)| at + MAX_AGE_MS < at_ms)
        {
            self.items.pop_front();
        }
        if self.items.len() > self.max {
            self.thin();
        }
    }

    /// Drops every other reading of the older half: the period stays, with less detail.
    fn thin(&mut self) {
        let half = self.items.len() / 2;
        let mut index = 0;
        self.items.retain(|_| {
            index += 1;
            index > half || index % 2 == 0
        });
    }

    pub fn last(&self) -> Option<&T> {
        self.items.back().map(|(_, item)| item)
    }

    /// Latest reading of each interval of the period.
    pub fn points(
        &self,
        range: TimeRange,
        max_points: u32,
        value: impl Fn(&T) -> Option<f64>,
    ) -> Vec<(u64, Option<f64>)> {
        let from = range.from_ms.saturating_add_signed(self.ahead_ms);
        let to = if is_live(range) {
            u64::MAX
        } else {
            range.to_ms.saturating_add_signed(self.ahead_ms)
        };
        let step = range.step_secs(max_points) * 1000;
        let mut points: Vec<(u64, Option<f64>)> = Vec::new();
        for (at, item) in self.items.iter().filter(|(at, _)| (from..=to).contains(at)) {
            match points.last().map(|(last, _)| *last) {
                Some(last) if last / step == at / step => {
                    points.pop();
                }
                Some(last) if at - last > GAP_MS => points.push((last + 1, None)),
                _ => {}
            }
            points.push((*at, value(item)));
        }
        points
    }

    pub fn series(
        &self,
        name: &str,
        unit: Unit,
        range: TimeRange,
        max_points: u32,
        value: impl Fn(&T) -> Option<f64>,
    ) -> Series {
        Series {
            name: name.to_owned(),
            labels: BTreeMap::new(),
            unit,
            points: self.points(range, max_points, value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(h: &History<f64>, max_points: u32) -> Vec<(u64, Option<f64>)> {
        let to_ms = now_ms();
        let range = TimeRange {
            from_ms: to_ms - 3_600_000,
            to_ms,
        };
        h.points(range, max_points, |v| Some(*v))
    }

    #[test]
    fn grows_thins_and_shows_gaps() {
        let mut h = History::new(8);
        let base = now_ms() - 1_800_000;
        h.push(base, 1.0);
        h.push(base + 5_000, 2.0);
        h.push(base + 1_800_000, 3.0);
        let points = all(&h, 3600);
        assert_eq!(points.len(), 4);
        assert_eq!(points[2], (base + 5_001, None));
        assert_eq!(points[3], (base + 1_800_000, Some(3.0)));
        // A single interval keeps the latest.
        assert_eq!(all(&h, 1).last().unwrap().1, Some(3.0));
        for i in 0..100 {
            h.push(base + 1_800_000 + i, 4.0);
        }
        assert!(h.items.len() <= 8);
    }

    #[test]
    fn a_clock_that_is_off_still_matches_the_period() {
        let mut h = History::new(8);
        let at = now_ms() - 7_200_000;
        h.push(at, 1.0);
        assert_eq!(all(&h, 100), [(at, Some(1.0))]);
        let old = TimeRange {
            from_ms: 0,
            to_ms: 1_000_000,
        };
        assert!(h.points(old, 10, |v| Some(*v)).is_empty());
    }
}
