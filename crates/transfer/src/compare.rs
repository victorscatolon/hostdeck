//! Folder comparison and synchronization.
use crate::endpoint::{Endpoint, Listed, found};
use crate::files::{Files, cancellable, style_of};
use crate::names::{is_own_temp, local_name, windows_name};
use crate::plan::{Seed, same_time};
use crate::queue::TransferManager;
use futures::stream::{FuturesUnordered, StreamExt};
use hostdeck_core::files::{
    FileEntry, FileKind, FileRef, FolderAction, FolderChange, SyncDirection,
};
use hostdeck_core::{Error, ErrorCode, Result};
use std::collections::{BTreeMap, HashSet};
use tokio_util::sync::CancellationToken;

/// Result of [`apply`].
#[derive(Debug, Default)]
pub struct FolderApplied {
    /// Transfers created (at most one per direction).
    pub transfers: Vec<String>,
    pub deleted: u32,
    /// Deletions that were refused or failed, with the relative path.
    pub kept: Vec<(String, Error)>,
}

struct Pair {
    source: Option<String>,
    target: Option<String>,
    source_rel: String,
    target_rel: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Dir,
    /// Link to a folder, broken link or special file: never copied or deleted.
    Ignored,
}

fn kind(item: &Listed) -> Kind {
    match (item.entry.kind, item.resolved()) {
        (FileKind::Dir, _) => Kind::Dir,
        (_, Some(FileKind::File)) => Kind::File,
        _ => Kind::Ignored,
    }
}

fn join(rel: &str, name: &str) -> String {
    if rel.is_empty() {
        name.to_owned()
    } else {
        format!("{rel}/{name}")
    }
}

fn name_for(endpoint: &Endpoint, name: &str) -> String {
    match endpoint {
        Endpoint::Local => local_name(name),
        Endpoint::Remote(_) | Endpoint::Ftp(_) => name.to_owned(),
    }
}

struct Comparer<'a> {
    source: &'a Endpoint,
    target: &'a Endpoint,
    direction: SyncDirection,
}

/// Lists what would change. Any unreadable folder aborts the comparison: treating it as empty would
/// lead to deleting its copy at the destination. Nothing is modified.
pub async fn compare(
    files: &Files,
    source: &FileRef,
    target: &FileRef,
    direction: SyncDirection,
    cancel: &CancellationToken,
) -> Result<Vec<FolderChange>> {
    cancellable(cancel, async {
        let from = files.lease(&source.side).await?;
        let to = files.lease(&target.side).await?;
        let (from, to) = (&from.endpoint, &to.endpoint);
        if source.side == target.side {
            let style = style_of(&source.side);
            // The same side: the case rule of one applies to the other.
            let (a, b) = (from.key(&source.path), from.key(&target.path));
            if style.contains(&a, &b) || style.contains(&b, &a) {
                return Err(Error::invalid("folders overlap"));
            }
        }
        let is_dir = |meta: Option<crate::endpoint::Meta>, path: &str| match meta {
            Some(m) if m.kind == FileKind::Dir => Ok(true),
            Some(_) => Err(Error::invalid(format!("not a folder: {path}"))),
            None => Ok(false),
        };
        if !is_dir(found(from.stat(&source.path).await)?, &source.path)? {
            return Err(Error::not_found(&source.path));
        }
        let has_target = is_dir(found(to.stat(&target.path).await)?, &target.path)?;
        let root = Pair {
            source: Some(source.path.clone()),
            target: has_target.then(|| target.path.clone()),
            source_rel: String::new(),
            target_rel: String::new(),
        };
        let comparer = Comparer {
            source: from,
            target: to,
            direction,
        };
        comparer.run(root).await
    })
    .await
}

impl Comparer<'_> {
    async fn run(&self, root: Pair) -> Result<Vec<FolderChange>> {
        let mut changes = Vec::new();
        let mut queue = vec![root];
        let mut running = FuturesUnordered::new();
        loop {
            while running.len() < 8
                && let Some(pair) = queue.pop()
            {
                running.push(async move {
                    let source = list(self.source, pair.source.as_deref());
                    let target = list(self.target, pair.target.as_deref());
                    let (mut source, mut target) =
                        futures::future::try_join(source, target).await?;
                    self.refine(&mut source, &mut target).await?;
                    let both = (source, target);
                    Ok::<_, Error>((pair, both))
                });
            }
            let Some(done) = running.next().await else {
                break;
            };
            let (pair, (source, target)) = done?;
            self.level(&pair, source, target, &mut changes, &mut queue);
        }
        drop(running);
        changes.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
        Ok(changes)
    }

    /// Fetches the exact date of the files where it decides something: those on both sides and
    /// those that may be deleted.
    async fn refine(&self, source: &mut [Listed], target: &mut [Listed]) -> Result<()> {
        let keys = |items: &[Listed]| -> HashSet<String> {
            items.iter().map(|i| self.key(&i.entry.name)).collect()
        };
        let (in_source, in_target) = (keys(source), keys(target));
        let deletes = self.direction == SyncDirection::MirrorDelete;
        let source = source.iter_mut().map(|i| &mut i.entry);
        let source = source.filter(|e| in_target.contains(&self.key(&e.name)));
        let target = target.iter_mut().map(|i| &mut i.entry);
        let target = target.filter(|e| deletes || in_source.contains(&self.key(&e.name)));
        futures::future::try_join(
            self.source.exact_times(source.collect()),
            self.target.exact_times(target.collect()),
        )
        .await?;
        Ok(())
    }

    /// Equal names on both sides, even if one of them has to adapt the name or ignores case.
    fn key(&self, name: &str) -> String {
        let windows = |e: &Endpoint| matches!(e, Endpoint::Local) && cfg!(windows);
        let name = if windows(self.source) || windows(self.target) {
            windows_name(name)
        } else {
            name.to_owned()
        };
        self.target.key(&self.source.key(&name))
    }

    fn level(
        &self,
        pair: &Pair,
        source: Vec<Listed>,
        target: Vec<Listed>,
        changes: &mut Vec<FolderChange>,
        queue: &mut Vec<Pair>,
    ) {
        let mut names: BTreeMap<String, (Option<Listed>, Option<Listed>)> = BTreeMap::new();
        for (items, is_source) in [(source, true), (target, false)] {
            for item in items {
                let slot = names.entry(self.key(&item.entry.name)).or_default();
                let side = if is_source { &mut slot.0 } else { &mut slot.1 };
                if side.is_some() {
                    // "A" and "a" would land on the same file on the other side.
                    let rel = if is_source {
                        &pair.source_rel
                    } else {
                        &pair.target_rel
                    };
                    changes.push(FolderChange {
                        relative_path: join(rel, &item.entry.name),
                        action: FolderAction::Conflict,
                        source: is_source.then(|| item.entry.clone()),
                        target: (!is_source).then_some(item.entry),
                    });
                } else {
                    *side = Some(item);
                }
            }
        }
        for (source, target) in names.into_values() {
            self.item(pair, source, target, changes, queue);
        }
    }

    fn item(
        &self,
        pair: &Pair,
        source: Option<Listed>,
        target: Option<Listed>,
        changes: &mut Vec<FolderChange>,
        queue: &mut Vec<Pair>,
    ) {
        let kinds = (source.as_ref().map(kind), target.as_ref().map(kind));
        if kinds.0 == Some(Kind::Ignored) || kinds.1 == Some(Kind::Ignored) {
            return;
        }
        let name =
            |own: &Option<Listed>, other: &Option<Listed>, side: &Endpoint| match (own, other) {
                (Some(own), _) => own.entry.name.clone(),
                (None, Some(other)) => name_for(side, &other.entry.name),
                (None, None) => String::new(),
            };
        let source_rel = join(&pair.source_rel, &name(&source, &target, self.source));
        let target_rel = join(&pair.target_rel, &name(&target, &source, self.target));
        let (source, target) = (source.map(|l| l.entry), target.map(|l| l.entry));
        let action = match (kinds, self.direction) {
            ((Some(Kind::Dir), Some(Kind::Dir)), _) => None,
            ((Some(Kind::File), Some(Kind::File)), direction) => match (&source, &target) {
                (Some(s), Some(t)) => file_action(s, t, direction),
                _ => None,
            },
            ((Some(_), Some(_)), _) => Some(FolderAction::Conflict),
            ((Some(_), None), _) => Some(FolderAction::CopyToTarget),
            ((None, _), SyncDirection::Mirror) => return,
            ((None, _), SyncDirection::MirrorDelete) => Some(FolderAction::DeleteInTarget),
            ((None, _), SyncDirection::Both) => Some(FolderAction::CopyToSource),
        };
        let descend = action != Some(FolderAction::Conflict)
            && (kinds.0 == Some(Kind::Dir) || kinds.1 == Some(Kind::Dir));
        if descend {
            queue.push(Pair {
                source: source.as_ref().map(|e| e.path.clone()),
                target: target.as_ref().map(|e| e.path.clone()),
                source_rel: source_rel.clone(),
                target_rel: target_rel.clone(),
            });
        }
        if let Some(action) = action {
            changes.push(FolderChange {
                relative_path: match action {
                    FolderAction::CopyToSource => source_rel,
                    _ => target_rel,
                },
                action,
                source,
                target,
            });
        }
    }
}

async fn list(endpoint: &Endpoint, dir: Option<&str>) -> Result<Vec<Listed>> {
    let Some(dir) = dir else {
        return Ok(Vec::new());
    };
    let mut items = endpoint.list(dir).await?;
    items.retain(|i| !is_own_temp(&i.entry.name));
    Ok(items)
}

fn file_action(s: &FileEntry, t: &FileEntry, direction: SyncDirection) -> Option<FolderAction> {
    let same_moment = same_time(s.modified, t.modified);
    if s.size == t.size && same_moment {
        return None;
    }
    Some(match direction {
        SyncDirection::Mirror | SyncDirection::MirrorDelete => FolderAction::CopyToTarget,
        SyncDirection::Both if same_moment => FolderAction::Conflict,
        SyncDirection::Both if s.modified > t.modified => FolderAction::CopyToTarget,
        SyncDirection::Both => FolderAction::CopyToSource,
    })
}

/// Applies the changes chosen in the preview. Deletions happen here, one by one and only if the
/// item is still the one in the preview; copies go to the queue. `Conflict` items are ignored: to
/// copy them, the UI replaces the action with the chosen one.
pub async fn apply(
    manager: &TransferManager,
    files: &Files,
    source: &FileRef,
    target: &FileRef,
    changes: &[FolderChange],
    cancel: &CancellationToken,
) -> Result<FolderApplied> {
    let mut to_target = Vec::new();
    let mut to_source = Vec::new();
    let mut deletions = Vec::new();
    // Validates everything before changing anything: the paths come back from the UI.
    for change in changes {
        match change.action {
            FolderAction::CopyToTarget => {
                to_target.push(seed(
                    change,
                    &change.source,
                    &change.target,
                    source,
                    target,
                )?);
            }
            FolderAction::CopyToSource => {
                to_source.push(seed(
                    change,
                    &change.target,
                    &change.source,
                    target,
                    source,
                )?);
            }
            FolderAction::DeleteInTarget => {
                let entry = change.target.as_ref().ok_or_else(|| missing(change))?;
                inside(target, &entry.path)?;
                deletions.push((change, entry));
            }
            FolderAction::Conflict => {}
        }
    }
    let mut applied = FolderApplied::default();
    if !deletions.is_empty() {
        // Deepest first: a folder can only go once it is empty.
        deletions.sort_by(|a, b| b.1.path.cmp(&a.1.path));
        cancellable(cancel, async {
            let from = files.endpoint(&source.side).await?;
            let to = files.endpoint(&target.side).await?;
            // A missing source (an unmounted disk, for example) would make everything look deleted.
            if from.stat(&source.path).await?.kind != FileKind::Dir {
                return Err(Error::invalid(format!("not a folder: {}", source.path)));
            }
            for (change, entry) in deletions {
                match delete_checked(&from, &to, source, change, entry).await {
                    Ok(()) => applied.deleted += 1,
                    Err(e) if crate::endpoint::is_connection(&e) => return Err(e),
                    Err(e) => applied.kept.push((change.relative_path.clone(), e)),
                }
            }
            Ok(())
        })
        .await?;
    }
    for (seeds, from, to) in [(to_target, source, target), (to_source, target, source)] {
        if !seeds.is_empty() {
            let id = manager.enqueue_seeds(from.clone(), to.clone(), seeds);
            applied.transfers.extend(id);
        }
    }
    Ok(applied)
}

fn missing(change: &FolderChange) -> Error {
    Error::invalid(format!("incomplete change: {}", change.relative_path))
}

fn inside(root: &FileRef, path: &str) -> Result<()> {
    let style = style_of(&root.side);
    if style.contains(&root.path, path) && !style.contains(path, &root.path) {
        return Ok(());
    }
    Err(Error::invalid(format!("path outside the folder: {path}")))
}

fn seed(
    change: &FolderChange,
    from: &Option<FileEntry>,
    existing: &Option<FileEntry>,
    from_root: &FileRef,
    to_root: &FileRef,
) -> Result<Seed> {
    let entry = from.clone().ok_or_else(|| missing(change))?;
    inside(from_root, &entry.path)?;
    let style = style_of(&to_root.side);
    let target = match existing {
        Some(existing) => existing.path.clone(),
        None => style.join_relative(&to_root.path, &change.relative_path),
    };
    style.check_target(&target)?;
    inside(to_root, &target)?;
    Ok(Seed {
        is_dir: entry.kind == FileKind::Dir,
        source: entry,
        target,
        label: change.relative_path.clone(),
        replace: existing.is_some(),
    })
}

async fn delete_checked(
    from: &Endpoint,
    to: &Endpoint,
    source: &FileRef,
    change: &FolderChange,
    entry: &FileEntry,
) -> Result<()> {
    let changed = |why: &str| {
        Err(Error::new(
            ErrorCode::RemoteChanged,
            format!("not deleted, {why} since the preview: {}", entry.path),
        ))
    };
    let origin = from
        .style()
        .join_relative(&source.path, &change.relative_path);
    if from.try_lstat(&origin).await?.is_some() {
        return changed("the source has it again");
    }
    let Some(own) = to.try_lstat(&entry.path).await? else {
        return changed("it was removed");
    };
    if own.kind != entry.kind {
        return changed("its type changed");
    }
    if own.kind == FileKind::Dir {
        return to.remove_dir(&entry.path).await;
    }
    let now = match own.kind {
        FileKind::Symlink => to.stat(&entry.path).await?,
        _ => own,
    };
    if now.size != entry.size || now.modified != entry.modified {
        return changed("it changed");
    }
    to.remove_file(&entry.path).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(size: u64, modified: u64) -> FileEntry {
        FileEntry {
            name: "a".into(),
            path: "/a".into(),
            kind: FileKind::File,
            target_is_dir: false,
            size,
            modified: Some(modified),
            mode: None,
            owner: None,
            group: None,
            hidden: false,
        }
    }

    #[test]
    fn file_decisions() {
        use FolderAction::*;
        use SyncDirection::*;
        let base = entry(10, 100_000);
        for (other, direction, expected) in [
            (entry(10, 102_000), Both, None),
            (entry(10, 102_001), Both, Some(CopyToSource)),
            (entry(10, 97_000), Both, Some(CopyToTarget)),
            (entry(11, 101_000), Both, Some(Conflict)),
            (entry(11, 101_000), Mirror, Some(CopyToTarget)),
            (entry(10, 200_000), MirrorDelete, Some(CopyToTarget)),
            (entry(10, 100_000), Mirror, None),
        ] {
            assert_eq!(file_action(&base, &other, direction), expected);
        }
    }
}
