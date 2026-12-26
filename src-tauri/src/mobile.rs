//! What Android does through the app's own Kotlin plugin (`DevicePlugin.kt`). See
//! docs/decisions/0160-android.md.
use crate::commands::{LatestVersion, PickOptions};
use crate::events::{emit, lock_if_idle};
use crate::state::{AppState, lock};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use portopus_api::ApiPreview;
use portopus_client::{Auth, Http, HttpOptions};
use portopus_core::files::TransferState;
use portopus_core::ssh::ConnectionState;
use portopus_core::{Error, ErrorCode, Result, Secret, new_id};
use portopus_vault::keychain;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::plugin::mobile::PluginInvokeError;
use tauri::plugin::{PluginHandle, TauriPlugin};
use tauri::{AppHandle, Manager, Wry};
use zeroize::Zeroizing;

const PACKAGE: &str = "dev.portopus.app";
const RELEASES: &str = "https://github.com/victorscatolon/portopus/releases";
/// How often what is open is counted, to tell the system that the app is in use.
const WATCH: Duration = Duration::from_secs(1);

static DEVICE: OnceLock<Device> = OnceLock::new();

pub struct Device {
    plugin: PluginHandle<Wry>,
    /// Paths given to the core to write, with the place each one goes to.
    saving: Mutex<HashMap<String, Saving>>,
}

struct Saving {
    uri: String,
    directory: bool,
}

pub fn device() -> Result<&'static Device> {
    DEVICE
        .get()
        .ok_or_else(|| Error::internal("the device plugin did not start"))
}

/// The plugin answers a failure with one of these codes.
fn failed(e: PluginInvokeError) -> Error {
    let code = match &e {
        PluginInvokeError::InvokeRejected(r) => r.code.as_deref().unwrap_or_default(),
        _ => "",
    };
    let code = match code {
        "cancelled" => return Error::cancelled(),
        "notFound" => ErrorCode::NotFound,
        "denied" => ErrorCode::PermissionDenied,
        "unsupported" => ErrorCode::Unsupported,
        _ => ErrorCode::Io,
    };
    let message = match &e {
        PluginInvokeError::InvokeRejected(r) => r.message.clone(),
        other => Some(other.to_string()),
    };
    Error::new(code, message.unwrap_or_else(|| "the system refused".into()))
}

impl Device {
    /// Blocks. Never on the main thread, which is the one that answers.
    fn call<T: DeserializeOwned>(&self, name: &str, args: impl Serialize) -> Result<T> {
        self.plugin.run_mobile_plugin(name, args).map_err(failed)
    }

    async fn ask<T: DeserializeOwned + Send + 'static>(
        &self,
        name: &str,
        args: impl Serialize,
    ) -> Result<T> {
        let answer = self.plugin.run_mobile_plugin_async(name, args).await;
        answer.map_err(failed)
    }

    /// Does not wait for the answer: it may be called from the main thread.
    fn tell(&'static self, name: &'static str, args: Value) {
        tauri::async_runtime::spawn(async move {
            if let Err(e) = self.ask::<Value>(name, args).await {
                tracing::warn!("{name}: {e}");
            }
        });
    }

    pub fn preview(&'static self, preview: &ApiPreview, policy: &str) -> Result<()> {
        self.tell(
            "openPreview",
            json!({
                "html": STANDARD.encode(&preview.html),
                "contentType": preview.content_type,
                "policy": policy,
                "scripts": preview.visualizer,
            }),
        );
        Ok(())
    }
}

pub fn close_previews() {
    if let Ok(device) = device() {
        device.tell("closePreviews", json!({}));
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
enum Signal {
    /// The user touched a notification.
    Opened { target: String },
}

pub fn plugin() -> TauriPlugin<Wry> {
    tauri::plugin::Builder::new("device")
        .setup(|app, api| {
            let plugin = api.register_android_plugin(PACKAGE, "DevicePlugin")?;
            let _ = DEVICE.set(Device {
                plugin,
                saving: Mutex::default(),
            });
            keychain::install(Box::new(DeviceKeychain));
            listen(app)?;
            tauri::async_runtime::spawn(keep_alive(app.clone()));
            Ok(())
        })
        .build()
}

fn listen(app: &AppHandle) -> Result<()> {
    let app = app.clone();
    let channel: Channel<Value> = Channel::new(move |body| {
        let signal = match &body {
            InvokeResponseBody::Json(text) => serde_json::from_str(text),
            InvokeResponseBody::Raw(bytes) => serde_json::from_slice(bytes),
        };
        match signal {
            Ok(Signal::Opened { target }) => emit(&app, "notification:opened", target),
            Err(e) => tracing::warn!("unknown signal of the device: {e}"),
        }
        Ok(())
    });
    device()?.tell("listen", json!({ "channel": channel }));
    Ok(())
}

/// What the system would end if the app left the screen.
#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize)]
struct Activity {
    sessions: usize,
    transfers: usize,
}

fn activity(state: &AppState) -> Activity {
    let ssh = state.connector.connections().into_iter();
    // One that is reconnecting counts: without the service it would never come back.
    let ssh = ssh.filter(|c| !matches!(c.state, ConnectionState::Disconnected { .. }));
    let sessions = ssh.count()
        + lock(&state.terminals).values().filter(|t| t.direct).count()
        + lock(&state.desktops).len()
        + lock(&state.databases).len();
    let running = |s: TransferState| matches!(s, TransferState::Running | TransferState::Queued);
    let transfers = state.transfers.list();
    Activity {
        sessions,
        transfers: transfers.into_iter().filter(|t| running(t.state)).count(),
    }
}

/// Keeps a service in the foreground while something is open.
async fn keep_alive(app: AppHandle) {
    let mut last = Activity::default();
    loop {
        tokio::time::sleep(WATCH).await;
        let Some(state) = app.try_state::<AppState>() else {
            continue;
        };
        let now = activity(&state);
        if now == last {
            continue;
        }
        match device() {
            Ok(device) => match device.ask::<Value>("keepAlive", now).await {
                Ok(_) => last = now,
                // Not allowed with the app out of the screen: tried again until it is.
                Err(e) => tracing::debug!("the service did not change: {e}"),
            },
            Err(e) => tracing::warn!("{e}"),
        }
    }
}

/// The app is back on the screen: the time away counts for the lock, and the network may be another.
pub fn resumed(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        lock_if_idle(&state).await;
        state.connector.ssh.retry_now();
    });
}

/// `target` goes back to the UI when the user touches it; the core does not read it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub target: String,
}

pub fn show(_: &AppHandle, notice: Notice) {
    if let Ok(device) = device() {
        device.tell("notify", json!(notice));
    }
}

#[derive(Deserialize)]
struct Paths {
    paths: Vec<String>,
}

pub async fn pick(options: PickOptions) -> Result<Vec<String>> {
    let picked: Paths = device()?.ask("pick", options).await?;
    Ok(picked.paths)
}

#[derive(Deserialize)]
struct Target {
    path: String,
    uri: String,
}

pub async fn pick_save(name: String, directory: bool) -> Result<Option<String>> {
    let device = device()?;
    let args = json!({ "name": name, "directory": directory });
    let target: Target = match device.ask("pickSave", args).await {
        Ok(target) => target,
        Err(e) if e.code == ErrorCode::Cancelled => return Ok(None),
        Err(e) => return Err(e),
    };
    let saving = Saving {
        uri: target.uri,
        directory,
    };
    lock(&device.saving).insert(target.path.clone(), saving);
    Ok(Some(target.path))
}

pub async fn deliver(path: String, written: bool) -> Result<()> {
    let device = device()?;
    let saving = lock(&device.saving).remove(&path);
    let Some(Saving { uri, directory }) = saving else {
        return Err(Error::not_found("file being saved"));
    };
    let args = json!({ "path": path, "uri": uri, "directory": directory, "written": written });
    device.ask::<Value>("deliver", args).await.map(drop)
}

pub async fn bars(color: String, dark: bool) -> Result<()> {
    let args = json!({ "color": color, "dark": dark });
    device()?.ask::<Value>("bars", args).await.map(drop)
}

pub async fn keys(raw: bool, show: bool) -> Result<()> {
    let args = json!({ "raw": raw, "show": show });
    device()?.ask::<Value>("keys", args).await.map(drop)
}

pub async fn hide() -> Result<()> {
    device()?.ask::<Value>("hide", json!({})).await.map(drop)
}

/// The app of the phone is not replaced by itself: the interface shows where to download it.
pub async fn latest_version() -> Result<Option<LatestVersion>> {
    let http = Http::new(HttpOptions::new("https://api.github.com/", Auth::None))?;
    let release = http
        .get("repos/victorscatolon/portopus/releases/latest", &[])
        .await?;
    let version = release["tag_name"].as_str().unwrap_or_default();
    let version = version.trim_start_matches('v');
    if !newer(version, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    Ok(Some(LatestVersion {
        url: format!("{RELEASES}/tag/v{version}"),
        version: version.to_owned(),
    }))
}

fn newer(found: &str, current: &str) -> bool {
    let read = |text: &str| {
        let parts: Vec<u64> = text.split('.').filter_map(|p| p.parse().ok()).collect();
        <[u64; 3]>::try_from(parts).ok()
    };
    matches!((read(found), read(current)), (Some(a), Some(b)) if a > b)
}

/// The key is encrypted by one that only a fingerprint or a face releases, kept by the hardware.
struct DeviceKeychain;

impl keychain::Keychain for DeviceKeychain {
    fn available(&self) -> bool {
        #[derive(Deserialize)]
        struct Answer {
            available: bool,
        }
        device()
            .and_then(|d| d.call::<Answer>("keyAvailable", json!({})))
            .is_ok_and(|a| a.available)
    }

    fn save(&self, vault_id: &str, key: &[u8]) -> Result<()> {
        let key = Zeroizing::new(STANDARD.encode(key));
        let args = json!({ "id": vault_id, "key": *key });
        device()?.call::<Value>("keySave", args).map(drop)
    }

    fn load(&self, vault_id: &str) -> Result<Zeroizing<Vec<u8>>> {
        #[derive(Deserialize)]
        struct Answer {
            key: String,
        }
        let found: Answer = device()?.call("keyLoad", json!({ "id": vault_id }))?;
        let key = Zeroizing::new(found.key);
        STANDARD
            .decode(key.as_bytes())
            .map(Zeroizing::new)
            .map_err(|_| Error::internal("the saved key is not valid"))
    }

    fn delete(&self, vault_id: &str) -> Result<()> {
        let args = json!({ "id": vault_id });
        device()?.call::<Value>("keyDelete", args).map(drop)
    }
}

/// Copies secrets marked as such, so that the system does not show them, and clears them later.
#[derive(Default)]
pub struct SecretClipboard {
    held: Mutex<Option<Secret>>,
}

impl SecretClipboard {
    pub fn copy(self: &Arc<Self>, value: Secret, clear_after: Option<Duration>) -> Result<()> {
        device()?.call::<Value>("copySecret", json!({ "text": value.expose() }))?;
        *lock(&self.held) = Some(value.clone());
        if let Some(after) = clear_after {
            let me = Arc::downgrade(self);
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(after).await;
                if let Some(me) = me.upgrade() {
                    me.clear(Some(&value));
                }
            });
        }
        Ok(())
    }

    pub fn clear_now(&self) {
        self.clear(None);
    }

    /// With `only`, does not touch a secret copied later, which has its own deadline.
    fn clear(&self, only: Option<&Secret>) {
        let mut held = lock(&self.held);
        if held.as_ref().is_none_or(|h| only.is_some_and(|o| o != h)) {
            return;
        }
        *held = None;
        if let Ok(device) = device() {
            device.tell("clearSecret", json!({}));
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum Clip {
    Empty,
    Text { text: String },
    Files { paths: Vec<String> },
}

/// A copied image becomes a file, as on a computer.
#[derive(Clone)]
pub struct PastedImages {
    dir: PathBuf,
}

impl PastedImages {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn read_clipboard(&self) -> Result<Clip> {
        let path = self.dir.join(format!("image-{}.png", new_id()));
        device()?.call("readClipboard", json!({ "image": path }))
    }
}

/// `PortopusApp` calls it before anything else: checking certificates needs the context of the app.
#[allow(unsafe_code, non_snake_case)]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_portopus_app_PortopusApp_start<'local>(
    mut env: jni::EnvUnowned<'local>,
    _: jni::objects::JClass<'local>,
    context: jni::objects::JObject<'local>,
) {
    env.with_env(|env| rustls_platform_verifier::android::init_with_env(env, context))
        .resolve::<jni::errors::LogErrorAndDefault>();
}
