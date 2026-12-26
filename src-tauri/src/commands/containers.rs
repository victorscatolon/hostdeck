use super::App;
use crate::containers::check_id;
use portopus_containers::Engine;
use portopus_core::containers::*;
use portopus_core::model::{Environment, Host, VaultState};
use portopus_core::{Error, ErrorCode, Result};
use portopus_store::{Store, StoreEvent};
use tauri::ipc::{Channel, IpcResponse};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Engines found so far. `refresh` looks again before answering, unless it was done a moment ago.
#[tauri::command]
pub async fn container_engines(app: App<'_>, refresh: bool) -> Result<Vec<ContainerEngineInfo>> {
    app.require_unlocked()?;
    if refresh {
        app.containers.refresh().await;
    }
    Ok(app.containers.list())
}

/// Ends when the vault locks.
async fn locked(events: &mut broadcast::Receiver<StoreEvent>, store: &Store) {
    loop {
        match events.recv().await {
            Ok(StoreEvent::Vault(VaultState::Unlocked)) => {}
            Ok(StoreEvent::Vault(_)) | Err(RecvError::Closed) => return,
            Err(RecvError::Lagged(_)) if !store.is_unlocked() => return,
            _ => {}
        }
    }
}

/// Delivers what `work` produces until it ends or `deliver` refuses.
async fn relay<T>(
    work: impl Future<Output = Result<()>>,
    mut items: mpsc::Receiver<T>,
    mut deliver: impl FnMut(T) -> bool,
) -> Result<()> {
    tokio::pin!(work);
    loop {
        tokio::select! {
            biased;
            Some(item) = items.recv() => {
                if !deliver(item) {
                    return Ok(());
                }
            }
            result = &mut work => {
                while let Ok(item) = items.try_recv() {
                    if !deliver(item) {
                        break;
                    }
                }
                return result;
            }
        }
    }
}

type Pipe<T> = (mpsc::Sender<T>, mpsc::Receiver<T>);

struct Outlet<T> {
    store: Store,
    channel: Channel<T>,
}

impl<T: IpcResponse> Outlet<T> {
    /// False when nothing else should be sent.
    fn deliver(&self, item: T) -> bool {
        self.store.is_unlocked() && self.channel.send(item).is_ok()
    }
}

/// Runs until it ends, `op_cancel` is called, the interface is gone or the vault locks. After
/// locking nothing else is delivered, and the interface has to ask again.
async fn follow<T: IpcResponse>(
    app: &App<'_>,
    op_id: &str,
    channel: Channel<T>,
    work: impl AsyncFnOnce(CancellationToken, Pipe<T>, Outlet<T>) -> Result<()>,
) -> Result<()> {
    let op = app.begin(op_id);
    // Before the check, so as not to miss the notice.
    let mut events = app.store.subscribe();
    app.require_unlocked()?;
    let inner = op.cancel.child_token();
    let _stop = inner.clone().drop_guard();
    let outlet = Outlet {
        store: app.store.clone(),
        channel,
    };
    tokio::select! {
        biased;
        () = op.cancel.cancelled() => Ok(()),
        () = locked(&mut events, &app.store) => {
            Err(Error::new(ErrorCode::VaultLocked, "vault is locked"))
        }
        result = work(inner, mpsc::channel(8), outlet) => result,
    }
}

#[tauri::command]
pub async fn container_watch(
    app: App<'_>,
    source: ContainerSource,
    op_id: String,
    channel: Channel<ContainerEvent>,
) -> Result<()> {
    follow(&app, &op_id, channel, async |cancel, (tx, rx), outlet| {
        let engine = app.containers.engine(&source, &cancel).await?;
        let mut answered = false;
        let result = relay(engine.watch(tx, &cancel), rx, |event| {
            if !answered {
                answered = true;
                app.containers.answered(&source, &engine);
            }
            outlet.deliver(event)
        })
        .await;
        if let Err(e) = &result {
            app.containers.failed(&source, e);
        }
        result
    })
    .await
}

#[tauri::command]
pub async fn container_logs(
    app: App<'_>,
    source: ContainerSource,
    id: String,
    tail: u32,
    op_id: String,
    channel: Channel<Vec<ContainerLogLine>>,
) -> Result<()> {
    check_id(&id)?;
    follow(&app, &op_id, channel, async |cancel, (tx, rx), outlet| {
        let engine = app.containers.engine(&source, &cancel).await?;
        relay(engine.logs(&id, tail, tx, &cancel), rx, |lines| {
            outlet.deliver(lines)
        })
        .await
    })
    .await
}

fn needs_confirmation(action: ContainerAction, production: bool) -> bool {
    match action {
        ContainerAction::Start => false,
        ContainerAction::Stop | ContainerAction::Restart => production,
        ContainerAction::Remove { .. } => true,
    }
}

async fn is_production(store: &Store, source: &ContainerSource) -> Result<bool> {
    match &source.place {
        ContainerPlace::Host { host_id } => {
            let host: Host = store.get(host_id).await?;
            Ok(host.environment == Environment::Production)
        }
        ContainerPlace::Local | ContainerPlace::Wsl { .. } => Ok(false),
    }
}

async fn check_confirmation(
    store: &Store,
    source: &ContainerSource,
    action: ContainerAction,
    confirmed: bool,
) -> Result<()> {
    if confirmed || !needs_confirmation(action, is_production(store, source).await?) {
        return Ok(());
    }
    Err(Error::new(
        ErrorCode::ConfirmationRequired,
        "this action on containers has to be confirmed",
    ))
}

#[tauri::command]
pub async fn container_action(
    app: App<'_>,
    source: ContainerSource,
    ids: Vec<String>,
    action: ContainerAction,
    confirmed: bool,
) -> Result<Vec<ContainerOutcome>> {
    app.require_unlocked()?;
    ids.iter().try_for_each(|id| check_id(id))?;
    check_confirmation(&app.store, &source, action, confirmed).await?;
    let cancel = CancellationToken::new();
    let engine = app.containers.engine(&source, &cancel).await?;
    engine.act(&ids, action, &cancel).await
}

/// Reads something, and does not hand it over if the vault locked meanwhile.
async fn read<T>(
    app: &App<'_>,
    source: &ContainerSource,
    work: impl AsyncFnOnce(Engine, CancellationToken) -> Result<T>,
) -> Result<T> {
    app.require_unlocked()?;
    let cancel = CancellationToken::new();
    let engine = app.containers.engine(source, &cancel).await?;
    let value = work(engine, cancel).await?;
    app.require_unlocked()?;
    Ok(value)
}

#[tauri::command]
pub async fn container_inspect(
    app: App<'_>,
    source: ContainerSource,
    id: String,
) -> Result<ContainerDetail> {
    check_id(&id)?;
    read(&app, &source, async |engine, cancel| {
        engine.inspect(&id, &cancel).await
    })
    .await
}

/// Value of a variable. Only by explicit user action.
#[tauri::command]
pub async fn container_env(
    app: App<'_>,
    source: ContainerSource,
    id: String,
    name: String,
) -> Result<String> {
    check_id(&id)?;
    read(&app, &source, async |engine, cancel| {
        engine.env(&id, &name, &cancel).await
    })
    .await
}

#[tauri::command]
pub async fn container_resources(
    app: App<'_>,
    source: ContainerSource,
) -> Result<ContainerResources> {
    read(&app, &source, async |engine, cancel| {
        engine.resources(&cancel).await
    })
    .await
}

/// The interface always asks first. `ids` are the names in the case of volumes.
#[tauri::command]
pub async fn container_resource_remove(
    app: App<'_>,
    source: ContainerSource,
    kind: ContainerResourceKind,
    ids: Vec<String>,
) -> Result<Vec<ContainerOutcome>> {
    app.require_unlocked()?;
    let cancel = CancellationToken::new();
    let engine = app.containers.engine(&source, &cancel).await?;
    engine.remove_resources(kind, &ids, &cancel).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use portopus_core::Secret;

    async fn store(dir: &tempfile::TempDir) -> Store {
        let store = Store::open(&dir.path().join("test.db")).await.unwrap();
        store
            .create_vault(Secret::new("a long password"))
            .await
            .unwrap();
        store
    }

    #[tokio::test]
    async fn what_has_to_be_confirmed() {
        use ContainerAction::*;
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir).await;
        let mut hosts = Vec::new();
        for environment in [Environment::Production, Environment::Staging] {
            let host = Host {
                name: "h".into(),
                address: "example.com".into(),
                username: "u".into(),
                port: 22,
                environment,
                ..Host::default()
            };
            hosts.push(store.save(&host).await.unwrap().id);
        }
        let host = |i: usize| ContainerPlace::Host {
            host_id: hosts[i].clone(),
        };
        let distro = "d".to_owned();
        let places = [
            (host(0), true),
            (host(1), false),
            (ContainerPlace::Local, false),
            (ContainerPlace::Wsl { distro }, false),
        ];
        for (place, production) in places {
            let engine = ContainerEngine::Docker;
            let source = ContainerSource { place, engine };
            for (action, asks) in [
                (Start, false),
                (Stop, production),
                (Restart, production),
                (Remove { force: false }, true),
                (Remove { force: true }, true),
            ] {
                let check = |confirmed| check_confirmation(&store, &source, action, confirmed);
                assert!(check(true).await.is_ok());
                let code = check(false).await.err().map(|e| e.code);
                let expected = asks.then_some(ErrorCode::ConfirmationRequired);
                assert_eq!(code, expected, "{source:?} {action:?}");
            }
        }
    }

    #[tokio::test]
    async fn notices_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir).await;
        let mut events = store.subscribe();
        let wait = std::time::Duration::from_millis(50);
        let early = tokio::time::timeout(wait, locked(&mut events, &store)).await;
        assert!(early.is_err());
        store.lock();
        let wait = std::time::Duration::from_secs(5);
        tokio::time::timeout(wait, locked(&mut events, &store))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn relay_delivers_everything_and_stops_when_refused() {
        let failure = Error::new(ErrorCode::Network, "dropped");
        let (tx, rx) = mpsc::channel(8);
        let mut got = Vec::new();
        let work = async {
            for i in 0..20 {
                let _ = tx.send(i).await;
            }
            Err(failure.clone())
        };
        let result = relay(work, rx, |i| {
            got.push(i);
            true
        })
        .await;
        assert_eq!(result.unwrap_err(), failure);
        assert_eq!(got, (0..20).collect::<Vec<_>>());

        // An endless source ends when nobody receives.
        let (tx, rx) = mpsc::channel(8);
        let work = async {
            let _ = tx.send(0).await;
            std::future::pending().await
        };
        assert!(relay(work, rx, |_| false).await.is_ok());
    }
}
