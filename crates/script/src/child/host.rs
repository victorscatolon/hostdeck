//! What a script being run has used, and its conversation with the app.
use crate::protocol::{self, Answer, Call, Event, Run, ToChild, WireLimits};
use rquickjs::{Ctx, Exception};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

/// Requests, cookies and secrets together: their waits do not count as time.
const MAX_CALLS: usize = 20_000;

pub(super) type Reply = (u64, Result<Answer, String>);

pub(super) struct Host {
    pub limits: WireLimits,
    pub rx: Receiver<ToChild>,
    pub next_id: Cell<u64>,
    /// Calls of the script without an answer yet.
    pub pending: Cell<usize>,
    /// Reason to end the script now.
    pub fatal: RefCell<Option<String>>,
    /// The script asked to end (`skipRequest`).
    pub stopped: Cell<bool>,
    /// Bodies of the responses, read only when the script wants them.
    pub bodies: RefCell<HashMap<u32, Vec<u8>>>,
    body_bytes: Cell<usize>,
    queue: RefCell<VecDeque<Reply>>,
    calls: Cell<usize>,
    requests: Cell<usize>,
    output: Cell<usize>,
    spent: Cell<Duration>,
    since: Cell<Option<Instant>>,
    started: Instant,
}

pub(super) fn write(event: &Event) -> Result<(), String> {
    let frame = protocol::encode(event).map_err(|e| e.message)?;
    // Without the app there is nobody to tell.
    protocol::write(&mut std::io::stdout().lock(), &frame).map_err(|_| "no app".to_owned())
}

impl Host {
    pub fn new(run: &Run, rx: Receiver<ToChild>, next_id: u64) -> Self {
        Self {
            limits: run.limits,
            rx,
            next_id: Cell::new(next_id),
            pending: Cell::new(0),
            fatal: RefCell::default(),
            stopped: Cell::new(false),
            bodies: RefCell::default(),
            body_bytes: Cell::new(0),
            queue: RefCell::default(),
            calls: Cell::new(0),
            requests: Cell::new(0),
            output: Cell::new(0),
            spent: Cell::new(Duration::ZERO),
            since: Cell::new(None),
            started: Instant::now(),
        }
    }

    pub fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    pub fn resume(&self) {
        if self.since.get().is_none() {
            self.since.set(Some(Instant::now()));
        }
    }

    fn pause(&self) {
        if let Some(since) = self.since.take() {
            self.spent.set(self.spent.get() + since.elapsed());
        }
    }

    /// Time the script still has.
    fn left(&self) -> Duration {
        let running = self.since.get().map_or(Duration::ZERO, |s| s.elapsed());
        Duration::from_millis(self.limits.time_ms).saturating_sub(self.spent.get() + running)
    }

    pub fn ended(&self) -> bool {
        self.stopped.get() || self.fatal.borrow().is_some()
    }

    /// Asked all the time by the engine, also in the middle of a loop.
    pub fn must_stop(&self) -> bool {
        if self.ended() {
            return true;
        }
        if !self.left().is_zero() {
            return false;
        }
        self.fail(crate::time_message(self.limits.time_ms));
        true
    }

    pub fn fail(&self, message: String) {
        self.fatal.borrow_mut().get_or_insert(message);
    }

    /// Ends the script, with an exception that it cannot catch for long.
    pub fn abort(&self, ctx: &Ctx<'_>, message: String) -> rquickjs::Error {
        self.fail(message.clone());
        Exception::throw_message(ctx, &message)
    }

    /// Says something to the app, within the limit of output.
    pub fn emit(&self, ctx: &Ctx<'_>, event: &Event) -> rquickjs::Result<()> {
        // The script goes on for a moment after having been ended.
        if self.ended() {
            return Ok(());
        }
        let frame = protocol::encode(event).map_err(|e| self.abort(ctx, e.message))?;
        self.output.set(self.output.get() + frame.len());
        if self.output.get() > self.limits.output {
            let limit = self.limits.output >> 10;
            return Err(self.abort(
                ctx,
                format!("the script wrote more than allowed ({limit} KB of console, tests and variables)"),
            ));
        }
        protocol::write(&mut std::io::stdout().lock(), &frame)
            .map_err(|e| self.abort(ctx, e.to_string()))
    }

    pub fn call(&self, ctx: &Ctx<'_>, call: &Call) -> rquickjs::Result<u64> {
        if self.ended() {
            return Err(Exception::throw_message(ctx, "the script has ended"));
        }
        self.calls.set(self.calls.get() + 1);
        if matches!(call, Call::Send(_) | Call::RunRequest { .. }) {
            self.requests.set(self.requests.get() + 1);
        }
        if self.requests.get() > self.limits.requests {
            let limit = self.limits.requests;
            return Err(self.abort(
                ctx,
                format!("the script sent more requests than allowed ({limit})"),
            ));
        }
        if self.calls.get() > MAX_CALLS {
            return Err(self.abort(ctx, "the script asked for too much".into()));
        }
        let id = self.next_id.get() + 1;
        self.next_id.set(id);
        write(&Event::Call { id, call }).map_err(|e| Exception::throw_message(ctx, &e))?;
        self.pending.set(self.pending.get() + 1);
        Ok(id)
    }

    /// For what is synchronous for the script. Other answers that arrive meanwhile are kept.
    pub fn ask(&self, ctx: &Ctx<'_>, call: &Call) -> rquickjs::Result<Answer> {
        let id = self.call(ctx, call)?;
        let early = {
            let mut queue = self.queue.borrow_mut();
            let at = queue.iter().position(|(i, _)| *i == id);
            at.and_then(|at| queue.remove(at))
        };
        let result = match early {
            Some((_, result)) => result,
            None => loop {
                let _ = write(&Event::Idle);
                self.pause();
                let message = self.rx.recv();
                self.resume();
                match message {
                    Ok(ToChild::Reply { id: i, result }) if i == id => break result,
                    Ok(ToChild::Reply { id, result }) => {
                        self.queue.borrow_mut().push_back((id, result));
                    }
                    Ok(ToChild::Run(_)) => {}
                    Err(_) => break Err("the app is gone".into()),
                }
            },
        };
        self.pending.set(self.pending.get().saturating_sub(1));
        result.map_err(|e| Exception::throw_message(ctx, &e))
    }

    /// An answer that is already here.
    pub fn poll(&self) -> Option<Reply> {
        let reply = self.queue.borrow_mut().pop_front().or_else(|| {
            loop {
                match self.rx.try_recv() {
                    Ok(ToChild::Reply { id, result }) => return Some((id, result)),
                    Ok(ToChild::Run(_)) => {}
                    Err(TryRecvError::Empty) => return None,
                    Err(TryRecvError::Disconnected) => {
                        self.fail("the app is gone".into());
                        return None;
                    }
                }
            }
        })?;
        self.pending.set(self.pending.get().saturating_sub(1));
        Some(reply)
    }

    /// Sleeps until the next answer or timer. Only waiting for a timer counts as time of the script.
    pub fn wait(&self, timer: Option<Duration>) {
        let answers = self.pending.get() > 0;
        if answers {
            let _ = write(&Event::Idle);
            self.pause();
        }
        let timer = timer.unwrap_or(Duration::from_secs(3600));
        let timer = if answers {
            timer
        } else {
            timer.min(self.left())
        };
        let message = self.rx.recv_timeout(timer);
        self.resume();
        match message {
            Ok(ToChild::Reply { id, result }) => self.queue.borrow_mut().push_back((id, result)),
            Ok(ToChild::Run(_)) => {}
            Err(RecvTimeoutError::Timeout) if answers => {
                let _ = write(&Event::Busy);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => self.fail("the app is gone".into()),
        }
    }

    pub fn keep_body(&self, bytes: Vec<u8>) -> u32 {
        let mut bodies = self.bodies.borrow_mut();
        let id = u32::try_from(bodies.len()).unwrap_or(u32::MAX);
        self.body_bytes.set(self.body_bytes.get() + bytes.len());
        // They are outside the memory of the engine, but under the same limit.
        if id > 0 && self.body_bytes.get() > self.limits.memory {
            self.fail("the script received more data than allowed".into());
        } else {
            bodies.insert(id, bytes);
        }
        id
    }
}
