//! Levantamento do que uma tarefa vai copiar.
use crate::endpoint::{Endpoint, Meta, found, is_connection};
use crate::names::{local_name, numbered};
use crate::sftp::lock;
use futures::stream::{FuturesUnordered, StreamExt};
use hostdeck_core::files::{FileEntry, FileKind, OverwritePolicy};
use hostdeck_core::{Error, ErrorCode, Result};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicU64};

/// Diferença de data aceita entre sistemas de arquivos (FAT guarda de 2 em 2 s).
pub(crate) const TIME_TOLERANCE_MS: u64 = 2_000;

#[derive(Debug, Clone)]
pub(crate) enum Status {
    Pending,
    Conflict,
    Done,
    Skipped,
    Failed(Error),
}

#[derive(Debug)]
pub(crate) struct Slot {
    pub target: String,
    pub status: Status,
    pub replace: bool,
    pub resume: bool,
    pub rename: bool,
}

#[derive(Debug)]
pub(crate) struct FileItem {
    pub source: String,
    /// Caminho relativo à origem, para exibição.
    pub label: String,
    pub size: u64,
    pub modified: Option<u64>,
    pub mode: Option<u32>,
    pub done: AtomicU64,
    pub slot: Mutex<Slot>,
}

pub(crate) const DIR_PENDING: u8 = 0;
pub(crate) const DIR_READY: u8 = 1;
pub(crate) const DIR_CREATED: u8 = 2;

#[derive(Debug)]
pub(crate) struct DirItem {
    pub target: String,
    pub depth: usize,
    pub mode: Option<u32>,
    pub modified: Option<u64>,
    pub state: AtomicU8,
}

#[derive(Debug, Default)]
pub(crate) struct Plan {
    /// Das mais rasas às mais fundas.
    pub dirs: Vec<DirItem>,
    pub files: Vec<FileItem>,
    /// Pastas que não puderam ser lidas ou criadas.
    pub dir_errors: Mutex<Vec<(String, Error)>>,
    /// Links para pasta e arquivos especiais, que não são copiados.
    pub ignored: Vec<String>,
    pub single: bool,
}

/// Item já decidido fora da fila, como na sincronização de pastas.
#[derive(Debug, Clone)]
pub(crate) struct Seed {
    pub source: FileEntry,
    pub target: String,
    pub label: String,
    pub is_dir: bool,
    pub replace: bool,
}

pub(crate) fn same_time(a: Option<u64>, b: Option<u64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.abs_diff(b) <= TIME_TOLERANCE_MS,
        _ => true,
    }
}

impl FileItem {
    fn new(source: &FileEntry, target: String, label: String) -> Self {
        Self {
            source: source.path.clone(),
            label,
            size: source.size,
            modified: source.modified,
            mode: source.mode,
            done: AtomicU64::new(0),
            slot: Mutex::new(Slot {
                target,
                status: Status::Pending,
                replace: false,
                resume: false,
                rename: false,
            }),
        }
    }

    pub fn status(&self) -> Status {
        lock(&self.slot).status.clone()
    }

    pub fn set_status(&self, status: Status) {
        lock(&self.slot).status = status;
    }

    /// Aplica a decisão sobre um destino que já existe.
    pub fn decide(&self, policy: OverwritePolicy, existing: Option<(u64, Option<u64>)>) {
        let mut slot = lock(&self.slot);
        slot.status = Status::Pending;
        match policy {
            OverwritePolicy::Ask => slot.status = Status::Conflict,
            OverwritePolicy::Overwrite => slot.replace = true,
            OverwritePolicy::Skip => slot.status = Status::Skipped,
            OverwritePolicy::Rename => slot.rename = true,
            OverwritePolicy::Resume => {
                slot.replace = true;
                slot.resume = true;
                let complete = existing.is_some_and(|(size, modified)| {
                    size == self.size && modified.is_some() && same_time(modified, self.modified)
                });
                if complete {
                    slot.status = Status::Done;
                }
            }
        }
    }
}

pub(crate) struct Scan<'a> {
    pub source: &'a Endpoint,
    pub target: &'a Endpoint,
    pub policy: OverwritePolicy,
    /// Destinos já concluídos por esta tarefa em uma execução anterior.
    pub finished: &'a HashSet<String>,
}

struct DirJob {
    source: String,
    target: String,
    label: String,
    exists: bool,
    depth: usize,
}

impl Scan<'_> {
    pub async fn run(&self, source: &str, target: &str) -> Result<Plan> {
        let root = self.source.stat(source).await?;
        match root.kind {
            FileKind::File => self.single(source, target, &root).await,
            FileKind::Dir => self.tree(source, target, &root).await,
            _ => Err(Error::new(
                ErrorCode::Unsupported,
                format!("not a regular file or folder: {source}"),
            )),
        }
    }

    fn arrange(&self, item: &FileItem, existing: Option<(u64, Option<u64>)>) {
        if self.finished.contains(&lock(&item.slot).target) {
            item.set_status(Status::Done);
        } else if existing.is_some() {
            item.decide(self.policy, existing);
        } else if self.policy == OverwritePolicy::Resume {
            lock(&item.slot).resume = true;
        }
    }

    async fn single(&self, source: &str, target: &str, meta: &Meta) -> Result<Plan> {
        let entry = FileEntry {
            name: self.source.style().file_name(source).to_owned(),
            path: source.to_owned(),
            kind: meta.kind,
            target_is_dir: false,
            size: meta.size,
            modified: meta.modified,
            mode: meta.mode,
            owner: None,
            group: None,
            hidden: false,
        };
        let item = FileItem::new(&entry, target.to_owned(), entry.name.clone());
        let existing = self.target.try_lstat(target).await?;
        self.arrange(&item, existing.map(|m| (m.size, m.modified)));
        Ok(Plan {
            files: vec![item],
            single: true,
            ..Plan::default()
        })
    }

    async fn tree(&self, source: &str, target: &str, root: &Meta) -> Result<Plan> {
        let existing = found(self.target.stat(target).await)?;
        if existing.is_some_and(|m| m.kind != FileKind::Dir) {
            return Err(Error::new(
                ErrorCode::AlreadyExists,
                format!("a file with the folder's name already exists: {target}"),
            ));
        }
        let dir_item = |job: &DirJob, mode, modified| DirItem {
            target: job.target.clone(),
            depth: job.depth,
            mode,
            modified,
            state: AtomicU8::new(if job.exists { DIR_READY } else { DIR_PENDING }),
        };
        let mut plan = Plan::default();
        let mut errors = Vec::new();
        let first = DirJob {
            source: source.to_owned(),
            target: target.to_owned(),
            label: String::new(),
            exists: existing.is_some(),
            depth: 0,
        };
        plan.dirs.push(dir_item(&first, root.mode, root.modified));
        let mut queue = vec![first];
        let mut running = FuturesUnordered::new();
        loop {
            while running.len() < 8
                && let Some(job) = queue.pop()
            {
                running.push(async move {
                    let source = self.source.list(&job.source);
                    let target = async {
                        match job.exists {
                            true => self.target.list(&job.target).await,
                            false => Ok(Vec::new()),
                        }
                    };
                    let both = futures::future::try_join(source, target).await;
                    (job, both)
                });
            }
            let Some((job, both)) = running.next().await else {
                break;
            };
            let (items, present) = match both {
                Ok(both) => both,
                Err(e) if job.depth == 0 || is_connection(&e) => return Err(e),
                Err(e) => {
                    errors.push((job.label, e));
                    continue;
                }
            };
            let style = self.target.style();
            let mut items = items;
            let mut present: HashMap<String, _> = present
                .into_iter()
                .map(|l| (self.target.key(&l.entry.name), l))
                .collect();
            if self.policy == OverwritePolicy::Resume && !present.is_empty() {
                // A data decide o que já está pronto.
                let common = items.iter_mut().map(|i| &mut i.entry);
                let common = common.filter(|e| present.contains_key(&self.target.key(&e.name)));
                self.source.exact_times(common.collect()).await?;
                let there = present.values_mut().map(|l| &mut l.entry);
                self.target.exact_times(there.collect()).await?;
            }
            let mut used = HashSet::new();
            for item in items {
                let label = match job.label.as_str() {
                    "" => item.entry.name.clone(),
                    parent => format!("{parent}/{}", item.entry.name),
                };
                let name = unique(self.target, &item.entry.name, &mut used);
                let target = style.join(&job.target, &name);
                let there = present.get(&self.target.key(&name));
                match (item.entry.kind, item.resolved()) {
                    (FileKind::Dir, _) => {
                        if there.is_some_and(|t| t.resolved() != Some(FileKind::Dir)) {
                            let e = Error::new(
                                ErrorCode::AlreadyExists,
                                format!("a file with the folder's name already exists: {target}"),
                            );
                            errors.push((label, e));
                            continue;
                        }
                        let sub = DirJob {
                            source: item.entry.path,
                            target,
                            label,
                            exists: there.is_some(),
                            depth: job.depth + 1,
                        };
                        plan.dirs
                            .push(dir_item(&sub, item.entry.mode, item.entry.modified));
                        queue.push(sub);
                    }
                    (_, Some(FileKind::File)) => {
                        let file = FileItem::new(&item.entry, target, label);
                        self.arrange(&file, there.map(|t| (t.entry.size, t.entry.modified)));
                        plan.files.push(file);
                    }
                    _ => plan.ignored.push(label),
                }
            }
        }
        drop(running);
        plan.dirs.sort_by_key(|d| d.depth);
        plan.files.sort_by(|a, b| a.label.cmp(&b.label));
        plan.ignored.sort();
        errors.sort_by(|a, b| a.0.cmp(&b.0));
        plan.dir_errors = Mutex::new(errors);
        Ok(plan)
    }
}

/// Nome no destino. Dois nomes do servidor que o disco local não distingue ("A" e "a") não podem
/// cair no mesmo arquivo.
fn unique(target: &Endpoint, name: &str, used: &mut HashSet<String>) -> String {
    let name = match target {
        Endpoint::Local => local_name(name),
        Endpoint::Remote(_) | Endpoint::Ftp(_) => name.to_owned(),
    };
    if used.insert(target.key(&name)) {
        return name;
    }
    let mut n = 2;
    loop {
        let candidate = numbered(&name, n);
        if used.insert(target.key(&candidate)) {
            return candidate;
        }
        n += 1;
    }
}

/// Plano a partir de itens já escolhidos.
pub(crate) fn from_seeds(
    target: &Endpoint,
    seeds: &[Seed],
    policy: OverwritePolicy,
    finished: &HashSet<String>,
) -> Plan {
    let style = target.style();
    let depth = |path: &str| path.chars().filter(|c| matches!(c, '/' | '\\')).count();
    let mut plan = Plan::default();
    let mut dirs: HashMap<String, DirItem> = HashMap::new();
    let bare = |path: &str| DirItem {
        target: path.to_owned(),
        depth: depth(path),
        mode: None,
        modified: None,
        state: AtomicU8::new(DIR_PENDING),
    };
    for seed in seeds {
        if seed.is_dir {
            let mut item = bare(&seed.target);
            item.mode = seed.source.mode;
            item.modified = seed.source.modified;
            dirs.insert(seed.target.clone(), item);
            continue;
        }
        if let Some(parent) = style.parent(&seed.target) {
            dirs.entry(parent.clone()).or_insert_with(|| bare(&parent));
        }
        let item = FileItem::new(&seed.source, seed.target.clone(), seed.label.clone());
        if finished.contains(&seed.target) {
            item.set_status(Status::Done);
        }
        {
            let mut slot = lock(&item.slot);
            slot.replace = seed.replace;
            slot.resume = policy == OverwritePolicy::Resume;
        }
        plan.files.push(item);
    }
    plan.dirs = dirs.into_values().collect();
    plan.dirs.sort_by_key(|d| d.depth);
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::endpoint::path_text;
    use std::fs;

    async fn scan(policy: OverwritePolicy, root: &std::path::Path) -> Plan {
        let e = Endpoint::Local;
        let scan = Scan {
            source: &e,
            target: &e,
            policy,
            finished: &HashSet::new(),
        };
        scan.run(&path_text(&root.join("o")), &path_text(&root.join("d")))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn applies_policy_only_to_existing() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("o/sub")).unwrap();
        fs::create_dir_all(dir.path().join("d")).unwrap();
        for f in ["o/a", "o/b", "o/sub/c", "d/a"] {
            fs::write(dir.path().join(f), f).unwrap();
        }
        let plan = scan(OverwritePolicy::Ask, dir.path()).await;
        let status = |plan: &Plan, label: &str| {
            let item = plan.files.iter().find(|f| f.label == label).unwrap();
            item.status()
        };
        assert!(matches!(status(&plan, "a"), Status::Conflict));
        assert!(matches!(status(&plan, "b"), Status::Pending));
        assert!(matches!(status(&plan, "sub/c"), Status::Pending));
        assert_eq!(plan.dirs.len(), 2);
        let plan = scan(OverwritePolicy::Skip, dir.path()).await;
        assert!(matches!(status(&plan, "a"), Status::Skipped));
    }

    #[test]
    fn colliding_names_get_distinct_targets() {
        let mut used = HashSet::new();
        let a = unique(&Endpoint::Local, "A.txt", &mut used);
        let b = unique(&Endpoint::Local, "a.txt", &mut used);
        assert_eq!(a, "A.txt");
        let ignores_case = cfg!(any(windows, target_os = "macos"));
        assert_eq!(b, if ignores_case { "a (2).txt" } else { "a.txt" });
    }
}
