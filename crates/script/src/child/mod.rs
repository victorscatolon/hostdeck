//! The script process. It has the engine and what `native.rs` gives it: no files, network or processes.
mod crypto;
mod host;
mod libs;
mod native;
mod web;

use crate::protocol::{self, Done, Event, Failure, Run, ToChild};
use host::Host;
use rquickjs::{
    CatchResultExt, CaughtError, Context, Ctx, Error, Function, Object, Persistent, Runtime,
    context::EvalOptions, convert::List,
};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

/// Name of the user's script in the stack of an error.
const SCRIPT: &str = "script";
/// On the first line, so that only its columns have to be corrected.
const PREFIX: &str = "(async function () {";
const SUFFIX: &str = "\n})";
/// Of the engine, and of the thread it runs in, which also needs room for its native functions.
const STACK: usize = 2 << 20;
const THREAD_STACK: usize = 16 << 20;

/// Runs scripts until the standard input closes, which happens when the app ends, however it ends.
pub fn child_main() -> ExitCode {
    let run = std::thread::Builder::new()
        .stack_size(THREAD_STACK)
        .spawn(serve);
    match run.map(std::thread::JoinHandle::join) {
        Ok(Ok(code)) => code,
        _ => ExitCode::FAILURE,
    }
}

fn serve() -> ExitCode {
    let (tx, mut rx) = mpsc::channel();
    let reader = std::thread::Builder::new().spawn(move || {
        let mut input = std::io::stdin().lock();
        while let Ok(Some(message)) = protocol::read(&mut input) {
            if tx.send(message).is_err() {
                break;
            }
        }
        // Even in the middle of a script.
        std::process::exit(0);
    });
    if reader.is_err() {
        return ExitCode::FAILURE;
    }
    let mut next_id = 0;
    if host::write(&Event::Ready).is_err() {
        return ExitCode::FAILURE;
    }
    while let Ok(message) = rx.recv() {
        // An answer that arrived after the end of its script is of no use.
        let ToChild::Run(run) = message else { continue };
        let host = Rc::new(Host::new(&run, rx, next_id));
        let (done, clean) = execute(&host, &run);
        if host::write(&Event::Done(&done)).is_err() || !clean {
            return ExitCode::SUCCESS;
        }
        next_id = host.next_id.get();
        let Ok(host) = Rc::try_unwrap(host) else {
            return ExitCode::SUCCESS;
        };
        rx = host.rx;
    }
    ExitCode::SUCCESS
}

/// The second value says whether the process can run another script: after a script that was stopped,
/// or that used all the memory, the engine is not trusted any more.
fn execute(host: &Rc<Host>, run: &Run) -> (Done, bool) {
    let mut done = Done {
        request: None,
        error: None,
    };
    let mut clean = true;
    if let Err(e) = start(host, run, &mut done) {
        // A script that asked to end is interrupted, which is not an error.
        if !host.stopped.get() {
            done.error.get_or_insert(e);
        }
        clean = false;
    }
    if let Some(message) = host.fatal.borrow_mut().take() {
        done.error = Some(Failure {
            message,
            line: None,
            column: None,
        });
        clean = false;
    }
    if host.stopped.get() {
        clean = false;
    }
    if let Some(e) = &mut done.error {
        let limit = run.limits.memory >> 20;
        if e.message.contains("out of memory") {
            e.message = format!("the script used more memory than allowed ({limit} MB)");
            clean = false;
        } else if e.message == "null" {
            // The engine has no memory left to build the error, or the script did `throw null`.
            e.message = format!(
                "the script threw null, as happens when it uses more memory than allowed ({limit} MB)"
            );
            clean = false;
        }
    }
    (done, clean)
}

fn internal(e: impl std::fmt::Display) -> Failure {
    Failure {
        message: e.to_string(),
        line: None,
        column: None,
    }
}

fn start(host: &Rc<Host>, run: &Run, done: &mut Done) -> Result<(), Failure> {
    let runtime = Runtime::new().map_err(internal)?;
    runtime.set_memory_limit(run.limits.memory);
    runtime.set_max_stack_size(STACK);
    let h = host.clone();
    runtime.set_interrupt_handler(Some(Box::new(move || h.must_stop())));
    let context = Context::full(&runtime).map_err(internal)?;
    let tracker: Rc<std::cell::RefCell<Option<Persistent<Function<'static>>>>> = Rc::default();
    let t = tracker.clone();
    runtime.set_host_promise_rejection_tracker(Some(Box::new(
        move |ctx, promise, reason, handled| {
            let Some(f) = t.borrow().clone() else { return };
            if let Ok(f) = f.restore(&ctx) {
                let _ = f
                    .call::<_, ()>((promise, reason, handled))
                    .catch(&ctx)
                    .is_ok();
            }
        },
    )));
    let result = context.with(|ctx| {
        let result = session(&ctx, host, run, &tracker, done);
        // Before the context goes, or the engine aborts.
        tracker.borrow_mut().take();
        result.catch(&ctx).map_err(|e| failure(&e, run))
    });
    if result.is_err() || host.ended() {
        // The engine checks on freeing that nothing is left, which is not so after an interruption.
        std::mem::forget(context);
        std::mem::forget(runtime);
    }
    result
}

fn session<'js>(
    ctx: &Ctx<'js>,
    host: &Rc<Host>,
    run: &Run,
    tracker: &std::cell::RefCell<Option<Persistent<Function<'static>>>>,
    done: &mut Done,
) -> rquickjs::Result<()> {
    let native = native::object(ctx, host)?;
    let boot: Function = libs::compile(ctx, "boot")?;
    let control: Object = boot.call((native, native::config(ctx, host, run)?))?;
    let rejected: Function = control.get("rejected")?;
    *tracker.borrow_mut() = Some(Persistent::save(ctx, rejected));

    let mut options = EvalOptions::default();
    options.strict = false;
    options.filename = Some(SCRIPT.into());
    let source = format!("{PREFIX}{}{SUFFIX}", run.source);
    host.resume();
    match ctx.eval_with_options::<Function, _>(source, options) {
        Ok(script) => control
            .get::<_, Function>("start")?
            .call::<_, ()>((script,))?,
        Err(Error::Exception) if !host.ended() => {
            done.error = Some(failure(
                &CaughtError::from_error(ctx, Error::Exception),
                run,
            ));
            return Ok(());
        }
        Err(e) => return Err(e),
    }
    wait(ctx, host, &control)?;
    if host.ended() {
        return Ok(());
    }
    control.get::<_, Function>("finish")?.call::<_, ()>(())?;
    let error: Option<List<(native::Text, native::Text)>> =
        control.get::<_, Function>("error")?.call(())?;
    if let Some(List((message, stack))) = error {
        done.error = Some(position(message.0, &stack.0, run));
    }
    let request: native::Text = control.get::<_, Function>("request")?.call(())?;
    done.request = serde_json::from_str(&request.0).ok();
    Ok(())
}

/// Runs promises, timers and answers until there is nothing else to come.
fn wait<'js>(ctx: &Ctx<'js>, host: &Rc<Host>, control: &Object<'js>) -> rquickjs::Result<()> {
    let deliver: Function = control.get("deliver")?;
    let next: Function = control.get("next")?;
    let fire: Function = control.get("fire")?;
    let settle: Function = control.get("settle")?;
    loop {
        while !host.must_stop() && ctx.drain_jobs().is_err() {}
        if host.must_stop() {
            return Ok(());
        }
        settle.call::<_, ()>(())?;
        if let Some((id, result)) = host.poll() {
            native::deliver(ctx, host, &deliver, id, result)?;
            continue;
        }
        // Milliseconds until the next timer.
        let due: Option<f64> = next.call(())?;
        match due {
            Some(ms) if ms <= 0.0 => fire.call::<_, ()>(())?,
            None if host.pending.get() == 0 => return Ok(()),
            _ => {
                let ms = due.map(|ms| Duration::from_secs_f64((ms / 1000.0).min(3600.0)));
                host.wait(ms);
            }
        }
    }
}

fn failure(e: &CaughtError<'_>, run: &Run) -> Failure {
    match e {
        CaughtError::Exception(e) => {
            let name: Option<String> = e.as_object().get("name").ok();
            let message = e.message().unwrap_or_default();
            let message = match name {
                Some(name) if !name.is_empty() => format!("{name}: {message}"),
                _ => message,
            };
            position(message, &e.stack().unwrap_or_default(), run)
        }
        CaughtError::Value(v) if v.is_null() => internal("null"),
        CaughtError::Value(_) => internal("the script failed"),
        CaughtError::Error(e) => internal(e),
    }
}

/// Takes from the stack the first place in the user's own script.
fn position(message: String, stack: &str, run: &Run) -> Failure {
    let found = stack.lines().find_map(|line| {
        let at = line.trim().strip_prefix("at ")?;
        let place = match at.rsplit_once('(') {
            Some((_, place)) => place.trim_end_matches(')'),
            None => at,
        };
        let mut numbers = place.strip_prefix(SCRIPT)?.strip_prefix(':')?.split(':');
        let line: u32 = numbers.next()?.parse().ok()?;
        let column: Option<u32> = numbers.next().and_then(|n| n.parse().ok());
        Some((line, column))
    });
    let Some((mut line, mut column)) = found else {
        return internal(message);
    };
    if line == 1 {
        let prefix = u32::try_from(PREFIX.len()).unwrap_or(0);
        column = column.map(|c| c.saturating_sub(prefix).max(1));
    }
    // An open bracket is only noticed after the end.
    let lines = u32::try_from(run.source.split('\n').count()).unwrap_or(u32::MAX);
    if line > lines {
        line = lines;
        let last = run.source.rsplit('\n').next().unwrap_or_default();
        column = u32::try_from(last.chars().count() + 1).ok();
    }
    Failure {
        message,
        line: Some(line),
        column,
    }
}
