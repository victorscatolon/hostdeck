//! Sends a request: scripts, variables, engine, history.
use super::bridge::ScriptBridge;
use super::links::check_files;
use super::{Api, blocking};
use crate::build;
use crate::index::{Shelf, method};
use crate::responses::Kept;
use crate::secrets::{MASKED, Mask};
use crate::vars::{Content, Resolver, Variables};
use portopus_core::api::*;
use portopus_core::{Error, ErrorCode, Result, Secret};
use portopus_http::{Body, ClientCert, CookieJar, Observer, Proxy, Route};
use portopus_script::{
    Limits, ScriptBody, ScriptInfo, ScriptRequest, ScriptResponse, ScriptRun, ScriptVariable,
    Session, VariableChange,
};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// Requests made by the scripts of one send, theirs included.
const SCRIPT_REQUESTS: u32 = 300;
/// `pm.execution.runRequest` inside another.
pub(super) const MAX_DEPTH: u32 = 3;
/// Text of a body kept in the history.
const HISTORY_BODY: usize = 512 << 10;
/// Logs and tests kept in the history.
const HISTORY_ITEMS: usize = 500;
const PROGRESS: Duration = Duration::from_millis(60);
/// Detail of the error of a request without an address.
const NO_ADDRESS: &str = "noAddress";

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a request finds around it.
pub(crate) struct Context {
    pub collection: Arc<ApiCollection>,
    /// From the root to the nearest.
    pub folders: Vec<Arc<ApiFolder>>,
    pub request: ApiRequest,
    pub environment: Option<Arc<ApiEnvironment>>,
    pub globals: Option<Arc<ApiEnvironment>>,
    pub local: Arc<ApiLocal>,
    pub access: ApiScriptAccess,
    pub auth: ApiAuth,
    pub settings: ApiSettings,
    /// In a linked collection, the local files the user chose on this computer.
    pub files: Option<Vec<String>>,
}

type Changes = HashMap<(ApiScope, String), Option<(Secret, bool)>>;

/// What stays from one request to the next, in a run, and between a request and those its scripts
/// send.
pub(crate) struct Flight {
    pub api: Api,
    pub collection_id: String,
    pub environment_id: Option<String>,
    /// Replaces the host of the collection. Empty is this computer.
    pub host_id: Option<String>,
    pub cancel: CancellationToken,
    pub jar: Arc<CookieJar>,
    /// Made by scripts to variables.
    changes: Mutex<Changes>,
    /// Row of the data file.
    data: Mutex<Map<String, Value>>,
    /// Secrets used so far, to be masked.
    secrets: Mutex<Vec<Secret>>,
    session: tokio::sync::Mutex<Session>,
    requests: AtomicU32,
    /// `Local` values given by `runRequest`.
    extra: Map<String, Value>,
    pub depth: u32,
}

#[derive(Default)]
pub(crate) struct Sent {
    pub result: ApiResult,
    /// `pm.execution.setNextRequest`.
    pub next: Option<Option<String>>,
    pub response: Option<ScriptResponse>,
}

/// Position in a run.
#[derive(Clone, Copy)]
pub(crate) struct Turn {
    pub iteration: u32,
    pub iterations: u32,
}

/// Passes on what the engine tells, without flooding whoever listens.
pub struct Events<F: Fn(ApiSendEvent) + Send + Sync> {
    send: F,
    last: Mutex<Option<Instant>>,
}

impl<F: Fn(ApiSendEvent) + Send + Sync> Events<F> {
    pub fn new(send: F) -> Self {
        Self {
            send,
            last: Mutex::new(None),
        }
    }
}

impl<F: Fn(ApiSendEvent) + Send + Sync> Observer for Events<F> {
    fn phase(&self, phase: ApiPhase) {
        (self.send)(ApiSendEvent::Phase { phase });
    }
    fn progress(&self, received: u64, total: Option<u64>) {
        let mut last = lock(&self.last);
        if last.is_none_or(|l| l.elapsed() >= PROGRESS) || total == Some(received) {
            *last = Some(Instant::now());
            (self.send)(ApiSendEvent::Progress { received, total });
        }
    }
    fn streaming(&self, response: &ApiResponse) {
        (self.send)(ApiSendEvent::Streaming {
            response: response.clone(),
        });
    }
    fn event(&self, event: ApiServerEvent) {
        (self.send)(ApiSendEvent::Event { event });
    }
}

/// Local files a body is made of.
pub(super) fn body_files(body: &Body) -> Vec<String> {
    let text = |p: &std::path::PathBuf| p.to_string_lossy().into_owned();
    match body {
        Body::File(path) => vec![text(path)],
        Body::Form(parts) => {
            let files = parts.iter().filter_map(|p| match &p.content {
                portopus_http::PartContent::File(path) => Some(text(path)),
                portopus_http::PartContent::Text(_) => None,
            });
            files.collect()
        }
        Body::None | Body::Bytes(_) => Vec::new(),
    }
}

pub(crate) fn failure(phase: ApiPhase, error: Error) -> ApiFailure {
    ApiFailure {
        phase,
        error: Some(error),
        ..ApiFailure::default()
    }
}

impl Context {
    pub fn new(
        index: &crate::index::Index,
        shelf: &Shelf,
        request: ApiRequest,
        environment_id: Option<&str>,
    ) -> Result<Self> {
        let collection = shelf.collection()?.clone();
        let folders = shelf.path(request.folder_id.as_deref());
        let environment = match environment_id {
            Some(id) => Some(
                index
                    .environments
                    .get(id)
                    .cloned()
                    .ok_or_else(|| Error::not_found("environment"))?,
            ),
            None => None,
        };
        let local = match index.locals.get(&collection.id) {
            Some(local) => local.clone(),
            None => Arc::new(index.local(&collection.id)),
        };
        Ok(Self {
            auth: build::effective_auth(&request.auth, &folders, &collection.auth),
            settings: build::effective_settings(&request.settings, &folders, &collection.settings),
            access: shelf.access(collection.link.is_some(), Some(&local)),
            globals: index.environments.get(GLOBALS_ID).cloned(),
            files: (collection.link.is_some()).then(|| {
                local
                    .link
                    .as_ref()
                    .map(|l| l.files.clone())
                    .unwrap_or_default()
            }),
            environment,
            local,
            folders,
            collection,
            request,
        })
    }

    /// Of the collection, of each folder and of the request.
    fn scripts(&self, stage: ApiScriptStage) -> Vec<(String, String)> {
        let of = |s: &ApiScripts| match stage {
            ApiScriptStage::PreRequest => s.pre_request.clone(),
            ApiScriptStage::Test => s.test.clone(),
        };
        std::iter::once(("collection".to_owned(), of(&self.collection.scripts)))
            .chain(
                self.folders
                    .iter()
                    .map(|f| (f.name.clone(), of(&f.scripts))),
            )
            .chain(std::iter::once((
                self.request.name.clone(),
                of(&self.request.scripts),
            )))
            .filter(|(_, source)| !source.trim().is_empty())
            .collect()
    }

    fn has_scripts(&self) -> bool {
        [ApiScriptStage::PreRequest, ApiScriptStage::Test]
            .iter()
            .any(|s| !self.scripts(*s).is_empty())
    }

    pub fn variables(&self) -> Variables {
        Variables::new(
            &self.collection,
            &self.folders,
            self.environment.as_deref(),
            self.globals.as_deref(),
            &self.local,
        )
    }
}

/// As the scripts receive them: a secret goes without its value.
fn for_script(vars: &Variables) -> Vec<(ApiScope, Vec<ScriptVariable>)> {
    let scopes = [
        ApiScope::Environment,
        ApiScope::Collection,
        ApiScope::Global,
        ApiScope::Local,
    ];
    scopes
        .into_iter()
        .map(|scope| {
            let mut seen = std::collections::HashSet::new();
            let mut list = Vec::new();
            for layer in &vars.layers {
                let folder = scope == ApiScope::Collection && layer.scope == ApiScope::Folder;
                if layer.scope != scope && !folder {
                    continue;
                }
                for (key, var) in &layer.vars {
                    if seen.insert(key.as_str()) {
                        list.push(ScriptVariable {
                            key: key.clone(),
                            value: match &var.content {
                                Content::Text(text) if !var.secret => Some(text.clone()),
                                _ => None,
                            },
                        });
                    }
                }
            }
            (scope, list)
        })
        .collect()
}

pub(crate) fn script_response(response: &ApiResponse, body: Vec<u8>) -> ScriptResponse {
    ScriptResponse {
        code: response.status,
        status: response.status_text.clone(),
        headers: response.headers.clone(),
        body,
        response_time: response.timings.total,
        response_size: response.size,
        cookies: response.cookies.clone(),
    }
}

/// The request as it was sent, for the test scripts, with the secrets masked.
fn sent_for_script(
    mut request: ScriptRequest,
    sent: &ApiSent,
    body: &Body,
    mask: &Mask,
) -> ScriptRequest {
    if !sent.url.is_empty() {
        request.method.clone_from(&sent.method);
        request.url.clone_from(&sent.url);
        request.headers.clone_from(&sent.headers);
    }
    if let (ScriptBody::Raw { raw, .. }, Body::Bytes(bytes)) = (&mut request.body, body) {
        *raw = String::from_utf8_lossy(bytes).into_owned();
        mask.text(raw);
    }
    request
}

impl Flight {
    pub async fn new(
        api: &Api,
        collection_id: &str,
        environment_id: Option<&str>,
        host_id: Option<&str>,
        cancel: CancellationToken,
    ) -> Result<Self> {
        Ok(Self {
            api: api.clone(),
            collection_id: collection_id.to_owned(),
            environment_id: environment_id.map(str::to_owned),
            host_id: host_id.map(str::to_owned),
            cancel,
            jar: api.jar(collection_id).await?,
            changes: Mutex::default(),
            data: Mutex::default(),
            secrets: Mutex::default(),
            session: tokio::sync::Mutex::new(api.0.scripts.session()),
            requests: AtomicU32::new(0),
            extra: Map::new(),
            depth: 0,
        })
    }

    /// For a request that a script runs: a script process of its own, since that of the caller is
    /// busy, and the variables as they are.
    fn nested(&self, extra: Map<String, Value>) -> Self {
        Self {
            api: self.api.clone(),
            collection_id: self.collection_id.clone(),
            environment_id: self.environment_id.clone(),
            host_id: self.host_id.clone(),
            cancel: self.cancel.clone(),
            jar: self.jar.clone(),
            changes: Mutex::new(lock(&self.changes).clone()),
            data: Mutex::new(lock(&self.data).clone()),
            secrets: Mutex::default(),
            session: tokio::sync::Mutex::new(self.api.0.scripts.session()),
            requests: AtomicU32::new(self.requests.load(Ordering::Relaxed)),
            extra,
            depth: self.depth + 1,
        }
    }

    pub fn set_data(&self, data: Map<String, Value>) {
        *lock(&self.data) = data;
    }

    /// Before each request of a run.
    pub fn restart_count(&self) {
        self.requests.store(0, Ordering::Relaxed);
    }

    /// One more request made by a script.
    pub fn count(&self) -> Result<()> {
        if self.requests.fetch_add(1, Ordering::Relaxed) >= SCRIPT_REQUESTS {
            return Err(Error::invalid("the scripts made too many requests"));
        }
        Ok(())
    }

    pub fn hide(&self, secrets: impl IntoIterator<Item = Secret>) {
        let mut all = lock(&self.secrets);
        for secret in secrets {
            if !all.contains(&secret) {
                all.push(secret);
            }
        }
    }

    pub fn mask(&self) -> Mask {
        Mask::new(lock(&self.secrets).iter().cloned())
    }

    /// Those of the request, with what the scripts changed and the row of data.
    pub fn variables(&self, context: &Context) -> Variables {
        let mut vars = context.variables();
        vars.set_data(&lock(&self.data));
        for ((scope, key), change) in lock(&self.changes).iter() {
            vars.set_as(*scope, key, change.as_ref());
        }
        for (key, value) in &self.extra {
            let text = match value {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            vars.set(ApiScope::Local, key, Some(&Secret::new(text)));
        }
        vars
    }

    /// A script changed a variable. One that was secret stays so.
    pub fn keep(&self, context: &Context, change: &VariableChange) {
        let vars = self.variables(context);
        let secret = vars
            .in_scope(change.scope, &change.key)
            .is_some_and(|v| v.secret);
        let value = change.value.clone().map(|v| (v, secret));
        self.hide(value.iter().filter(|_| secret).map(|(v, _)| v.clone()));
        lock(&self.changes).insert((change.scope, change.key.clone()), value);
    }

    /// Saves what the scripts changed in the variables of this computer.
    pub async fn keep_changes(&self) -> Result<()> {
        let changes = lock(&self.changes).clone();
        self.api
            .keep_changes(
                &self.collection_id,
                self.environment_id.as_deref(),
                &changes,
            )
            .await
    }

    pub async fn options(
        &self,
        context: &Context,
        vars: &mut Resolver<'_>,
    ) -> Result<portopus_http::Options> {
        let collection = &context.collection;
        let host = match self.host_id.as_deref() {
            Some(id) => Some(id),
            None => collection.host_id.as_deref(),
        };
        let route = match host.filter(|id| !id.is_empty()) {
            Some(id) => Route::Host {
                id: id.to_owned(),
                dialer: self.api.0.options.hosts.dialer(id),
            },
            None => Route::Direct,
        };
        let proxy = vars.text(collection.proxy.trim()).await?;
        let mut client_certs = Vec::new();
        for cert in &collection.client_certs {
            let paths = [&cert.cert_path, &cert.key_path, &cert.pfx_path];
            for path in paths.into_iter().flatten() {
                build::local_path(path)?;
            }
            let passphrase = vars.value(&cert.passphrase, true).await?;
            client_certs.push(ClientCert {
                cert: ApiClientCert {
                    passphrase: ApiValue::default(),
                    ..cert.clone()
                },
                passphrase: (!passphrase.is_empty()).then_some(passphrase),
            });
        }
        Ok(portopus_http::Options {
            route,
            proxy: match proxy.as_str() {
                "" => Proxy::System,
                "direct" => Proxy::None,
                url => Proxy::Url(Secret::new(url)),
            },
            ca_pem: collection.ca_certs.clone(),
            client_certs,
            trusted: context.local.trusted_certs.clone(),
            cookies: (context.settings.cookies != Some(false)).then(|| self.jar.clone()),
            ..build::options(&context.settings)
        })
    }

    /// Complete request, ready for the engine.
    pub async fn prepare(
        &self,
        context: &Context,
        request: &ApiRequest,
        auth: &ApiAuth,
        vars: &mut Resolver<'_>,
    ) -> Result<portopus_http::Request> {
        let encoded = context.settings.encode_url.unwrap_or(true);
        let auth = self.api.fresh_token(self, context, auth, vars).await?;
        let mut ready = build::request(vars, request, &auth, encoded).await?;
        if let Some(allowed) = &context.files {
            check_files(body_files(&ready.body), allowed.clone()).await?;
        }
        ready.options = self.options(context, vars).await?;
        self.hide(vars.used.iter().cloned());
        ready.mask = lock(&self.secrets).clone();
        Ok(ready)
    }

    fn info(&self, context: &Context, stage: ApiScriptStage, turn: Turn) -> ScriptInfo {
        let folders = context.folders.iter().map(|f| f.name.clone());
        ScriptInfo {
            event_name: match stage {
                ApiScriptStage::PreRequest => "prerequest".into(),
                ApiScriptStage::Test => "test".into(),
            },
            request_name: context.request.name.clone(),
            request_id: context.request.id.clone(),
            iteration: turn.iteration,
            iteration_count: turn.iterations,
            location: std::iter::once(context.collection.name.clone())
                .chain(folders)
                .chain(std::iter::once(context.request.name.clone()))
                .collect(),
            environment_name: context
                .environment
                .as_ref()
                .map(|e| e.name.clone())
                .unwrap_or_default(),
        }
    }

    /// Runs the scripts of a stage in order. `false` if one of them failed.
    #[allow(clippy::too_many_arguments)]
    async fn scripts(
        &self,
        context: &Context,
        stage: ApiScriptStage,
        turn: Turn,
        mut request: ScriptRequest,
        response: Option<ScriptResponse>,
        out: &mut Sent,
        visualizer: &mut Option<String>,
    ) -> (ScriptRequest, bool) {
        for (origin, source) in context.scripts(stage) {
            let run = ScriptRun {
                stage,
                origin,
                source,
                request,
                response: response.clone(),
                variables: for_script(&self.variables(context)),
                data: lock(&self.data).clone(),
                info: self.info(context, stage, turn),
            };
            let bridge = ScriptBridge {
                flight: self,
                context,
            };
            let outcome = {
                let mut session = self.session.lock().await;
                session
                    .run(&run, &bridge, &Limits::default(), &self.cancel)
                    .await
            };
            request = outcome.request;
            out.result.tests.extend(outcome.tests);
            out.result.logs.extend(outcome.logs);
            if outcome.next_request.is_some() {
                out.next = outcome.next_request;
            }
            if outcome.visualizer.is_some() {
                *visualizer = outcome.visualizer;
            }
            out.result.skipped |= outcome.skip;
            if let Some(error) = outcome.error {
                out.result.script_errors.push(error);
                return (request, false);
            }
            if out.result.skipped && stage == ApiScriptStage::PreRequest {
                break;
            }
        }
        (request, true)
    }

    /// Scripts before, request, scripts after.
    pub async fn send(&self, context: Context, turn: Turn, observer: &dyn Observer) -> Sent {
        let mut out = Sent::default();
        self.send_into(&context, turn, observer, &mut out).await;
        let mask = self.mask();
        let result = &mut out.result;
        mask.sent(&mut result.sent);
        result.logs.iter_mut().for_each(|l| mask.log(l));
        for error in &mut result.script_errors {
            mask.text(&mut error.message);
        }
        for test in &mut result.tests {
            mask.text(&mut test.name);
            if let Some(message) = &mut test.message {
                mask.text(message);
            }
        }
        if let Some(error) = result.failure.as_mut().and_then(|f| f.error.as_mut()) {
            mask.text(&mut error.message);
        }
        out
    }

    async fn send_into(
        &self,
        context: &Context,
        turn: Turn,
        observer: &dyn Observer,
        out: &mut Sent,
    ) {
        if context.request.kind != ApiRequestKind::Http {
            let error = Error::new(
                ErrorCode::Unsupported,
                "WebSocket and gRPC requests are opened as a conversation",
            );
            out.result.failure = Some(failure(ApiPhase::Preparing, error));
            return;
        }
        observer.phase(ApiPhase::Preparing);
        let allowed = context.access == ApiScriptAccess::Allowed;
        out.result.scripts_blocked = !allowed && context.has_scripts();
        let mut request = context.request.clone();
        let mut auth = context.auth.clone();
        let mut visualizer = None;
        let mut script_view = build::to_script(&request, &auth);
        if allowed && !context.scripts(ApiScriptStage::PreRequest).is_empty() {
            observer.phase(ApiPhase::PreRequest);
            let (after, ok) = self
                .scripts(
                    context,
                    ApiScriptStage::PreRequest,
                    turn,
                    script_view.clone(),
                    None,
                    out,
                    &mut visualizer,
                )
                .await;
            if out.result.skipped {
                return;
            }
            let failed = if self.cancel.is_cancelled() {
                Some(Error::cancelled())
            } else if ok {
                build::apply_script(&script_view, &after, &mut request, &mut auth).err()
            } else {
                Some(
                    Error::invalid("a pre-request script failed, so the request was not sent")
                        .with_detail("scriptFailed"),
                )
            };
            if let Some(error) = failed {
                out.result.failure = Some(failure(ApiPhase::PreRequest, error));
                return;
            }
            script_view = after;
        }

        let vars = self.variables(context);
        let mut resolver = Resolver::new(&self.api.0.store, &vars, true);
        let ready = self.prepare(context, &request, &auth, &mut resolver).await;
        self.hide(resolver.used.iter().cloned());
        out.result.unresolved = std::mem::take(&mut resolver.unresolved)
            .into_iter()
            .collect();
        let ready = match ready {
            Ok(ready) => ready,
            Err(error) => {
                out.result.failure = Some(failure(ApiPhase::Preparing, error));
                return;
            }
        };
        let body = match &ready.body {
            Body::Bytes(bytes) => Body::Bytes(bytes.clone()),
            _ => Body::None,
        };
        let outcome = self.api.0.engine.send(ready, observer, &self.cancel).await;
        out.result.sent = outcome.sent;
        out.result.failure = outcome.failure;
        let Some(mut response) = outcome.response else {
            return;
        };
        response.id = portopus_core::new_id();
        if out.result.failure.is_none() {
            let test = self
                .api
                .check_spec(&context.request, &response, &outcome.body)
                .await;
            out.result.tests.extend(test);
        }
        if allowed
            && out.result.failure.is_none()
            && !context.scripts(ApiScriptStage::Test).is_empty()
        {
            observer.phase(ApiPhase::Tests);
            let view = sent_for_script(script_view, &out.result.sent, &body, &self.mask());
            let seen = script_response(&response, outcome.body.clone());
            self.scripts(
                context,
                ApiScriptStage::Test,
                turn,
                view,
                Some(seen),
                out,
                &mut visualizer,
            )
            .await;
            // Asked after the response, it only concerns what comes next.
            out.result.skipped = false;
        }
        if self.depth > 0 {
            out.response = Some(script_response(&response, outcome.body));
            out.result.response = Some(response);
            return;
        }
        out.result.visualizer = visualizer.is_some();
        out.result.response = Some(response.clone());
        // Locked meanwhile: nothing stays in memory.
        if self.api.0.store.is_unlocked() {
            let kept = Kept {
                body: outcome.body,
                visualizer,
                response,
            };
            let id = kept.response.id.clone();
            lock(&self.api.0.responses).add(&id, kept);
        }
    }

    /// `pm.execution.runRequest`: by id, or by name.
    pub async fn run_nested(
        &self,
        id: &str,
        variables: Map<String, Value>,
    ) -> Result<ScriptResponse> {
        if self.depth >= MAX_DEPTH {
            return Err(Error::invalid("runRequest is nested too deep"));
        }
        self.count()?;
        let context = self
            .api
            .read(|index| {
                let shelf = index.shelf(&self.collection_id)?;
                let request = shelf.requests.get(id).or_else(|| {
                    let mut named = shelf.requests.values().filter(|r| r.name == id);
                    named.next().filter(|_| named.next().is_none())
                });
                let request = request.ok_or_else(|| Error::not_found("request of runRequest"))?;
                Context::new(
                    index,
                    shelf,
                    request.as_ref().clone(),
                    self.environment_id.as_deref(),
                )
            })
            .await?;
        let nested = self.nested(variables);
        let turn = Turn {
            iteration: 0,
            iterations: 1,
        };
        let sent = Box::pin(nested.send(context, turn, &portopus_http::Quiet)).await;
        self.requests
            .store(nested.requests.load(Ordering::Relaxed), Ordering::Relaxed);
        self.hide(lock(&nested.secrets).iter().cloned());
        {
            let mut changes = lock(&self.changes);
            let inner = lock(&nested.changes);
            let shared = inner.iter().filter(|((s, _), _)| *s != ApiScope::Local);
            changes.extend(shared.map(|(k, v)| (k.clone(), v.clone())));
        }
        match (sent.response, sent.result.failure) {
            (Some(response), _) => Ok(response),
            (None, Some(failure)) => Err(failure
                .error
                .unwrap_or_else(|| Error::internal("the request failed"))),
            (None, None) => Err(Error::new(
                ErrorCode::Cancelled,
                "the request was skipped by its own script",
            )),
        }
    }
}

impl Api {
    pub(crate) async fn context(&self, call: &ApiCall) -> Result<Context> {
        self.read(|index| {
            let shelf = index.shelf(&call.request.collection_id)?;
            let environment = call.environment_id.as_deref();
            Context::new(index, shelf, call.request.clone(), environment)
        })
        .await
    }

    /// The network may fail and it is still a result. An error means there was nothing to send.
    pub async fn send(
        &self,
        call: ApiCall,
        observer: &dyn Observer,
        cancel: &CancellationToken,
    ) -> Result<ApiResult> {
        let context = self.context(&call).await?;
        let flight = Flight::new(
            self,
            &call.request.collection_id,
            call.environment_id.as_deref(),
            call.host_id.as_deref(),
            cancel.clone(),
        )
        .await?;
        let environment = context
            .environment
            .as_ref()
            .map(|e| e.name.clone())
            .unwrap_or_default();
        let turn = Turn {
            iteration: 0,
            iterations: 1,
        };
        let sent = flight.send(context, turn, observer).await;
        let nothing = sent.result.failure.as_ref().and_then(|f| f.error.as_ref());
        if let Some(error) = nothing.filter(|e| e.detail.as_deref() == Some(NO_ADDRESS)) {
            return Err(error.clone());
        }
        // The vault may have been locked meanwhile, and what was sent was sent.
        if let Err(e) = flight.keep_changes().await {
            tracing::warn!(code = ?e.code, "variables changed by a script were not saved");
        }
        self.save_cookies(&call.request.collection_id).await;
        if !sent.result.skipped
            && let Err(e) = self
                .add_history(&call.request, &sent.result, environment, &flight.mask())
                .await
        {
            tracing::warn!(code = ?e.code, "request not added to the history");
        }
        Ok(sent.result)
    }

    async fn add_history(
        &self,
        request: &ApiRequest,
        result: &ApiResult,
        environment: String,
        mask: &Mask,
    ) -> Result<()> {
        if !self.0.store.preferences().await?.api_history {
            return Ok(());
        }
        let (request, mut result, mask) = (request.clone(), result.clone(), mask.clone());
        let at = self.0.store.now();
        let entry = blocking(move || {
            for_history(&mut result, &mask);
            let response = result.response.as_ref();
            let error = result.failure.as_ref().and_then(|f| f.error.as_ref());
            Ok(ApiHistoryEntry {
                item: ApiHistoryItem {
                    id: portopus_core::new_id(),
                    collection_id: request.collection_id.clone(),
                    request_id: Some(request.id.clone()).filter(|id| !id.is_empty()),
                    name: request.name.clone(),
                    method: match result.sent.method.as_str() {
                        "" => method(&request).to_owned(),
                        m => m.to_owned(),
                    },
                    url: match result.sent.url.as_str() {
                        "" => request.url.clone(),
                        u => u.to_owned(),
                    },
                    status: response.map(|r| r.status),
                    error: error.map(|e| e.message.clone()),
                    elapsed_ms: response.map_or(0, |r| r.timings.total.round() as u64),
                    size: response.map_or(0, |r| r.size),
                    at,
                    environment,
                },
                request: build::without_secrets(&request),
                result,
            })
        })
        .await?;
        self.0.store.api_history_add(&entry).await
    }
}

/// Cuts the text at a character.
pub(crate) fn cut(text: &mut String, limit: usize) -> bool {
    if text.len() <= limit {
        return false;
    }
    let mut at = limit;
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    text.truncate(at);
    true
}

fn for_history(result: &mut ApiResult, mask: &Mask) {
    mask.sent(&mut result.sent);
    if let Some(body) = &mut result.sent.body {
        cut(body, HISTORY_BODY);
    }
    result.logs.truncate(HISTORY_ITEMS);
    result.tests.truncate(HISTORY_ITEMS);
    result.logs.iter_mut().for_each(|l| mask.log(l));
    // The document of the visualizer stays in memory only.
    result.visualizer = false;
    if let Some(response) = &mut result.response {
        mask.headers(&mut response.headers);
        mask.text(&mut response.url);
        for cookie in &mut response.cookies {
            cookie.value = MASKED.into();
        }
        for hop in &mut response.redirects {
            mask.text(&mut hop.url);
            mask.text(&mut hop.location);
        }
        if let Some(text) = &mut response.text {
            // First, so that a secret is not cut in two.
            mask.text(text);
            response.text_truncated |= cut(text, HISTORY_BODY);
        }
    }
}
