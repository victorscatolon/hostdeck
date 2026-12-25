//! Follows an engine: its events say when to read the list again, and the use of CPU and memory is
//! read from time to time.
use crate::api::{Api, segment};
use crate::client::{Reply, dropped};
use crate::wire::{Event, Stats, nanos};
use futures::StreamExt;
use hostdeck_core::containers::{ContainerEvent, ContainerItem, ContainerState, ContainerStats};
use hostdeck_core::{ErrorCode, Result};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, MissedTickBehavior, interval_at, sleep, sleep_until};
use tokio_util::sync::CancellationToken;

/// A change waits for the others of the same burst, but not forever.
const QUIET: Duration = Duration::from_millis(200);
const PATIENCE: Duration = Duration::from_secs(1);
const STATS: Duration = Duration::from_secs(3);
/// "Up 9 minutes" gets old without any event. Podman also does not tell every change of health.
const REFRESH: Duration = Duration::from_secs(20);
const MAX_LINE: usize = 1024 * 1024;

pub(crate) async fn follow(
    api: &Api,
    sender: &mpsc::Sender<ContainerEvent>,
    cancel: &CancellationToken,
) -> Result<()> {
    // The engine may say that the subscription is ready a moment before it is: it also sends what
    // happened since the second before.
    let since = api.refresh(cancel).await?.now;
    let filters = r#"{"type":["container","image","volume","network"]}"#;
    let mut path = format!("/events?filters={}", segment(filters));
    if let Some(since) = since {
        path.push_str(&format!("&since={since}"));
    }
    let events = api.stream(&path, cancel).await?;
    let list = api.list(cancel).await?;
    let (running, watched) = watch::channel(ids_running(&list));
    let first = ContainerEvent::List {
        containers: list.clone(),
    };
    if sender.send(first).await.is_err() {
        return Ok(());
    }
    tokio::select! {
        r = follow_events(api, events, list, &running, sender, cancel) => r,
        () = follow_stats(api, &watched, sender, cancel) => Ok(()),
    }
}

fn ids_running(list: &[ContainerItem]) -> Vec<String> {
    list.iter()
        .filter(|c| c.state == ContainerState::Running)
        .map(|c| c.id.clone())
        .collect()
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Change {
    containers: bool,
    resources: bool,
}

#[derive(Default)]
struct Reader {
    line: Vec<u8>,
    skipping: bool,
    /// Last health told of each container: Podman repeats it on every check.
    healths: HashMap<String, String>,
}

impl Reader {
    fn push(&mut self, bytes: &[u8]) -> Change {
        let mut change = Change::default();
        for (i, part) in bytes.split(|b| *b == b'\n').enumerate() {
            if i > 0 {
                let line = std::mem::take(&mut self.line);
                if !std::mem::take(&mut self.skipping) {
                    let one = self.meaning(&line);
                    change.containers |= one.containers;
                    change.resources |= one.resources;
                }
            }
            if self.line.len() + part.len() > MAX_LINE {
                self.skipping = true;
                self.line.clear();
            }
            if !self.skipping {
                self.line.extend(part);
            }
        }
        change
    }

    /// The events have the commands of the health checks, which may have passwords: they are
    /// never logged.
    fn meaning(&mut self, line: &[u8]) -> Change {
        let Ok(event) = serde_json::from_slice::<Event>(line) else {
            return Change::default();
        };
        let action = event.action.as_str();
        // "exec_create: sh -c ...", "health_status: healthy"
        let verb = action.split(':').next().unwrap_or_default();
        match event.kind.as_str() {
            "container" => {
                let ignored = verb.starts_with("exec")
                    || matches!(
                        verb,
                        "attach"
                            | "detach"
                            | "top"
                            | "resize"
                            | "commit"
                            | "copy"
                            | "export"
                            | "archive-path"
                            | "extract-to-dir"
                            | "kill"
                            | "mount"
                            | "unmount"
                            | "sync"
                    );
                let repeated = verb == "health_status"
                    && action != verb
                    && self
                        .healths
                        .insert(event.actor.id.clone(), action.to_owned())
                        == Some(action.to_owned());
                let gone = matches!(verb, "destroy" | "remove");
                if gone {
                    self.healths.remove(&event.actor.id);
                }
                Change {
                    containers: !ignored && !repeated,
                    // It uses them, or no longer does.
                    resources: gone || verb == "create",
                }
            }
            "volume" => Change {
                containers: false,
                resources: !matches!(verb, "mount" | "unmount"),
            },
            "network" => Change {
                containers: false,
                resources: true,
            },
            "image" => Change {
                containers: false,
                resources: !matches!(verb, "push" | "save" | "mount" | "unmount"),
            },
            _ => Change::default(),
        }
    }
}

async fn follow_events(
    api: &Api,
    mut events: Reply,
    mut last: Vec<ContainerItem>,
    running: &watch::Sender<Vec<String>>,
    sender: &mpsc::Sender<ContainerEvent>,
    cancel: &CancellationToken,
) -> Result<()> {
    let mut reader = Reader::default();
    let mut pending = Change::default();
    // First and last change not dealt with yet.
    let mut since: Option<(Instant, Instant)> = None;
    let mut refresh = interval_at(Instant::now() + REFRESH, REFRESH);
    refresh.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let due = since.map(|(first, last)| (last + QUIET).min(first + PATIENCE));
        tokio::select! {
            chunk = events.chunk() => {
                let change = reader.push(&chunk?.ok_or_else(dropped)?);
                if change != Change::default() {
                    pending.containers |= change.containers;
                    pending.resources |= change.resources;
                    let now = Instant::now();
                    since = Some((since.map_or(now, |(first, _)| first), now));
                }
            }
            () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                since = None;
                let now = std::mem::take(&mut pending);
                if now.containers {
                    let list = api.list(cancel).await?;
                    if !tell(&mut last, list, running, sender).await {
                        return Ok(());
                    }
                }
                if now.resources && sender.send(ContainerEvent::Resources).await.is_err() {
                    return Ok(());
                }
            }
            _ = refresh.tick() => {
                let list = api.list(cancel).await?;
                if !tell(&mut last, list, running, sender).await {
                    return Ok(());
                }
            }
        }
    }
}

/// `false` when nobody is listening any more.
async fn tell(
    last: &mut Vec<ContainerItem>,
    list: Vec<ContainerItem>,
    running: &watch::Sender<Vec<String>>,
    sender: &mpsc::Sender<ContainerEvent>,
) -> bool {
    if *last == list {
        return true;
    }
    running.send_replace(ids_running(&list));
    last.clone_from(&list);
    sender
        .send(ContainerEvent::List { containers: list })
        .await
        .is_ok()
}

struct Reading {
    used: u64,
    at: i128,
    percent: Option<f64>,
}

/// Between two readings, by the clock of the engine: the time the answer took does not matter.
/// Podman's `system_cpu_usage` is not that of the whole system, so Docker's formula fails there.
fn percent(before: Option<&Reading>, used: u64, at: i128, windows: bool) -> Option<f64> {
    let before = before?;
    if at == before.at {
        return before.percent;
    }
    let elapsed = u64::try_from(at - before.at).ok()?;
    // Going back means that it restarted.
    let used = used.checked_sub(before.used)?;
    let unit = if windows { 100.0 } else { 1.0 };
    #[allow(clippy::cast_precision_loss)]
    Some(used as f64 * unit / elapsed as f64 * 100.0)
}

async fn follow_stats(
    api: &Api,
    running: &watch::Receiver<Vec<String>>,
    sender: &mpsc::Sender<ContainerEvent>,
    cancel: &CancellationToken,
) {
    let total = api.total_memory(cancel).await;
    let mut before: HashMap<String, Reading> = HashMap::new();
    let mut wait = Duration::from_secs(1);
    loop {
        let ids = running.borrow().clone();
        // Someone who did not read the previous ones yet gets no more.
        if !ids.is_empty() && sender.capacity() == sender.max_capacity() {
            let stats = read(api, ids, &mut before, total, cancel).await;
            if !stats.is_empty() {
                let _ = sender.try_send(ContainerEvent::Stats { stats });
            }
        }
        // The first percentages need a second reading.
        sleep(wait).await;
        wait = STATS;
    }
}

async fn read(
    api: &Api,
    ids: Vec<String>,
    before: &mut HashMap<String, Reading>,
    total: Option<u64>,
    cancel: &CancellationToken,
) -> Vec<ContainerStats> {
    // `one-shot` answers at once. Without it Docker takes over a second to measure the CPU.
    let answers: Vec<(String, Result<Stats>)> = futures::stream::iter(ids)
        .map(|id| async move {
            let path = format!(
                "/containers/{}/stats?stream=false&one-shot=true",
                segment(&id)
            );
            let stats = api.get::<Stats>(&path, cancel).await;
            (id, stats)
        })
        .buffered(2)
        .collect()
        .await;
    let mut now = HashMap::new();
    let mut all = Vec::new();
    for (id, stats) in answers {
        let stats = match stats {
            Ok(stats) => stats,
            Err(e) => {
                // It stopped meanwhile, or has no cgroup.
                if !matches!(e.code, ErrorCode::NotFound | ErrorCode::Conflict) {
                    tracing::debug!(code = ?e.code, "could not read the use of a container");
                }
                continue;
            }
        };
        let Some(at) = nanos(&stats.read) else {
            continue;
        };
        let used = stats.cpu_stats.cpu_usage.total_usage;
        let cpu_percent = percent(before.get(&id), used, at, stats.num_procs > 0);
        let limit = stats.memory_stats.limit;
        all.push(ContainerStats {
            id: id.clone(),
            cpu_percent,
            memory_bytes: stats.memory_stats.used(),
            // Without one, the engine gives the memory of the machine.
            memory_limit: Some(limit).filter(|l| *l > 0 && total.is_none_or(|t| *l < t)),
        });
        now.insert(
            id,
            Reading {
                used,
                at,
                percent: cpu_percent,
            },
        );
    }
    *before = now;
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, action: &str) -> String {
        format!(r#"{{"Type":"{kind}","Action":"{action}","Actor":{{"ID":"x"}}}}"#) + "\n"
    }

    #[test]
    fn only_what_matters_reads_the_list_again() {
        let mut reader = Reader::default();
        let mut see = |kind: &str, action: &str| {
            let change = reader.push(event(kind, action).as_bytes());
            (change.containers, change.resources)
        };
        assert_eq!(see("container", "start"), (true, false));
        assert_eq!(see("container", "destroy"), (true, true));
        assert_eq!(
            see("container", "exec_create: sh -c secret"),
            (false, false)
        );
        assert_eq!(see("container", "exec_died"), (false, false));
        assert_eq!(see("container", "health_status: healthy"), (true, false));
        assert_eq!(see("container", "health_status: healthy"), (false, false));
        assert_eq!(see("container", "health_status: unhealthy"), (true, false));
        assert_eq!(see("volume", "mount"), (false, false));
        assert_eq!(see("volume", "create"), (false, true));
        assert_eq!(see("image", "pull"), (false, true));
        assert_eq!(see("daemon", "reload"), (false, false));
    }

    #[test]
    fn events_arrive_in_any_pieces() {
        let text = event("container", "exec_start") + &event("image", "tag");
        for step in 1..text.len() {
            let mut reader = Reader::default();
            let resources = text
                .as_bytes()
                .chunks(step)
                .filter(|c| reader.push(c).resources)
                .count();
            assert_eq!(resources, 1);
        }
        let mut reader = Reader::default();
        for _ in 0..40 {
            reader.push(&vec![b'x'; MAX_LINE / 10]);
            assert!(reader.line.len() <= MAX_LINE);
        }
        reader.push(b"\n");
        assert!(reader.push(event("container", "die").as_bytes()).containers);
    }

    #[test]
    fn a_whole_core_is_100() {
        let before = Reading {
            used: 1_000_000_000,
            at: 0,
            percent: Some(7.0),
        };
        let of = |used, at| percent(Some(&before), used, at, false);
        assert_eq!(of(4_000_000_000, 2_000_000_000), Some(150.0));
        assert_eq!(of(1_000_000_000, 0), Some(7.0));
        assert_eq!(of(0, 2_000_000_000), None);
        assert_eq!(percent(None, 1, 1, false), None);
        assert_eq!(
            percent(Some(&before), 1_010_000_000, 2_000_000_000, true),
            Some(50.0)
        );
    }
}
