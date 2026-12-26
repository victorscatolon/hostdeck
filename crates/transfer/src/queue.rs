//! Transfer queue.
use crate::copy::{CopyJob, Counters, Partials, Progress, WINDOW, budget};
use crate::endpoint::{Attrs, Endpoint, META_PARALLEL, TargetLocks, is_connection};
use crate::files::{Files, cancellable, free_name, style_of};
use crate::names::local_name;
use crate::plan::{
    DIR_CREATED, DIR_PENDING, DIR_READY, DirItem, FileItem, Plan, Scan, Seed, Status, from_seeds,
};
use crate::sftp::lock;
use crate::text::discard;
use futures::stream::{FuturesUnordered, StreamExt};
use portopus_core::files::{
    FileRef, FileSide, OverwritePolicy, TransferInfo, TransferRequest, TransferState,
};
use portopus_core::{Error, ErrorCode, Result};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::{Semaphore, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// Minimum interval between updates to a subscriber.
const UPDATE_INTERVAL: Duration = Duration::from_millis(200);
/// Files open at the same time within a folder; all share the same memory window.
const FILES_PER_TASK: usize = 32;
const LARGE_FILES_PER_TASK: usize = 2;
/// Time constant of the speed average.
const SPEED_SECONDS: f64 = 3.0;
const IDLE_RELEASE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy)]
pub struct TransferOptions {
    /// Concurrent tasks (1 to 16).
    pub parallel: usize,
    /// Automatic retries after a connection drop, reset on every progress.
    pub auto_retries: u32,
}

impl Default for TransferOptions {
    fn default() -> Self {
        Self {
            parallel: 3,
            auto_retries: 3,
        }
    }
}

enum Spec {
    /// A file or a whole folder.
    Path,
    /// Items chosen within the folders.
    Seeds(Vec<Seed>),
}

/// What to do when the current run stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    Finish,
    Pause,
    Cancel,
    Requeue,
}

struct Data {
    state: TransferState,
    after: After,
    /// A run (or cleanup) is in progress, whatever the displayed state.
    active: bool,
    token: CancellationToken,
    policy: OverwritePolicy,
    plan: Option<Arc<Plan>>,
    finished: HashSet<String>,
    current: Option<String>,
    error: Option<Error>,
    speed: Speed,
}

#[derive(Debug, Default, Clone, Copy)]
struct Speed {
    rate: f64,
    moved: u64,
    at: Option<Instant>,
}

impl Speed {
    fn start(moved: u64, now: Instant) -> Self {
        Self {
            rate: 0.0,
            moved,
            at: Some(now),
        }
    }

    fn sample(&mut self, moved: u64, now: Instant) {
        let Some(at) = self.at else {
            *self = Self::start(moved, now);
            return;
        };
        let dt = now.duration_since(at).as_secs_f64();
        if dt <= 0.0 {
            return;
        }
        let instant = moved.saturating_sub(self.moved) as f64 / dt;
        // Without history, the first sample counts in full.
        let weight = if self.rate == 0.0 {
            1.0
        } else {
            1.0 - (-dt / SPEED_SECONDS).exp()
        };
        self.rate += weight * (instant - self.rate);
        self.moved = moved;
        self.at = Some(now);
    }

    fn eta(&self, remaining: u64) -> Option<u64> {
        (self.rate >= 1.0).then(|| (remaining as f64 / self.rate).ceil() as u64)
    }
}

struct Task {
    id: String,
    batch: u64,
    source: FileRef,
    target: FileRef,
    spec: Spec,
    counters: Counters,
    total_bytes: AtomicU64,
    total_files: AtomicU32,
    done_files: AtomicU32,
    partials: Partials,
    revision: AtomicU64,
    data: Mutex<Data>,
}

impl Task {
    fn info(&self) -> TransferInfo {
        let data = lock(&self.data);
        let total = self.total_bytes.load(Ordering::Relaxed);
        let done = self.counters.done.load(Ordering::Relaxed).min(total);
        let running = data.state == TransferState::Running;
        TransferInfo {
            id: self.id.clone(),
            source: self.source.clone(),
            target: self.target.clone(),
            state: data.state,
            total_bytes: total,
            done_bytes: done,
            total_files: self.total_files.load(Ordering::Relaxed),
            done_files: self.done_files.load(Ordering::Relaxed),
            current_file: data.current.clone(),
            bytes_per_second: if running { data.speed.rate as u64 } else { 0 },
            eta_seconds: data.speed.eta(total - done).filter(|_| running),
            error: data.error.clone(),
        }
    }

    /// Recomputes the totals from the plan; skipped items do not count bytes.
    fn recount(&self, plan: &Plan) {
        let (mut total, mut done, mut finished) = (0, 0, 0);
        for file in &plan.files {
            match file.status() {
                Status::Skipped => finished += 1,
                Status::Done => {
                    finished += 1;
                    total += file.size;
                    done += file.size;
                    file.done.store(file.size, Ordering::Relaxed);
                }
                _ => {
                    total += file.size;
                    done += file.done.load(Ordering::Relaxed);
                }
            }
        }
        self.total_bytes.store(total, Ordering::Relaxed);
        self.counters.done.store(done, Ordering::Relaxed);
        self.done_files.store(finished, Ordering::Relaxed);
        let files = u32::try_from(plan.files.len()).unwrap_or(u32::MAX);
        self.total_files.store(files, Ordering::Relaxed);
    }
}

fn first_conflict(plan: &Plan) -> Option<&FileItem> {
    plan.files
        .iter()
        .find(|f| matches!(f.status(), Status::Conflict))
}

struct State {
    tasks: BTreeMap<u64, Arc<Task>>,
    ids: HashMap<String, u64>,
    queue: VecDeque<u64>,
    running: usize,
    parallel: usize,
    ticking: bool,
    closed: bool,
    next: u64,
}

struct Inner {
    files: Files,
    auto_retries: u32,
    locks: TargetLocks,
    state: Mutex<State>,
    revision: Mutex<u64>,
    changed: watch::Sender<u64>,
}

/// Transfer queue. Cloning is cheap. The methods must be called inside the Tokio runtime.
#[derive(Clone)]
pub struct TransferManager {
    inner: Arc<Inner>,
}

/// Subscription to the queue; see [`TransferManager::subscribe`].
pub struct TransferUpdates {
    inner: Weak<Inner>,
    changed: watch::Receiver<u64>,
    seen: Option<u64>,
    sent: Instant,
}

impl TransferUpdates {
    /// The first time it returns the full list; then it waits and returns only the changed items,
    /// at most 5 times per second. `None` when the queue ceases to exist.
    pub async fn next(&mut self) -> Option<Vec<TransferInfo>> {
        loop {
            if let Some(seen) = self.seen {
                self.changed.wait_for(|now| *now > seen).await.ok()?;
                tokio::time::sleep_until(self.sent + UPDATE_INTERVAL).await;
            }
            let inner = self.inner.upgrade()?;
            let now = *lock(&inner.revision);
            let since = self.seen.replace(now);
            let tasks: Vec<_> = lock(&inner.state)
                .tasks
                .values()
                .filter(|t| since.is_none_or(|s| t.revision.load(Ordering::Relaxed) > s))
                .cloned()
                .collect();
            if tasks.is_empty() && since.is_some() {
                continue;
            }
            self.sent = Instant::now();
            return Some(tasks.iter().map(|t| t.info()).collect());
        }
    }
}

impl TransferManager {
    pub fn new(files: Files, options: TransferOptions) -> Self {
        Self {
            inner: Arc::new(Inner {
                files,
                auto_retries: options.auto_retries,
                locks: TargetLocks::default(),
                state: Mutex::new(State {
                    tasks: BTreeMap::new(),
                    ids: HashMap::new(),
                    queue: VecDeque::new(),
                    running: 0,
                    parallel: options.parallel.clamp(1, 16),
                    ticking: false,
                    closed: false,
                    next: 0,
                }),
                revision: Mutex::new(0),
                changed: watch::Sender::new(0),
            }),
        }
    }

    /// Takes effect immediately; running tasks are not interrupted when it is lowered.
    pub fn set_parallel(&self, parallel: usize) {
        lock(&self.inner.state).parallel = parallel.clamp(1, 16);
        self.inner.schedule();
    }

    pub fn subscribe(&self) -> TransferUpdates {
        TransferUpdates {
            inner: Arc::downgrade(&self.inner),
            changed: self.inner.changed.subscribe(),
            seen: None,
            sent: Instant::now(),
        }
    }

    pub fn list(&self) -> Vec<TransferInfo> {
        let state = lock(&self.inner.state);
        state.tasks.values().map(|t| t.info()).collect()
    }

    /// Returns one id per request, in order. An invalid request becomes a failed task.
    pub fn enqueue(&self, requests: Vec<TransferRequest>) -> Vec<String> {
        let items = requests
            .into_iter()
            .map(|mut r| {
                r.target.path = safe_target(&r.source, &r.target);
                (r.source, r.target, r.policy, Spec::Path)
            })
            .collect();
        self.insert(items)
    }

    pub(crate) fn enqueue_seeds(
        &self,
        source: FileRef,
        target: FileRef,
        seeds: Vec<Seed>,
    ) -> Option<String> {
        let spec = Spec::Seeds(seeds);
        self.insert(vec![(source, target, OverwritePolicy::Ask, spec)])
            .pop()
    }

    fn insert(&self, items: Vec<(FileRef, FileRef, OverwritePolicy, Spec)>) -> Vec<String> {
        let mut ids = Vec::with_capacity(items.len());
        let mut added = Vec::with_capacity(items.len());
        {
            let mut state = lock(&self.inner.state);
            let batch = state.next;
            for (source, target, policy, spec) in items {
                let seq = state.next;
                state.next += 1;
                let task = Arc::new(Task {
                    id: portopus_core::new_id(),
                    batch,
                    source,
                    target,
                    spec,
                    counters: Counters::default(),
                    total_bytes: AtomicU64::new(0),
                    total_files: AtomicU32::new(0),
                    done_files: AtomicU32::new(0),
                    partials: Partials::default(),
                    revision: AtomicU64::new(0),
                    data: Mutex::new(Data {
                        state: TransferState::Queued,
                        after: After::Finish,
                        active: false,
                        token: CancellationToken::new(),
                        policy,
                        plan: None,
                        finished: HashSet::new(),
                        current: None,
                        error: None,
                        speed: Speed::default(),
                    }),
                });
                ids.push(task.id.clone());
                state.ids.insert(task.id.clone(), seq);
                state.tasks.insert(seq, task.clone());
                state.queue.push_back(seq);
                added.push(task);
            }
        }
        for task in &added {
            self.inner.touch(task);
        }
        self.inner.schedule();
        ids
    }

    /// Changes the task with the queue locked and publishes the result.
    fn update(&self, id: &str, change: impl FnOnce(&mut State, u64, &Arc<Task>)) -> Result<()> {
        let task = {
            let mut state = lock(&self.inner.state);
            let seq = *state
                .ids
                .get(id)
                .ok_or_else(|| Error::not_found(format!("transfer {id}")))?;
            let task = state.tasks.get(&seq).cloned();
            let task = task.ok_or_else(|| Error::not_found(format!("transfer {id}")))?;
            change(&mut state, seq, &task);
            task
        };
        self.inner.touch(&task);
        self.inner.schedule();
        Ok(())
    }

    /// Stops, keeping the partial. No effect if the task is neither queued nor running.
    pub fn pause(&self, id: &str) -> Result<()> {
        self.update(id, |_, _, task| {
            let mut data = lock(&task.data);
            if matches!(
                data.state,
                TransferState::Queued | TransferState::Scanning | TransferState::Running
            ) {
                data.state = TransferState::Paused;
                if data.active {
                    data.after = After::Pause;
                    data.token.cancel();
                }
            }
        })
    }

    pub fn resume(&self, id: &str) -> Result<()> {
        self.update(id, |state, seq, task| {
            let mut data = lock(&task.data);
            if data.state == TransferState::Paused {
                requeue(state, seq, &mut data);
            }
        })
    }

    /// Repeats what failed (or was cancelled), reusing what was already completed.
    pub fn retry(&self, id: &str) -> Result<()> {
        self.update(id, |state, seq, task| {
            let mut data = lock(&task.data);
            if !matches!(data.state, TransferState::Failed | TransferState::Cancelled) {
                return;
            }
            if let Some(plan) = data.plan.clone() {
                if lock(&plan.dir_errors).is_empty() {
                    for file in &plan.files {
                        if matches!(file.status(), Status::Failed(_)) {
                            file.set_status(Status::Pending);
                        }
                    }
                } else {
                    // Folder that could not be read: everything has to be surveyed again.
                    data.finished = done_targets(&plan);
                    data.plan = None;
                }
            }
            data.error = None;
            requeue(state, seq, &mut data);
        })
    }

    /// Stops and deletes the partials. Files already completed remain.
    pub fn cancel(&self, id: &str) -> Result<()> {
        let mut clean = None;
        self.update(id, |_, _, task| {
            let mut data = lock(&task.data);
            if matches!(
                data.state,
                TransferState::Done | TransferState::Skipped | TransferState::Cancelled
            ) {
                return;
            }
            data.state = TransferState::Cancelled;
            data.error = None;
            if data.active {
                data.after = After::Cancel;
                data.token.cancel();
            } else {
                data.active = true;
                clean = Some(task.clone());
            }
        })?;
        if let Some(task) = clean {
            let inner = self.inner.clone();
            tokio::spawn(async move {
                inner.clean(&task).await;
                inner.settle(&task, None, false);
            });
        }
        Ok(())
    }

    /// Answers the conflict in `current_file`. With `apply_to_all`, it applies to the task's other
    /// conflicts and to the other tasks enqueued in the same call.
    pub fn resolve(&self, id: &str, policy: OverwritePolicy, apply_to_all: bool) -> Result<()> {
        if policy == OverwritePolicy::Ask {
            return Err(Error::invalid("a decision is required"));
        }
        let mut touched = Vec::new();
        self.update(id, |state, seq, task| {
            answer(state, seq, task, policy, apply_to_all);
            if !apply_to_all {
                return;
            }
            let others: Vec<_> = state
                .tasks
                .iter()
                .filter(|(s, t)| **s != seq && t.batch == task.batch)
                .map(|(s, t)| (*s, t.clone()))
                .collect();
            for (seq, other) in others {
                answer(state, seq, &other, policy, true);
                touched.push(other);
            }
        })?;
        for task in &touched {
            self.inner.touch(task);
        }
        Ok(())
    }

    /// Removes from the list whatever finished, successfully or not.
    pub fn clear_finished(&self) {
        let removed: Vec<_> = {
            let mut state = lock(&self.inner.state);
            let finished: Vec<u64> = state
                .tasks
                .iter()
                .filter(|(_, t)| {
                    let data = lock(&t.data);
                    !data.active
                        && matches!(
                            data.state,
                            TransferState::Done
                                | TransferState::Skipped
                                | TransferState::Failed
                                | TransferState::Cancelled
                        )
                })
                .map(|(s, _)| *s)
                .collect();
            finished
                .iter()
                .filter_map(|seq| {
                    let task = state.tasks.remove(seq)?;
                    state.ids.remove(&task.id);
                    Some(task)
                })
                .collect()
        };
        for task in removed {
            if !lock(&task.partials).is_empty() {
                let inner = self.inner.clone();
                tokio::spawn(async move { inner.clean(&task).await });
            }
        }
    }

    /// Stops everything keeping the partials, so that `Resume` can use them later. Call on
    /// shutdown.
    pub async fn shutdown(&self) {
        {
            let mut state = lock(&self.inner.state);
            state.closed = true;
            for task in state.tasks.values() {
                let mut data = lock(&task.data);
                if data.active && data.after != After::Cancel {
                    data.after = After::Pause;
                    data.state = TransferState::Paused;
                    data.token.cancel();
                }
            }
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let busy = lock(&self.inner.state)
                .tasks
                .values()
                .any(|t| lock(&t.data).active);
            if !busy {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

fn requeue(state: &mut State, seq: u64, data: &mut Data) {
    data.state = TransferState::Queued;
    if data.active {
        data.after = After::Requeue;
    } else {
        state.queue.push_back(seq);
    }
}

fn done_targets(plan: &Plan) -> HashSet<String> {
    plan.files
        .iter()
        .filter(|f| matches!(f.status(), Status::Done))
        .map(|f| lock(&f.slot).target.clone())
        .collect()
}

fn answer(state: &mut State, seq: u64, task: &Arc<Task>, policy: OverwritePolicy, all: bool) {
    let mut data = lock(&task.data);
    if all && data.policy == OverwritePolicy::Ask {
        data.policy = policy;
    }
    decide(state, seq, task, &mut data, policy, all);
}

fn decide(
    state: &mut State,
    seq: u64,
    task: &Task,
    data: &mut Data,
    policy: OverwritePolicy,
    all: bool,
) {
    if data.state != TransferState::Conflict {
        return;
    }
    let Some(plan) = data.plan.clone() else {
        return;
    };
    for file in &plan.files {
        if matches!(file.status(), Status::Conflict) {
            file.decide(policy, None);
            if !all {
                break;
            }
        }
    }
    task.recount(&plan);
    match first_conflict(&plan) {
        Some(next) => data.current = Some(next.label.clone()),
        None => {
            data.current = None;
            requeue(state, seq, data);
        }
    }
}

/// The final name is usually the file's name on the server, joined to the local folder by the UI.
/// On Windows, `\` and `:` inside it would change the destination.
fn safe_target(source: &FileRef, target: &FileRef) -> String {
    if target.side == FileSide::Local && source.side != FileSide::Local {
        let name = style_of(&source.side).file_name(&source.path);
        if let Some(dir) = target.path.strip_suffix(name).filter(|_| !name.is_empty()) {
            return format!("{dir}{}", local_name(name));
        }
    }
    target.path.clone()
}

fn check_request(task: &Task) -> Result<()> {
    let (source, target) = (style_of(&task.source.side), style_of(&task.target.side));
    if matches!(task.spec, Spec::Path) {
        target.check_target(&task.target.path)?;
    }
    if task.source.side == task.target.side {
        let same = |a: &str, b: &str| source.contains(a, b);
        if same(&task.target.path, &task.source.path) && same(&task.source.path, &task.target.path)
        {
            return Err(Error::invalid("source and target are the same"));
        }
    }
    Ok(())
}

enum Outcome {
    Finished,
    Conflict,
}

impl Inner {
    fn touch(&self, task: &Task) {
        let mut revision = lock(&self.revision);
        *revision += 1;
        task.revision.store(*revision, Ordering::Relaxed);
        self.changed.send_replace(*revision);
    }

    fn schedule(self: &Arc<Self>) {
        let mut started = Vec::new();
        {
            let mut state = lock(&self.state);
            while !state.closed && state.running < state.parallel {
                let Some(seq) = state.queue.pop_front() else {
                    break;
                };
                let Some(task) = state.tasks.get(&seq).cloned() else {
                    continue;
                };
                {
                    let mut data = lock(&task.data);
                    if data.state != TransferState::Queued || data.active {
                        continue;
                    }
                    data.active = true;
                    data.after = After::Finish;
                    data.token = CancellationToken::new();
                    data.error = None;
                    data.state = match data.plan {
                        Some(_) => TransferState::Running,
                        None => TransferState::Scanning,
                    };
                    data.speed =
                        Speed::start(task.counters.moved.load(Ordering::Relaxed), Instant::now());
                }
                state.running += 1;
                started.push(task);
            }
            if !started.is_empty() && !state.ticking {
                state.ticking = true;
                tokio::spawn(tick(Arc::downgrade(self)));
            }
        }
        for task in started {
            self.touch(&task);
            tokio::spawn(self.clone().run(task));
        }
    }

    async fn run(self: Arc<Self>, task: Arc<Task>) {
        let token = lock(&task.data).token.clone();
        let mut attempt = 0;
        let mut moved = task.counters.moved.load(Ordering::Relaxed);
        let result = loop {
            let result = self.execute(&task, &token).await;
            let now = task.counters.moved.load(Ordering::Relaxed);
            if now > moved {
                (moved, attempt) = (now, 0);
            }
            match &result {
                Err(e)
                    if matches!(e.code, ErrorCode::Network | ErrorCode::Timeout)
                        && attempt < self.auto_retries
                        && !token.is_cancelled() =>
                {
                    tracing::debug!(attempt, "transfer interrupted; retrying");
                    let wait = Duration::from_secs(1 << attempt.min(4));
                    attempt += 1;
                    let _ = cancellable(&token, async {
                        tokio::time::sleep(wait).await;
                        Ok(())
                    })
                    .await;
                }
                _ => break result,
            }
        };
        let complete = matches!(result, Ok(Outcome::Finished));
        if lock(&task.data).after == After::Cancel && !complete {
            self.clean(&task).await;
        }
        self.settle(&task, Some(result), true);
    }

    /// Ends the run and sets the next state.
    fn settle(self: &Arc<Self>, task: &Arc<Task>, result: Option<Result<Outcome>>, slot: bool) {
        let idle = {
            let mut state = lock(&self.state);
            if slot {
                state.running -= 1;
            }
            let seq = state.ids.get(&task.id).copied();
            let mut data = lock(&task.data);
            data.active = false;
            let after = std::mem::replace(&mut data.after, After::Finish);
            match (result, after) {
                (Some(Ok(Outcome::Finished)), _) => finish(task, &mut data),
                (_, After::Requeue) => {
                    if let Some(seq) = seq {
                        requeue(&mut state, seq, &mut data);
                    }
                }
                (None, _) | (_, After::Cancel) => {
                    data.state = TransferState::Cancelled;
                    data.plan = None;
                    data.current = None;
                    data.finished.clear();
                }
                (_, After::Pause) => {
                    data.state = TransferState::Paused;
                    data.current = None;
                }
                (Some(Ok(Outcome::Conflict)), _) => {
                    data.state = TransferState::Conflict;
                    let plan = data.plan.clone();
                    data.current = plan
                        .as_deref()
                        .and_then(first_conflict)
                        .map(|f| f.label.clone());
                    // "Apply to all" may have been answered while this task was still checking the
                    // target under the previous policy.
                    let policy = data.policy;
                    if let (Some(seq), true) = (seq, policy != OverwritePolicy::Ask) {
                        decide(&mut state, seq, task, &mut data, policy, true);
                    }
                }
                (Some(Err(e)), _) => {
                    data.state = TransferState::Failed;
                    data.error = Some(e);
                    data.current = None;
                }
            }
            state.running == 0 && state.queue.is_empty()
        };
        self.touch(task);
        self.schedule();
        if idle {
            let weak = Arc::downgrade(self);
            tokio::spawn(async move {
                tokio::time::sleep(IDLE_RELEASE).await;
                if let Some(inner) = weak.upgrade() {
                    let running = lock(&inner.state).running;
                    if running == 0 {
                        inner.files.pool.release_idle().await;
                    }
                }
            });
        }
    }

    async fn clean(&self, task: &Task) {
        if lock(&task.partials).is_empty() {
            return;
        }
        match self.files.endpoint(&task.target.side).await {
            Ok(endpoint) => discard(&endpoint, &task.partials).await,
            Err(e) => tracing::warn!(code = ?e.code, "partial files were left on the server"),
        }
    }

    async fn execute(&self, task: &Arc<Task>, token: &CancellationToken) -> Result<Outcome> {
        check_request(task)?;
        let plan = lock(&task.data).plan.clone();
        let (source, target) = cancellable(token, async {
            let source = self.files.lease(&task.source.side).await?;
            Ok((source, self.files.lease(&task.target.side).await?))
        })
        .await?;
        let plan = match plan {
            Some(plan) => plan,
            None => {
                let scan = self.scan(task, &source.endpoint, &target.endpoint);
                let plan = Arc::new(cancellable(token, scan).await?);
                task.recount(&plan);
                let mut data = lock(&task.data);
                data.plan = Some(plan.clone());
                if data.state == TransferState::Scanning {
                    data.state = TransferState::Running;
                }
                drop(data);
                self.touch(task);
                plan
            }
        };
        // Questions come before the copy: whoever enqueued it is still around to answer.
        if first_conflict(&plan).is_some() {
            return Ok(Outcome::Conflict);
        }
        let run = Run {
            inner: self,
            task,
            plan: &plan,
            source: &source.endpoint,
            target: &target.endpoint,
            token,
            budget: budget(),
            large: Semaphore::new(LARGE_FILES_PER_TASK),
            stop: token.child_token(),
        };
        run.dirs().await?;
        run.files().await?;
        if first_conflict(&plan).is_some() {
            return Ok(Outcome::Conflict);
        }
        run.finish_dirs().await?;
        Ok(Outcome::Finished)
    }

    async fn scan(&self, task: &Task, source: &Endpoint, target: &Endpoint) -> Result<Plan> {
        let (policy, finished) = {
            let data = lock(&task.data);
            (data.policy, data.finished.clone())
        };
        match &task.spec {
            Spec::Seeds(seeds) => Ok(from_seeds(target, seeds, policy, &finished)),
            Spec::Path => {
                if task.source.side == task.target.side
                    && source
                        .style()
                        .contains(&task.source.path, &task.target.path)
                    && source.stat(&task.source.path).await?.kind
                        == portopus_core::files::FileKind::Dir
                {
                    return Err(Error::invalid("cannot copy a folder into itself"));
                }
                let scan = Scan {
                    source,
                    target,
                    policy,
                    finished: &finished,
                };
                scan.run(&task.source.path, &task.target.path).await
            }
        }
    }
}

/// Final state of a complete run, which may have failed items.
fn finish(task: &Task, data: &mut Data) {
    data.current = None;
    let Some(plan) = data.plan.clone() else {
        data.state = TransferState::Done;
        return;
    };
    let mut failed: Vec<(String, Error)> = lock(&plan.dir_errors).clone();
    let mut skipped = 0;
    for file in &plan.files {
        match file.status() {
            Status::Failed(e) => failed.push((file.label.clone(), e)),
            Status::Skipped => skipped += 1,
            _ => {}
        }
    }
    if let Some((label, first)) = failed.first() {
        data.state = TransferState::Failed;
        data.error = Some(if plan.single {
            first.clone()
        } else {
            let list: Vec<_> = failed.iter().take(20).map(|(l, _)| l.as_str()).collect();
            Error::new(
                first.code,
                format!(
                    "{} item(s) failed; {label}: {}",
                    failed.len(),
                    first.message
                ),
            )
            .with_detail(list.join("\n"))
        });
        return;
    }
    data.state = if skipped > 0 && skipped == plan.files.len() {
        TransferState::Skipped
    } else {
        TransferState::Done
    };
    data.error = (!plan.ignored.is_empty()).then(|| {
        let list: Vec<_> = plan.ignored.iter().take(20).cloned().collect();
        Error::new(
            ErrorCode::Unsupported,
            format!(
                "{} link(s) to folders or special files were not copied",
                plan.ignored.len()
            ),
        )
        .with_detail(list.join("\n"))
    });
    // Nothing else will be resumed: free the memory of the plan.
    data.plan = None;
    data.finished.clear();
    lock(&task.partials).clear();
}

struct Run<'a> {
    inner: &'a Inner,
    task: &'a Arc<Task>,
    plan: &'a Plan,
    source: &'a Endpoint,
    target: &'a Endpoint,
    token: &'a CancellationToken,
    budget: Arc<Semaphore>,
    large: Semaphore,
    /// Interrupts the other files when the connection drops.
    stop: CancellationToken,
}

impl Run<'_> {
    async fn dirs(&self) -> Result<()> {
        cancellable(self.token, async {
            for level in self.plan.dirs.chunk_by(|a, b| a.depth == b.depth) {
                let mut waiting = level.iter();
                let mut running = FuturesUnordered::new();
                loop {
                    while running.len() < META_PARALLEL
                        && let Some(dir) = waiting.next()
                    {
                        if dir.state.load(Ordering::Relaxed) == DIR_PENDING {
                            running.push(self.dir(dir));
                        }
                    }
                    match running.next().await {
                        Some(made) => made?,
                        None => break,
                    }
                }
            }
            Ok(())
        })
        .await
    }

    async fn dir(&self, dir: &DirItem) -> Result<()> {
        match self.target.mkdir_all(&dir.target).await {
            Ok(new) => {
                let state = if new { DIR_CREATED } else { DIR_READY };
                dir.state.store(state, Ordering::Relaxed);
                Ok(())
            }
            Err(e) if is_connection(&e) || dir.depth == 0 => Err(e),
            Err(e) => {
                lock(&self.plan.dir_errors).push((dir.target.clone(), e));
                Ok(())
            }
        }
    }

    async fn files(&self) -> Result<()> {
        let mut waiting = self.plan.files.iter();
        let mut running = FuturesUnordered::new();
        let mut failure = None;
        loop {
            // After a pause or a drop, the next ones do not even start.
            while running.len() < FILES_PER_TASK
                && !self.stop.is_cancelled()
                && let Some(file) = waiting.next()
            {
                if matches!(file.status(), Status::Pending) {
                    running.push(self.file(file));
                }
            }
            // On error the others are not abandoned: a file swap already started must be recorded
            // as completed.
            match running.next().await {
                Some(Err(e)) if failure.is_none() => {
                    failure = Some(e);
                    self.stop.cancel();
                }
                Some(_) => {}
                None => break,
            }
        }
        match failure {
            Some(e) => Err(e),
            None if self.stop.is_cancelled() => Err(Error::cancelled()),
            None => Ok(()),
        }
    }

    /// Only returns an error if moving on to the next file is pointless.
    async fn file(&self, file: &FileItem) -> Result<()> {
        match self.copy(file).await {
            Err(e) if !is_connection(&e) => {
                file.set_status(Status::Failed(e));
                Ok(())
            }
            other => other,
        }
    }

    async fn copy(&self, file: &FileItem) -> Result<()> {
        let _large = match file.size > WINDOW / 2 {
            true => Some(
                cancellable(&self.stop, async {
                    self.large.acquire().await.map_err(|_| Error::cancelled())
                })
                .await?,
            ),
            false => None,
        };
        lock(&self.task.data).current = Some(file.label.clone());
        let source_key = format!("{:?}", (&self.task.source.side, &file.source));
        for _ in 0..5 {
            let (path, replace, resume) = {
                let slot = lock(&file.slot);
                let path = (!slot.rename).then(|| slot.target.clone());
                (path, slot.replace, slot.resume)
            };
            let path = match path {
                Some(path) => path,
                None => {
                    let wanted = lock(&file.slot).target.clone();
                    let path = cancellable(&self.stop, free_name(self.target, &wanted)).await?;
                    // Pins the name: a resume must land on the same file.
                    let mut slot = lock(&file.slot);
                    slot.target = path.clone();
                    slot.rename = false;
                    path
                }
            };
            let key = format!("{:?}\0{}", self.task.target.side, self.target.key(&path));
            let _guard = cancellable(&self.stop, async {
                Ok(self.inner.locks.acquire(key).await)
            })
            .await?;
            let reader = cancellable(&self.stop, self.source.open_read(&file.source)).await?;
            let job = CopyJob {
                reader,
                source_key: &source_key,
                target: self.target,
                path: &path,
                replace,
                resume,
                keep_time: true,
                mode: file.mode,
                hash: false,
                expected: None,
                durable: false,
                budget: &self.budget,
                partials: &self.task.partials,
                progress: Progress {
                    file: &file.done,
                    task: &self.task.counters,
                },
                cancel: &self.stop,
            };
            match job.run().await {
                Ok(copied) => {
                    // The source may have changed size since the survey.
                    let total = &self.task.total_bytes;
                    total.fetch_add(copied.source.size, Ordering::Relaxed);
                    total.fetch_sub(file.size, Ordering::Relaxed);
                    file.set_status(Status::Done);
                    self.task.done_files.fetch_add(1, Ordering::Relaxed);
                    return Ok(());
                }
                // Someone created the destination after the survey.
                Err(e) if e.code == ErrorCode::AlreadyExists && !replace => {
                    let policy = lock(&self.task.data).policy;
                    file.decide(policy, None);
                    match file.status() {
                        Status::Pending => {}
                        Status::Skipped => {
                            self.task
                                .total_bytes
                                .fetch_sub(file.size, Ordering::Relaxed);
                            Progress {
                                file: &file.done,
                                task: &self.task.counters,
                            }
                            .set(0);
                            self.task.done_files.fetch_add(1, Ordering::Relaxed);
                            return Ok(());
                        }
                        _ => return Ok(()),
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Err(Error::new(
            ErrorCode::AlreadyExists,
            format!("could not find a free name: {}", file.label),
        ))
    }

    /// Mode and date of the created folders. Only at the end: writing inside them would change the
    /// date, and a read-only folder would not accept the files.
    async fn finish_dirs(&self) -> Result<()> {
        let failed = self
            .plan
            .files
            .iter()
            .any(|f| matches!(f.status(), Status::Failed(_)));
        if failed {
            return Ok(());
        }
        cancellable(self.token, async {
            for level in self.plan.dirs.chunk_by(|a, b| a.depth == b.depth).rev() {
                let mut waiting = level.iter();
                let mut running = FuturesUnordered::new();
                loop {
                    while running.len() < META_PARALLEL
                        && let Some(dir) = waiting.next()
                    {
                        if dir.state.load(Ordering::Relaxed) == DIR_CREATED {
                            let attrs = Attrs {
                                mode: dir.mode.map(|m| m & 0o777),
                                modified: dir.modified,
                                owner: None,
                            };
                            running.push(self.target.set_attrs(&dir.target, attrs));
                        }
                    }
                    match running.next().await {
                        Some(Err(e)) if is_connection(&e) => return Err(e),
                        Some(Err(e)) => {
                            tracing::warn!(code = ?e.code, "folder attributes refused");
                        }
                        Some(Ok(())) => {}
                        None => break,
                    }
                }
            }
            Ok(())
        })
        .await
    }
}

/// Updates speed and progress while any task is running.
async fn tick(inner: Weak<Inner>) {
    loop {
        tokio::time::sleep(UPDATE_INTERVAL).await;
        let Some(inner) = inner.upgrade() else {
            return;
        };
        let tasks: Vec<_> = {
            let mut state = lock(&inner.state);
            if state.running == 0 {
                state.ticking = false;
                return;
            }
            state.tasks.values().cloned().collect()
        };
        let now = Instant::now();
        for task in tasks {
            let changed = {
                let mut data = lock(&task.data);
                let before = data.speed.rate;
                if data.state == TransferState::Running {
                    let moved = task.counters.moved.load(Ordering::Relaxed);
                    let advanced = moved != data.speed.moved;
                    data.speed.sample(moved, now);
                    advanced || before as u64 != data.speed.rate as u64
                } else {
                    false
                }
            };
            if changed {
                inner.touch(&task);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::Style;

    #[test]
    fn speed_is_smoothed() {
        let start = Instant::now();
        let mut speed = Speed::start(0, start);
        speed.sample(1_000_000, start + Duration::from_secs(1));
        assert_eq!(speed.rate as u64, 1_000_000);
        // A brief stall lowers it, but does not zero it.
        speed.sample(1_000_000, start + Duration::from_millis(1200));
        assert!(speed.rate > 900_000.0 && speed.rate < 1_000_000.0);
        assert_eq!(speed.eta(0), Some(0));
        assert_eq!(Speed::default().eta(10), None);
    }

    #[test]
    fn hostile_target_name_stays_in_the_folder() {
        let source = FileRef {
            side: FileSide::Remote {
                host_id: "h".into(),
            },
            path: "/srv/..\\..\\evil:x".into(),
        };
        let target = FileRef {
            side: FileSide::Local,
            path: "C:\\downloaded\\..\\..\\evil:x".into(),
        };
        let safe = safe_target(&source, &target);
        if cfg!(windows) {
            assert_eq!(safe, "C:\\downloaded\\..%5C..%5Cevil%3Ax");
            assert!(Style::Windows.check_target(&safe).is_ok());
        }
    }
}
