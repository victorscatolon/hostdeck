//! What the interface can ask of an engine.
use crate::api::{Api, image_name, name, segment};
use crate::compose::{Step, Until, plan};
use crate::dial::Dial;
use crate::wire::{Image, ImageInspect, Network, Summary, Used, Volumes};
use crate::{logs, watch};
use futures::future::join_all;
use hyper::Method;
use portopus_core::containers::{
    ContainerAction, ContainerDetail, ContainerEvent, ContainerHealth, ContainerItem,
    ContainerLogLine, ContainerOutcome, ContainerResourceKind, ContainerResources, ContainerState,
};
use portopus_core::{Error, ErrorCode, Result};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// On top of what the container itself has to stop.
const START: Duration = Duration::from_secs(60);
const REMOVE: Duration = Duration::from_secs(120);
/// For a container that asks to be waited for without a limit.
const LONGEST_STOP: Duration = Duration::from_secs(3600);
/// A dependency that never gets healthy does not hold back the others forever.
const SETTLE: Duration = Duration::from_secs(60);

type Results = Vec<(String, Result<()>)>;

/// Cheap to clone. Connections are opened when needed and the idle ones are reused for a while.
#[derive(Clone)]
pub struct Engine {
    api: Arc<Api>,
}

/// `Ok` as soon as it is cancelled or nobody is listening.
async fn until_unheard<T>(
    sender: &mpsc::Sender<T>,
    cancel: &CancellationToken,
    work: impl Future<Output = Result<()>>,
) -> Result<()> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Ok(()),
        () = sender.closed() => Ok(()),
        r = work => r,
    }
}

impl Engine {
    pub fn new(dial: Arc<dyn Dial>) -> Self {
        Self {
            api: Arc::new(Api::new(dial)),
        }
    }

    pub(crate) fn api(&self) -> &Api {
        &self.api
    }

    /// Version of the engine.
    pub async fn version(&self, cancel: &CancellationToken) -> Result<String> {
        Ok(self.api.refresh(cancel).await?.version)
    }

    pub async fn list(&self, cancel: &CancellationToken) -> Result<Vec<ContainerItem>> {
        self.api.list(cancel).await
    }

    /// Follows the engine until it is cancelled, the receiver goes away (both `Ok`) or the
    /// connection drops (`Err`).
    pub async fn watch(
        &self,
        events: mpsc::Sender<ContainerEvent>,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let work = watch::follow(&self.api, &events, cancel);
        until_unheard(&events, cancel, work).await
    }

    /// One result per id, in the order received. Containers of one Compose project follow
    /// `depends_on`: dependencies start first and stop last.
    pub async fn act(
        &self,
        ids: &[String],
        action: ContainerAction,
        cancel: &CancellationToken,
    ) -> Result<Vec<ContainerOutcome>> {
        // One alone has no order to follow.
        let all = if ids.len() > 1 {
            self.api.containers(cancel).await?
        } else {
            Vec::new()
        };
        let projects = plan(ids, &all).into_iter();
        let done = join_all(projects.map(|steps| self.run(steps, action, cancel))).await;
        let errors: HashMap<String, Option<Error>> = done
            .into_iter()
            .flatten()
            .map(|(id, r)| (id, r.err()))
            .collect();
        outcomes(ids, errors)
    }

    async fn run(
        &self,
        mut steps: Vec<Step>,
        action: ContainerAction,
        cancel: &CancellationToken,
    ) -> Results {
        match action {
            ContainerAction::Start => self.start(&steps, cancel).await,
            ContainerAction::Restart if steps.len() > 1 => {
                // Something that uses the database must not see it go away.
                let stopped = self.stop(&steps, ContainerAction::Stop, cancel).await;
                let failed: Results = stopped.into_iter().filter(|(_, r)| r.is_err()).collect();
                for step in &mut steps {
                    let ok = |id: &String| !failed.iter().any(|(other, _)| other == id);
                    step.ids.retain(ok);
                    step.until.retain(|(id, _)| ok(id));
                }
                let mut results = self.start(&steps, cancel).await;
                results.extend(failed);
                results
            }
            _ => self.stop(&steps, action, cancel).await,
        }
    }

    async fn start(&self, steps: &[Step], cancel: &CancellationToken) -> Results {
        let mut results = Vec::new();
        for step in steps {
            results.extend(self.step(&step.ids, ContainerAction::Start, cancel).await);
            if !step.until.is_empty() {
                self.settle(&step.until, cancel).await;
            }
        }
        results
    }

    /// Backwards: what depends on others goes first.
    async fn stop(
        &self,
        steps: &[Step],
        action: ContainerAction,
        cancel: &CancellationToken,
    ) -> Results {
        let mut results = Vec::new();
        for step in steps.iter().rev() {
            results.extend(self.step(&step.ids, action, cancel).await);
        }
        results
    }

    async fn step(
        &self,
        ids: &[String],
        action: ContainerAction,
        cancel: &CancellationToken,
    ) -> Results {
        join_all(
            ids.iter()
                .map(|id| async { (id.clone(), self.act_on(id, action, cancel).await) }),
        )
        .await
    }

    async fn act_on(
        &self,
        id: &str,
        action: ContainerAction,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let path = name(id)?;
        let (method, path, limit) = match action {
            ContainerAction::Start => (Method::POST, format!("/containers/{path}/start"), START),
            ContainerAction::Stop | ContainerAction::Restart => {
                let own = self.api.inspect(id, cancel).await?.config.stop_timeout;
                let wait = u64::try_from(own.unwrap_or(10))
                    .map_or(LONGEST_STOP, Duration::from_secs)
                    .min(LONGEST_STOP);
                let verb = if action == ContainerAction::Stop {
                    "stop"
                } else {
                    "restart"
                };
                let path = format!("/containers/{path}/{verb}");
                (Method::POST, path, wait + START)
            }
            ContainerAction::Remove { force } => (
                Method::DELETE,
                format!("/containers/{path}?v=false&force={force}"),
                REMOVE,
            ),
        };
        self.api.send(method, &path, limit, true, cancel).await?;
        Ok(())
    }

    /// Waits, as Compose does, for dependencies that must be healthy or have finished.
    async fn settle(&self, until: &[(String, Until)], cancel: &CancellationToken) {
        let wait = async {
            loop {
                let Ok(list) = self.api.list(cancel).await else {
                    return;
                };
                let settled = until.iter().all(|(id, until)| {
                    list.iter().find(|c| c.id == *id).is_none_or(|c| {
                        let running = matches!(
                            c.state,
                            ContainerState::Running | ContainerState::Restarting
                        );
                        !running
                            || (*until == Until::Healthy
                                && c.health != Some(ContainerHealth::Starting))
                    })
                });
                if settled {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        };
        tokio::select! {
            () = cancel.cancelled() => {}
            _ = tokio::time::timeout(SETTLE, wait) => {}
        }
    }

    pub async fn inspect(&self, id: &str, cancel: &CancellationToken) -> Result<ContainerDetail> {
        Ok(self.api.inspect(id, cancel).await?.detail())
    }

    /// Value of one environment variable.
    pub async fn env(&self, id: &str, name: &str, cancel: &CancellationToken) -> Result<String> {
        let container = self.api.inspect(id, cancel).await?;
        container
            .env(name)
            .map(ToOwned::to_owned)
            .ok_or_else(|| Error::not_found("environment variable"))
    }

    /// Last `tail` lines and then the new ones, in batches. `Ok` when the container stops, on
    /// cancelling or when the receiver goes away.
    pub async fn logs(
        &self,
        id: &str,
        tail: u32,
        lines: mpsc::Sender<Vec<ContainerLogLine>>,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let work = logs::follow(&self.api, id, tail, &lines, cancel);
        until_unheard(&lines, cancel, work).await
    }

    pub async fn resources(&self, cancel: &CancellationToken) -> Result<ContainerResources> {
        let (containers, images, volumes, networks) = tokio::try_join!(
            self.api.containers(cancel),
            self.api.get::<Vec<Image>>("/images/json", cancel),
            self.api.get::<Volumes>("/volumes", cancel),
            self.api.get::<Vec<Network>>("/networks", cancel),
        )?;
        let used = Used::by(&containers);
        let volumes = volumes.volumes.into_iter();
        let mut resources = ContainerResources {
            images: images.into_iter().map(|i| i.item(&used)).collect(),
            volumes: volumes.map(|v| v.item(&used)).collect(),
            networks: networks.into_iter().map(|n| n.item(&used)).collect(),
        };
        // An image with several names may come once per name.
        resources.images.sort_by(|a, b| a.id.cmp(&b.id));
        resources.images.dedup_by(|again, kept| {
            let same = again.id == kept.id;
            if same {
                let new = std::mem::take(&mut again.tags).into_iter();
                let new: Vec<_> = new.filter(|t| !kept.tags.contains(t)).collect();
                kept.tags.extend(new);
            }
            same
        });
        resources
            .images
            .sort_by(|a, b| (&a.tags, &a.id).cmp(&(&b.tags, &b.id)));
        resources.volumes.sort_by(|a, b| a.name.cmp(&b.name));
        resources.networks.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(resources)
    }

    /// Never forces: something that came into use meanwhile is kept and reported.
    pub async fn remove_resources(
        &self,
        kind: ContainerResourceKind,
        ids: &[String],
        cancel: &CancellationToken,
    ) -> Result<Vec<ContainerOutcome>> {
        let mut errors = HashMap::new();
        for id in ids {
            if errors.contains_key(id) {
                continue;
            }
            // Read again for each one: removing several images takes a while.
            let containers = self.api.containers(cancel).await?;
            let result = match kind {
                ContainerResourceKind::Image => self.remove_image(id, &containers, cancel).await,
                ContainerResourceKind::Volume => self.remove_volume(id, &containers, cancel).await,
                ContainerResourceKind::Network => {
                    self.remove_network(id, &containers, cancel).await
                }
            };
            errors.insert(id.clone(), result.err());
        }
        outcomes(ids, errors)
    }

    async fn delete(&self, path: &str, cancel: &CancellationToken) -> Result<()> {
        self.api
            .send(Method::DELETE, path, REMOVE, true, cancel)
            .await?;
        Ok(())
    }

    async fn remove_volume(
        &self,
        volume: &str,
        containers: &[Summary],
        cancel: &CancellationToken,
    ) -> Result<()> {
        let path = name(volume)?;
        if Used::by(containers).volume(volume) {
            return Err(in_use());
        }
        self.delete(&format!("/volumes/{path}"), cancel).await
    }

    async fn remove_network(
        &self,
        id: &str,
        containers: &[Summary],
        cancel: &CancellationToken,
    ) -> Result<()> {
        let path = format!("/networks/{}", name(id)?);
        let network: Network = self.api.get(&path, cancel).await?;
        // Docker removes one whose containers are stopped, and they never start again.
        let network = network.item(&Used::by(containers));
        if network.built_in {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "the network comes with the engine",
            ));
        }
        if network.in_use {
            return Err(in_use());
        }
        self.delete(&path, cancel).await
    }

    /// By id, the engines refuse an image with several names unless forced, and forcing also
    /// removes one that is in use. So its names go one by one, and the last takes the image.
    async fn remove_image(
        &self,
        id: &str,
        containers: &[Summary],
        cancel: &CancellationToken,
    ) -> Result<()> {
        let path = format!("/images/{}", image_name(id)?);
        let image: ImageInspect = self.api.get(&format!("{path}/json"), cancel).await?;
        if Used::by(containers).image(&image.id) {
            return Err(in_use());
        }
        let tags = image.tags();
        if tags.len() < 2 {
            return self.delete(&path, cancel).await;
        }
        let mut removed: Vec<&str> = Vec::new();
        for tag in &tags {
            let result = match image_name(tag) {
                Ok(tag) => self.delete(&format!("/images/{tag}"), cancel).await,
                Err(e) => Err(e),
            };
            if let Err(e) = result {
                self.name_again(&path, &removed).await;
                return Err(e);
            }
            removed.push(tag);
        }
        match self.delete(&path, cancel).await {
            Err(e) if e.code != ErrorCode::NotFound => {
                self.name_again(&path, &removed).await;
                Err(e)
            }
            _ => Ok(()),
        }
    }

    /// The image stays, so it gets back the names it lost, even if it was cancelled.
    async fn name_again(&self, image: &str, tags: &[&str]) {
        for tag in tags {
            let Some((repo, tag)) = tag.rsplit_once(':') else {
                continue;
            };
            let path = format!("{image}/tag?repo={}&tag={}", segment(repo), segment(tag));
            let cancel = CancellationToken::new();
            let done = self
                .api
                .send(Method::POST, &path, START, true, &cancel)
                .await;
            if let Err(e) = done {
                tracing::warn!(code = ?e.code, "an image that was not removed lost a name");
            }
        }
    }
}

fn in_use() -> Error {
    Error::new(ErrorCode::Conflict, "a container uses it")
}

fn outcomes(
    ids: &[String],
    mut errors: HashMap<String, Option<Error>>,
) -> Result<Vec<ContainerOutcome>> {
    let cancelled = |e: &Option<Error>| e.as_ref().is_some_and(|e| e.code == ErrorCode::Cancelled);
    if errors.values().any(cancelled) {
        return Err(Error::cancelled());
    }
    for id in ids {
        // The same one twice gets the same answer.
        errors.entry(id.clone()).or_default();
    }
    Ok(ids
        .iter()
        .map(|id| ContainerOutcome {
            id: id.clone(),
            error: errors.get(id).cloned().flatten(),
        })
        .collect())
}
