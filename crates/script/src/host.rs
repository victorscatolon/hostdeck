//! The app's side: starts the script process, answers what it asks and ends it when it misbehaves.
use crate::protocol::{
    self, Answer, Call, Done, Failure, FromChild, Kind, MAX_BODY, Response, Run, ToChild, Variable,
    WireLimits,
};
use crate::{
    ARGUMENT, Bridge, ScriptBody, ScriptOutcome, ScriptRequest, ScriptRun, VariableChange,
};
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use portopus_core::api::{ApiHeader, ApiLog, ApiLogLevel, ApiScope, ApiScriptError, ApiSent};
use portopus_core::{Error, ErrorCode, Result, Secret};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use zeroize::{Zeroize, Zeroizing};

/// Kept from the environment of the app: what the system needs to load the executable, and the time
/// zone and language of dates.
const ENVIRONMENT: &[&str] = &[
    "SystemRoot",
    "windir",
    "LD_LIBRARY_PATH",
    "TZ",
    "TZDIR",
    "LANG",
    "LC_ALL",
];
/// An antivirus may hold a new process for some time.
const START: Duration = Duration::from_secs(30);
/// The process ends the script by itself; past this it is not answering.
const GRACE: Duration = Duration::from_secs(3);
/// Of the body of a request in the console.
const LOG_BODY: usize = 10_000;
/// Shorter secrets would hide ordinary text.
const MIN_MASK: usize = 4;

/// What one script can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Running and waiting for timers. Waiting for the core does not count.
    pub time: Duration,
    /// Bytes, of the engine and of the responses it receives.
    pub memory: usize,
    /// Bytes of console, tests, variables and visualizer.
    pub output: usize,
    /// `pm.sendRequest` and `pm.execution.runRequest`.
    pub requests: usize,
    /// Active at the same time.
    pub timers: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            time: Duration::from_secs(30),
            memory: 256 << 20,
            output: 8 << 20,
            requests: 200,
            timers: 1000,
        }
    }
}

/// Knows how to start script processes.
#[derive(Debug, Clone)]
pub struct ScriptHost {
    program: PathBuf,
}

impl ScriptHost {
    /// `program` is an executable that calls [`crate::child_main`] when started with [`ARGUMENT`].
    pub fn new(program: PathBuf) -> Self {
        Self { program }
    }

    /// The process only starts with the first script.
    pub fn session(&self) -> Session {
        Session {
            program: self.program.clone(),
            process: None,
            kinds: Kinds::new(),
        }
    }
}

/// A process that runs scripts one after the other, each in an engine of its own. It ends with the
/// session.
pub struct Session {
    program: PathBuf,
    process: Option<Process>,
    /// Numbers and objects saved in variables by a script of this session: the next one gets them
    /// back with their type if the text is still the same.
    kinds: Kinds,
}

struct Process {
    child: Child,
    input: ChildStdin,
    messages: mpsc::Receiver<FromChild>,
    reader: JoinHandle<()>,
    used: bool,
}

impl Drop for Process {
    fn drop(&mut self) {
        self.reader.abort();
        // `kill_on_drop` also covers it, but only this says so to the system right now.
        let _ = self.child.start_kill();
    }
}

impl Process {
    async fn start(program: &PathBuf) -> Result<Self> {
        let mut command = Command::new(program);
        command
            .arg(ARGUMENT)
            .env_clear()
            .envs(
                ENVIRONMENT
                    .iter()
                    .filter_map(|k| Some((k, std::env::var_os(k)?))),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn()?;
        let gone = || Error::internal("the script process has no input or output");
        let input = child.stdin.take().ok_or_else(gone)?;
        let output = child.stdout.take().ok_or_else(gone)?;
        let (tx, messages) = mpsc::channel(64);
        let mut process = Self {
            child,
            input,
            messages,
            reader: tokio::spawn(listen(output, tx)),
            used: false,
        };
        match tokio::time::timeout(START, process.messages.recv()).await {
            Ok(Some(FromChild::Ready)) => Ok(process),
            Ok(_) => Err(Error::internal("the script process did not start")),
            Err(_) => Err(Error::new(
                ErrorCode::Timeout,
                "the script process took too long to start",
            )),
        }
    }

    async fn write(&mut self, message: &ToChild) -> Result<()> {
        let frame = protocol::encode(message)?;
        self.input.write_all(&frame).await?;
        self.input.flush().await?;
        Ok(())
    }
}

/// Ends at the end of the output, or at the first message that is not of the protocol.
async fn listen(mut output: ChildStdout, tx: mpsc::Sender<FromChild>) {
    loop {
        let mut len = [0; 4];
        if output.read_exact(&mut len).await.is_err() {
            return;
        }
        let Ok(len) = protocol::check(len) else {
            return;
        };
        let mut frame = Zeroizing::new(Vec::new());
        let read = (&mut output).take(len as u64).read_to_end(&mut frame).await;
        if read.is_err() || frame.len() < len {
            return;
        }
        let Ok(message) = serde_json::from_slice(&frame) else {
            return;
        };
        if tx.send(message).await.is_err() {
            return;
        }
    }
}

/// How the conversation of a script ended.
enum End {
    Done(Box<Done>),
    /// The process cannot be used again.
    Failed(String),
    /// It died before saying anything.
    Silent,
}

impl Session {
    /// Never fails as a call: problems are in `error`, next to what the script did until then.
    pub async fn run(
        &mut self,
        run: &ScriptRun,
        bridge: &dyn Bridge,
        limits: &Limits,
        cancel: &CancellationToken,
    ) -> ScriptOutcome {
        let mut outcome = ScriptOutcome {
            request: run.request.clone(),
            ..ScriptOutcome::default()
        };
        if run.source.trim().is_empty() {
            return outcome;
        }
        let end = tokio::select! {
            biased;
            () = cancel.cancelled() => End::Failed("the script was cancelled".into()),
            end = self.attempt(run, bridge, limits, &mut outcome) => end,
        };
        let failure = match end {
            End::Done(done) => {
                if let Some(request) = done.request {
                    outcome.request = keep_files(&run.request, request);
                }
                done.error
            }
            End::Failed(message) => {
                self.process = None;
                Some(Failure {
                    message,
                    line: None,
                    column: None,
                })
            }
            End::Silent => {
                self.process = None;
                Some(Failure {
                    message: ENDED.into(),
                    line: None,
                    column: None,
                })
            }
        };
        outcome.error = failure.map(|f| ApiScriptError {
            stage: run.stage,
            origin: run.origin.clone(),
            message: f.message,
            line: f.line,
            column: f.column,
        });
        outcome
    }

    async fn attempt(
        &mut self,
        run: &ScriptRun,
        bridge: &dyn Bridge,
        limits: &Limits,
        outcome: &mut ScriptOutcome,
    ) -> End {
        let message = match self.message(run, limits) {
            Ok(message) => message,
            Err(e) => return End::Failed(e.message),
        };
        loop {
            let mut process = match self.process.take() {
                Some(process) => process,
                None => match Process::start(&self.program).await {
                    Ok(process) => process,
                    Err(e) => return End::Failed(e.message),
                },
            };
            let reused = std::mem::replace(&mut process.used, true);
            let mut talk = Talk {
                bridge,
                limits,
                outcome: &mut *outcome,
                kinds: &mut self.kinds,
                secrets: Vec::new(),
                output: 0,
            };
            let end = talk.run(&mut process, &message).await;
            talk.mask();
            let end = match end {
                End::Done(mut done) => {
                    if let Some(e) = &mut done.error {
                        talk.hide(&mut e.message);
                    }
                    End::Done(done)
                }
                other => other,
            };
            match end {
                // It may have ended after the last script, which nobody noticed until now.
                End::Silent if reused => {}
                End::Done(_) => {
                    self.process = Some(process);
                    return end;
                }
                _ => return end,
            }
        }
    }

    fn message(&self, run: &ScriptRun, limits: &Limits) -> Result<ToChild> {
        if let Some(r) = &run.response
            && r.body.len() > MAX_BODY
        {
            let limit = MAX_BODY >> 20;
            return Err(Error::invalid(format!(
                "the response is too large for a script (over {limit} MB)"
            )));
        }
        let variables = run.variables.iter().map(|(scope, list)| {
            let list = list.iter().map(|v| Variable {
                key: v.key.clone(),
                value: v.value.clone(),
                kind: v
                    .value
                    .as_deref()
                    .map_or(Kind::Text, |value| kind(&self.kinds, *scope, &v.key, value)),
            });
            (*scope, list.collect())
        });
        Ok(ToChild::Run(Box::new(Run {
            stage: run.stage,
            origin: run.origin.clone(),
            source: run.source.clone(),
            request: run.request.clone(),
            response: run.response.clone().map(Response::from),
            variables: variables.collect(),
            data: run.data.clone(),
            info: run.info.clone(),
            limits: WireLimits {
                time_ms: u64::try_from(limits.time.as_millis()).unwrap_or(u64::MAX),
                memory: limits.memory,
                output: limits.output,
                requests: limits.requests,
                timers: limits.timers,
            },
        })))
    }
}

type Kinds = HashMap<(ApiScope, String), (Secret, Kind)>;

fn kind(kinds: &Kinds, scope: ApiScope, key: &str, value: &str) -> Kind {
    kinds
        .get(&(scope, key.to_owned()))
        .filter(|(saved, _)| saved.expose() == value)
        .map_or(Kind::Text, |(_, kind)| *kind)
}

/// The files of a body are not in what the script sees, so its version of them is not taken.
fn keep_files(before: &ScriptRequest, mut after: ScriptRequest) -> ScriptRequest {
    if before.body == ScriptBody::File {
        after.body = ScriptBody::File;
    }
    after.id.clone_from(&before.id);
    after.name.clone_from(&before.name);
    after
}

const ENDED: &str = "the script process ended unexpectedly";

struct Talk<'a> {
    bridge: &'a dyn Bridge,
    limits: &'a Limits,
    outcome: &'a mut ScriptOutcome,
    kinds: &'a mut Kinds,
    /// Delivered to the script, to be hidden in what it writes.
    secrets: Vec<Secret>,
    output: usize,
}

impl Talk<'_> {
    async fn run(&mut self, process: &mut Process, message: &ToChild) -> End {
        let mut calls = FuturesUnordered::new();
        let mut silent = true;
        let mut left = self.limits.time + GRACE;
        let mut since = Some(Instant::now());
        if process.write(message).await.is_err() {
            return End::Silent;
        }
        loop {
            let running = since.map_or(Duration::ZERO, |s| s.elapsed());
            let deadline = async {
                match since {
                    Some(_) => tokio::time::sleep(left.saturating_sub(running)).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                message = process.messages.recv() => {
                    let Some(message) = message else {
                        return if silent { End::Silent } else { End::Failed(ENDED.into()) };
                    };
                    silent = false;
                    match message {
                        FromChild::Done(done) => return End::Done(done),
                        FromChild::Call { id, call } => {
                            let at = self.log(&call);
                            calls.push(answer(self.bridge, id, at, call));
                        }
                        FromChild::Idle => {
                            if let Some(since) = since.take() {
                                left = left.saturating_sub(since.elapsed());
                            }
                        }
                        FromChild::Busy => {
                            since.get_or_insert_with(Instant::now);
                        }
                        other => {
                            if !self.record(other) {
                                return End::Failed("the script wrote more than allowed".into());
                            }
                        }
                    }
                }
                Some((id, at, call, result)) = calls.next(), if !calls.is_empty() => {
                    let result = self.received(at, &call, result);
                    let mut reply = ToChild::Reply { id, result };
                    let sent = process.write(&reply).await;
                    if let ToChild::Reply { result: Ok(Answer::Text(Some((text, _)))), .. } = &mut reply {
                        text.zeroize();
                    }
                    if sent.is_err() {
                        return End::Failed(ENDED.into());
                    }
                    since.get_or_insert_with(Instant::now);
                }
                () = deadline => {
                    let ms = u64::try_from(self.limits.time.as_millis()).unwrap_or(u64::MAX);
                    return End::Failed(crate::time_message(ms));
                }
            }
        }
    }

    /// `false` when the process does not respect the limit it was given.
    fn record(&mut self, message: FromChild) -> bool {
        let size = |s: &Option<String>| s.as_ref().map_or(0, String::len);
        self.output += 1;
        match message {
            FromChild::Test(test) => {
                self.output += test.name.len() + size(&test.message);
                self.outcome.tests.push(test);
            }
            FromChild::Log(log) => {
                self.output += log.text.len();
                // Requests are only noted by us.
                self.outcome.logs.push(ApiLog {
                    request: None,
                    status: None,
                    ..log
                });
            }
            FromChild::Change {
                scope,
                key,
                value,
                kind,
            } => {
                self.output += key.len() + value.as_ref().map_or(0, |v| v.expose().len());
                let id = (scope, key.clone());
                match &value {
                    Some(value) if kind != Kind::Text => {
                        self.kinds.insert(id, (value.clone(), kind));
                    }
                    _ => {
                        self.kinds.remove(&id);
                    }
                }
                // Only the last value matters.
                self.outcome
                    .changes
                    .retain(|c| c.scope != scope || c.key != key);
                let change = VariableChange { scope, key, value };
                self.bridge.changed(&change);
                self.outcome.changes.push(change);
            }
            FromChild::Next(name) => self.outcome.next_request = Some(name),
            FromChild::Skip => self.outcome.skip = true,
            FromChild::Visualizer(html) => {
                self.output += size(&html);
                self.outcome.visualizer = html;
            }
            _ => {}
        }
        self.output <= self.limits.output.saturating_add(1 << 20)
    }

    /// Notes a request in the console, and gives its place.
    fn log(&mut self, call: &Call) -> usize {
        if let Call::Send(request) = call {
            self.outcome.logs.push(ApiLog {
                level: ApiLogLevel::Info,
                text: String::new(),
                at: now(),
                request: Some(sent(request)),
                status: None,
            });
        }
        self.outcome.logs.len().saturating_sub(1)
    }

    fn received(
        &mut self,
        at: usize,
        call: &Call,
        result: Result<Given>,
    ) -> Result<Answer, String> {
        let result = match result {
            Ok(Given::Secret(value)) => {
                let text = value.map(|secret| {
                    let kind = match call {
                        Call::Secret { scope, key } => {
                            kind(self.kinds, *scope, key, secret.expose())
                        }
                        _ => Kind::Text,
                    };
                    let text = secret.expose().to_owned();
                    self.secrets.push(secret);
                    (text, kind)
                });
                Ok(Answer::Text(text))
            }
            Ok(Given::Response(r)) if r.body.len() > MAX_BODY => Err(format!(
                "the response is too large for a script (over {} MB)",
                MAX_BODY >> 20
            )),
            Ok(Given::Response(r)) => Ok(Answer::Response(Box::new(Response::from(r)))),
            Ok(Given::Cookies(list)) => Ok(Answer::Cookies(list)),
            Err(e) => Err(e.message),
        };
        if matches!(call, Call::Send(_))
            && let Some(log) = self.outcome.logs.get_mut(at)
        {
            match &result {
                Ok(Answer::Response(r)) => log.status = Some(r.response.code),
                Err(message) => {
                    log.level = ApiLogLevel::Error;
                    log.text.clone_from(message);
                }
                Ok(_) => {}
            }
        }
        result
    }

    /// The console, the tests and the errors do not show the secrets the script has read.
    fn mask(&mut self) {
        let mut logs = std::mem::take(&mut self.outcome.logs);
        for log in &mut logs {
            self.hide(&mut log.text);
            if let Some(sent) = &mut log.request {
                self.hide(&mut sent.url);
                sent.headers
                    .iter_mut()
                    .for_each(|h| self.hide(&mut h.value));
                sent.body.iter_mut().for_each(|b| self.hide(b));
            }
        }
        self.outcome.logs = logs;
        let mut tests = std::mem::take(&mut self.outcome.tests);
        for test in &mut tests {
            self.hide(&mut test.name);
            test.message.iter_mut().for_each(|m| self.hide(m));
        }
        self.outcome.tests = tests;
    }

    fn hide(&self, text: &mut String) {
        for secret in &self.secrets {
            let secret = secret.expose();
            if secret.len() >= MIN_MASK && text.contains(secret) {
                *text = text.replace(secret, "***");
            }
        }
    }
}

enum Given {
    Secret(Option<Secret>),
    Response(crate::ScriptResponse),
    Cookies(Vec<portopus_core::api::ApiCookie>),
}

async fn answer(
    bridge: &dyn Bridge,
    id: u64,
    at: usize,
    call: Call,
) -> (u64, usize, Call, Result<Given>) {
    let result = match call.clone() {
        Call::Secret { scope, key } => bridge.secret(scope, &key).await.map(Given::Secret),
        Call::Vault { name } => bridge.vault(&name).await.map(Given::Secret),
        Call::Send(request) => bridge.send(*request).await.map(Given::Response),
        Call::Cookies(op) => bridge.cookies(op).await.map(Given::Cookies),
        Call::RunRequest { id, variables } => bridge
            .run_request(&id, variables)
            .await
            .map(Given::Response),
    };
    (id, at, call, result)
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    u64::try_from(since.unwrap_or_default().as_millis()).unwrap_or(0)
}

fn sent(request: &ScriptRequest) -> ApiSent {
    let form = |list: &[ApiHeader]| {
        let pairs = list.iter().map(|p| format!("{}={}", p.name, p.value));
        pairs.collect::<Vec<_>>().join("&")
    };
    let body = match &request.body {
        ScriptBody::None | ScriptBody::File => None,
        ScriptBody::Raw { raw, .. } => Some(raw.clone()),
        ScriptBody::Urlencoded { urlencoded: list } | ScriptBody::Formdata { formdata: list } => {
            Some(form(list))
        }
        ScriptBody::Graphql { query, .. } => Some(query.clone()),
    };
    ApiSent {
        method: request.method.clone(),
        url: request.url.clone(),
        headers: request.headers.clone(),
        body_size: body.as_ref().map_or(0, |b| b.len() as u64),
        body: body.map(|b| b.chars().take(LOG_BODY).collect()),
    }
}
