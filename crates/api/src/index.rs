//! What the tree, the search and the sending read, in memory while the vault is unlocked.
use portopus_core::api::*;
use portopus_core::model::EntityKind;
use portopus_core::{Error, Result};
use portopus_store::ApiRecord;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

/// `allowed_scripts` of a collection of the vault whose scripts came from outside and wait for an
/// answer. Those of a linked folder compare the hash instead: nobody tells when they change.
pub const ASK: &str = "ask";

/// An example without its content.
#[derive(Debug, Clone, PartialEq)]
pub struct ExampleRef {
    pub request_id: String,
    pub name: String,
    pub sort: f64,
}

/// A collection and what is in it.
#[derive(Debug, Clone, Default)]
pub struct Shelf {
    /// `None` while the sync has not brought it, or if it was deleted on another device.
    pub collection: Option<Arc<ApiCollection>>,
    pub folders: HashMap<String, Arc<ApiFolder>>,
    pub requests: HashMap<String, Arc<ApiRequest>>,
    pub examples: HashMap<String, ExampleRef>,
    pub problems: Vec<ApiFileProblem>,
}

/// Folder or request, in the order of the tree.
#[derive(Debug, Clone, Copy)]
pub enum Node<'a> {
    Folder(&'a ApiFolder),
    Request(&'a ApiRequest),
}

impl Node<'_> {
    pub fn sort(&self) -> f64 {
        match self {
            Self::Folder(f) => f.sort,
            Self::Request(r) => r.sort,
        }
    }
    pub fn id(&self) -> &str {
        match self {
            Self::Folder(f) => &f.id,
            Self::Request(r) => &r.id,
        }
    }
    pub fn item(&self) -> ApiItemRef {
        match self {
            Self::Folder(f) => ApiItemRef::Folder(f.id.clone()),
            Self::Request(r) => ApiItemRef::Request(r.id.clone()),
        }
    }
    fn order(&self, other: &Self) -> Ordering {
        let folder = |n: &Self| !matches!(n, Self::Folder(_));
        self.sort()
            .total_cmp(&other.sort())
            .then_with(|| folder(self).cmp(&folder(other)))
            .then_with(|| self.id().cmp(other.id()))
    }
}

impl Shelf {
    pub fn same(&self, other: &Self) -> bool {
        let key = |p: &ApiFileProblem| (p.path.clone(), p.message.clone(), p.line);
        self.collection == other.collection
            && self.folders == other.folders
            && self.requests == other.requests
            && self.examples == other.examples
            && self
                .problems
                .iter()
                .map(key)
                .eq(other.problems.iter().map(key))
    }

    pub fn collection(&self) -> Result<&Arc<ApiCollection>> {
        self.collection
            .as_ref()
            .ok_or_else(|| Error::not_found("collection"))
    }
    pub fn folder(&self, id: &str) -> Result<&Arc<ApiFolder>> {
        self.folders
            .get(id)
            .ok_or_else(|| Error::not_found("folder"))
    }
    pub fn request(&self, id: &str) -> Result<&Arc<ApiRequest>> {
        self.requests
            .get(id)
            .ok_or_else(|| Error::not_found("request"))
    }

    /// Parent of a folder as the tree draws it. A merge can leave folders whose parent does not
    /// exist, which go to the root, or one inside the other: the smallest id of the circle goes to
    /// the root, so that every device draws the same.
    pub fn parent(&self, folder: &ApiFolder) -> Option<&Arc<ApiFolder>> {
        let parent = self.folders.get(folder.parent_id.as_deref()?)?;
        let mut at = parent;
        let mut smallest = folder.id.as_str();
        for _ in 0..self.folders.len() {
            if at.id == folder.id {
                return (smallest != folder.id).then_some(parent);
            }
            smallest = smallest.min(&at.id);
            match at.parent_id.as_deref().and_then(|p| self.folders.get(p)) {
                Some(next) => at = next,
                None => break,
            }
        }
        Some(parent)
    }

    /// From the root to `folder`, itself included. Empty if it does not exist.
    pub fn path(&self, folder: Option<&str>) -> Vec<Arc<ApiFolder>> {
        let mut out = Vec::new();
        let mut at = folder.and_then(|id| self.folders.get(id));
        while let Some(folder) = at {
            out.push(folder.clone());
            at = self.parent(folder);
        }
        out.reverse();
        out
    }

    /// "Folder / Subfolder"
    pub fn place(&self, folder: Option<&str>) -> String {
        let names: Vec<_> = self.path(folder).iter().map(|f| f.name.clone()).collect();
        names.join(" / ")
    }

    /// What is in each folder, in order. The key of the root is `None`.
    pub fn children(&self) -> HashMap<Option<&str>, Vec<Node<'_>>> {
        let mut out: HashMap<Option<&str>, Vec<Node<'_>>> = HashMap::new();
        for folder in self.folders.values() {
            let parent = self.parent(folder).map(|p| p.id.as_str());
            out.entry(parent).or_default().push(Node::Folder(folder));
        }
        for request in self.requests.values() {
            let folder = request
                .folder_id
                .as_deref()
                .filter(|id| self.folders.contains_key(*id));
            out.entry(folder).or_default().push(Node::Request(request));
        }
        for nodes in out.values_mut() {
            nodes.sort_by(Node::order);
        }
        out
    }

    /// Requests of `folder` and of what is inside it, in the order of the tree.
    pub fn walk(&self, folder: Option<&str>) -> Vec<Node<'_>> {
        let children = self.children();
        let mut out = Vec::new();
        let mut stack: Vec<Node<'_>> = Vec::new();
        let push = |stack: &mut Vec<_>, of: Option<&str>| {
            stack.extend(children.get(&of).into_iter().flatten().rev().copied());
        };
        push(&mut stack, folder);
        while let Some(node) = stack.pop() {
            out.push(node);
            if let Node::Folder(folder) = node {
                push(&mut stack, Some(&folder.id));
            }
        }
        out
    }

    pub fn examples_of(&self, request: &str) -> Vec<String> {
        let mut out: Vec<_> = self
            .examples
            .iter()
            .filter(|(_, e)| e.request_id == request)
            .collect();
        out.sort_by(|a, b| a.1.sort.total_cmp(&b.1.sort).then_with(|| a.0.cmp(b.0)));
        out.into_iter().map(|(id, _)| id.clone()).collect()
    }

    fn meta(&self, request: &ApiRequest, examples: u32, draft: bool) -> ApiRequestMeta {
        ApiRequestMeta {
            id: request.id.clone(),
            folder_id: request
                .folder_id
                .clone()
                .filter(|id| self.folders.contains_key(id)),
            name: request.name.clone(),
            sort: request.sort,
            kind: request.kind,
            method: request.method.clone(),
            url: request.url.clone(),
            examples,
            draft,
        }
    }

    pub fn tree(&self, local: Option<&ApiLocal>) -> Result<ApiTree> {
        let collection = self.collection()?;
        let mut examples: HashMap<&str, u32> = HashMap::new();
        for example in self.examples.values() {
            *examples.entry(&example.request_id).or_default() += 1;
        }
        let mut tree = ApiTree {
            folders: Vec::with_capacity(self.folders.len()),
            requests: Vec::with_capacity(self.requests.len()),
            problems: self.problems.clone(),
            scripts: self.access(collection.link.is_some(), local),
        };
        for node in self.walk(None) {
            match node {
                Node::Folder(folder) => tree.folders.push(ApiFolder {
                    parent_id: self.parent(folder).map(|p| p.id.clone()),
                    ..folder.clone()
                }),
                Node::Request(request) => tree.requests.push(self.meta(
                    request,
                    examples.get(request.id.as_str()).copied().unwrap_or(0),
                    local.is_some_and(|l| l.drafts.contains_key(&request.id)),
                )),
            }
        }
        Ok(tree)
    }

    /// Every script, in the order of the tree.
    pub fn scripts(&self) -> Vec<ApiScriptText> {
        let mut out = Vec::new();
        let mut add = |place: String, scripts: &ApiScripts| {
            for (stage, source) in [
                (ApiScriptStage::PreRequest, &scripts.pre_request),
                (ApiScriptStage::Test, &scripts.test),
            ] {
                if !source.trim().is_empty() {
                    out.push(ApiScriptText {
                        place: place.clone(),
                        stage,
                        source: source.clone(),
                    });
                }
            }
        };
        if let Some(collection) = &self.collection {
            add(String::new(), &collection.scripts);
        }
        for node in self.walk(None) {
            match node {
                Node::Folder(f) => add(self.place(Some(&f.id)), &f.scripts),
                Node::Request(r) => {
                    let place = self.place(r.folder_id.as_deref());
                    let separator = if place.is_empty() { "" } else { " / " };
                    add(format!("{place}{separator}{}", r.name), &r.scripts);
                }
            }
        }
        out
    }

    /// `None` without scripts. Renaming or moving something does not change it, nor does the order.
    pub fn scripts_hash(&self) -> Option<String> {
        let mut all: BTreeSet<[u8; 32]> = BTreeSet::new();
        let mut add = |scripts: &ApiScripts| {
            for (stage, source) in [(0u8, &scripts.pre_request), (1, &scripts.test)] {
                if !source.trim().is_empty() {
                    let mut hash = Sha256::new();
                    hash.update([stage]);
                    hash.update(source);
                    all.insert(hash.finalize().into());
                }
            }
        };
        if let Some(collection) = &self.collection {
            add(&collection.scripts);
        }
        self.folders.values().for_each(|f| add(&f.scripts));
        self.requests.values().for_each(|r| add(&r.scripts));
        if all.is_empty() {
            return None;
        }
        let mut hash = Sha256::new();
        all.iter().for_each(|h| hash.update(h));
        Some(crate::hex(&hash.finalize()))
    }

    pub fn access(&self, linked: bool, local: Option<&ApiLocal>) -> ApiScriptAccess {
        let allowed = local.and_then(|l| l.allowed_scripts.as_deref());
        let asked = match allowed {
            Some("") => ApiScriptAccess::Refused,
            Some(ASK) => ApiScriptAccess::Ask,
            None if linked => ApiScriptAccess::Ask,
            None => return ApiScriptAccess::Allowed,
            Some(_) if !linked => return ApiScriptAccess::Allowed,
            Some(hash) => match self.scripts_hash() {
                Some(now) if now != hash => return ApiScriptAccess::Ask,
                _ => return ApiScriptAccess::Allowed,
            },
        };
        let none = |s: &ApiScripts| s.pre_request.trim().is_empty() && s.test.trim().is_empty();
        let empty = self.collection.as_ref().is_none_or(|c| none(&c.scripts))
            && self.folders.values().all(|f| none(&f.scripts))
            && self.requests.values().all(|r| none(&r.scripts));
        if empty {
            ApiScriptAccess::Allowed
        } else {
            asked
        }
    }

    /// Next value of `sort` in a folder.
    pub fn last_sort(&self, folder: Option<&str>) -> f64 {
        self.children()
            .get(&folder.filter(|id| self.folders.contains_key(*id)))
            .and_then(|nodes| nodes.iter().rev().find(|n| n.sort() < 1e9))
            // Files leave room between them.
            .map_or(1.0, |n| match n.sort().floor() {
                last if last >= 1000.0 => last + 1000.0,
                last => last + 1.0,
            })
    }
}

#[derive(Debug, Default)]
pub struct Index {
    /// Shared with whoever is reading: a change copies only if someone is.
    pub shelves: HashMap<String, Arc<Shelf>>,
    pub environments: HashMap<String, Arc<ApiEnvironment>>,
    pub locals: HashMap<String, Arc<ApiLocal>>,
    /// Id of a folder, request or example to its collection.
    owners: HashMap<String, String>,
}

/// Record read from the store; `None` if it no longer exists.
pub enum Fetched {
    Collection(String, Option<ApiCollection>),
    Folder(String, Option<ApiFolder>),
    Request(String, Option<ApiRequest>),
    Example(String, Option<ApiExample>),
    Environment(String, Option<ApiEnvironment>),
    Local(String, Option<ApiLocal>),
    /// Kept only in the store.
    Spec,
}

impl From<ApiRecord> for Fetched {
    fn from(record: ApiRecord) -> Self {
        let id = record.id().to_owned();
        match record {
            ApiRecord::Collection(r) => Self::Collection(id, Some(r)),
            ApiRecord::Folder(r) => Self::Folder(id, Some(r)),
            ApiRecord::Request(r) => Self::Request(id, Some(r)),
            ApiRecord::Example(r) => Self::Example(id, Some(r)),
            ApiRecord::Environment(r) => Self::Environment(id, Some(r)),
            ApiRecord::Local(r) => Self::Local(id, Some(r)),
            ApiRecord::Spec(_) => Self::Spec,
        }
    }
}

impl Fetched {
    pub fn gone(kind: EntityKind, id: String) -> Option<Self> {
        Some(match kind {
            EntityKind::ApiCollection => Self::Collection(id, None),
            EntityKind::ApiFolder => Self::Folder(id, None),
            EntityKind::ApiRequest => Self::Request(id, None),
            EntityKind::ApiExample => Self::Example(id, None),
            EntityKind::ApiEnvironment => Self::Environment(id, None),
            EntityKind::ApiLocal => Self::Local(id, None),
            _ => return None,
        })
    }
}

#[derive(Debug, Default)]
pub struct Changes {
    pub collections: BTreeSet<String>,
    pub environments: bool,
}

impl Changes {
    pub fn into_event(self) -> Option<ApiChanged> {
        (self.environments || !self.collections.is_empty()).then(|| ApiChanged {
            collections: self.collections.into_iter().collect(),
            environments: self.environments,
        })
    }
}

/// Replaces an entry of a map and tells whether anything changed.
fn put<T: PartialEq>(map: &mut HashMap<String, T>, id: String, value: Option<T>) -> bool {
    match value {
        Some(value) if map.get(&id) == Some(&value) => false,
        Some(value) => {
            map.insert(id, value);
            true
        }
        None => map.remove(&id).is_some(),
    }
}

impl Index {
    /// A collection that exists.
    pub fn shelf(&self, id: &str) -> Result<&Arc<Shelf>> {
        self.shelves
            .get(id)
            .filter(|s| s.collection.is_some())
            .ok_or_else(|| Error::not_found("collection"))
    }
    pub fn local(&self, id: &str) -> ApiLocal {
        self.locals.get(id).map_or_else(
            || ApiLocal {
                id: id.to_owned(),
                ..ApiLocal::default()
            },
            |l| l.as_ref().clone(),
        )
    }
    pub fn access(&self, id: &str) -> Result<ApiScriptAccess> {
        let shelf = self.shelf(id)?;
        let linked = shelf.collection()?.link.is_some();
        Ok(shelf.access(linked, self.locals.get(id).map(Arc::as_ref)))
    }

    fn insert<T: PartialEq>(
        &mut self,
        id: String,
        owner: Option<String>,
        value: Option<T>,
        map: impl Fn(&mut Shelf) -> &mut HashMap<String, T>,
        changes: &mut Changes,
    ) {
        if let Some(old) = self.owners.get(&id)
            && Some(old) != owner.as_ref()
        {
            let old = old.clone();
            if let Some(shelf) = self.shelves.get_mut(&old) {
                map(Arc::make_mut(shelf)).remove(&id);
            }
            self.owners.remove(&id);
            changes.collections.insert(old);
        }
        if let (Some(owner), Some(value)) = (owner, value) {
            self.owners.insert(id.clone(), owner.clone());
            let shelf = self.shelves.entry(owner.clone()).or_default();
            if put(map(Arc::make_mut(shelf)), id, Some(value)) {
                changes.collections.insert(owner);
            }
        }
    }

    pub fn apply(&mut self, record: Fetched, changes: &mut Changes) {
        match record {
            Fetched::Collection(id, value) => {
                let shelf = self.shelves.entry(id.clone()).or_default();
                // A linked one does not come from the store.
                if shelf.collection.as_ref().is_some_and(|c| c.link.is_some()) {
                    return;
                }
                let value = value.map(Arc::new);
                if shelf.collection != value {
                    Arc::make_mut(shelf).collection = value;
                    changes.collections.insert(id);
                }
            }
            Fetched::Folder(id, value) => {
                let owner = value.as_ref().map(|v| v.collection_id.clone());
                self.insert(id, owner, value.map(Arc::new), |s| &mut s.folders, changes);
            }
            Fetched::Request(id, value) => {
                let owner = value.as_ref().map(|v| v.collection_id.clone());
                self.insert(id, owner, value.map(Arc::new), |s| &mut s.requests, changes);
            }
            Fetched::Example(id, value) => {
                let owner = value.as_ref().map(|v| v.collection_id.clone());
                let known = self.owners.contains_key(&id);
                if let Some(owner) = &owner
                    && known
                {
                    // Only its content may have changed, which is not here.
                    changes.collections.insert(owner.clone());
                }
                let value = value.map(|v| ExampleRef {
                    request_id: v.request_id,
                    name: v.name,
                    sort: v.sort,
                });
                self.insert(id, owner, value, |s| &mut s.examples, changes);
            }
            Fetched::Environment(id, value) => {
                changes.environments |= put(&mut self.environments, id, value.map(Arc::new));
            }
            Fetched::Spec => {}
            Fetched::Local(id, value) => {
                if put(&mut self.locals, id.clone(), value.map(Arc::new)) {
                    changes.collections.insert(id);
                }
            }
        }
    }

    /// Linked collections do not come from the store: they stay when it is read again.
    pub fn keep_linked(&mut self, old: Index) {
        for (id, shelf) in old.shelves {
            let linked = self.locals.get(&id).is_some_and(|l| l.link_path.is_some());
            if linked && shelf.collection.as_ref().is_some_and(|c| c.link.is_some()) {
                self.shelves.insert(id, shelf);
            }
        }
    }

    /// Whether a folder, request or example of the vault has this id.
    pub fn is_known(&self, id: &str) -> bool {
        self.owners.contains_key(id)
    }

    /// Replaces a linked collection by what its files have now.
    pub fn set_linked(&mut self, id: &str, shelf: Option<Shelf>, changes: &mut Changes) {
        changes.collections.insert(id.to_owned());
        match shelf {
            Some(shelf) => {
                self.shelves.insert(id.to_owned(), Arc::new(shelf));
            }
            None => {
                self.shelves.remove(id);
            }
        }
    }

    /// Every word has to be in the name, the address, the method or the folders.
    pub fn search(&self, query: &str, limit: usize) -> Vec<ApiSearchHit> {
        let words: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let mut found: Vec<(u8, String, &str, &ApiRequest)> = Vec::new();
        for (id, shelf) in &self.shelves {
            let Some(collection) = &shelf.collection else {
                continue;
            };
            let title = collection.name.to_lowercase();
            let mut places: HashMap<Option<&str>, String> = HashMap::new();
            for request in shelf.requests.values() {
                let name = request.name.to_lowercase();
                let own = format!("{} {name} {}", method(request), request.url).to_lowercase();
                let folder = request.folder_id.as_deref();
                let place = places
                    .entry(folder)
                    .or_insert_with(|| shelf.place(folder).to_lowercase());
                if words
                    .iter()
                    .all(|w| own.contains(w) || place.contains(w) || title.contains(w))
                {
                    let first = words.first().map(String::as_str).unwrap_or_default();
                    let rank = if name.starts_with(first) {
                        0
                    } else if words.iter().all(|w| name.contains(w)) {
                        1
                    } else if words.iter().all(|w| own.contains(w)) {
                        2
                    } else {
                        3
                    };
                    found.push((rank, name, id, request));
                }
            }
        }
        found.sort_by(|a, b| (a.0, &a.1, &a.3.id).cmp(&(b.0, &b.1, &b.3.id)));
        found.truncate(limit);
        found
            .into_iter()
            .filter_map(|(_, _, id, request)| {
                let shelf = self.shelves.get(id)?;
                let examples = shelf.examples_of(&request.id).len() as u32;
                let draft = self
                    .locals
                    .get(id)
                    .is_some_and(|l| l.drafts.contains_key(&request.id));
                Some(ApiSearchHit {
                    collection_id: id.to_owned(),
                    collection: shelf.collection.as_ref()?.name.clone(),
                    folder: shelf.place(request.folder_id.as_deref()),
                    request: shelf.meta(request, examples, draft),
                })
            })
            .collect()
    }

    /// Collections of the vault that no longer exist but still have local values here.
    pub fn abandoned(&self) -> Vec<Arc<ApiLocal>> {
        self.locals
            .values()
            .filter(|l| {
                l.link_path.is_none()
                    && self
                        .shelves
                        .get(&l.id)
                        .is_none_or(|s| s.collection.is_none())
            })
            .cloned()
            .collect()
    }
}

/// Empty is GET.
pub fn method(request: &ApiRequest) -> &str {
    match request.method.as_str() {
        "" => "GET",
        m => m,
    }
}

/// `sort` of items placed between two others. `None` if there is no room left.
pub fn between(before: Option<f64>, after: Option<f64>, count: usize) -> Option<Vec<f64>> {
    let (start, step) = match (before, after) {
        (None, None) => (0.0, 1.0),
        (Some(b), None) => (b, 1.0),
        (None, Some(a)) => (a - (count as f64 + 1.0), 1.0),
        (Some(b), Some(a)) => (b, (a - b) / (count as f64 + 1.0)),
    };
    let fits = step > 1e-6 && step.is_finite() && start.abs() < 1e9;
    fits.then(|| (1..=count).map(|i| start + step * i as f64).collect())
}

/// Folders inside `id`, itself included.
pub fn inside(shelf: &Shelf, id: &str) -> HashSet<String> {
    let mut out = HashSet::from([id.to_owned()]);
    for node in shelf.walk(Some(id)) {
        if let Node::Folder(folder) = node {
            out.insert(folder.id.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: &str, parent: Option<&str>, sort: f64) -> (String, Arc<ApiFolder>) {
        let folder = ApiFolder {
            id: id.into(),
            name: id.to_uppercase(),
            parent_id: parent.map(str::to_owned),
            sort,
            ..ApiFolder::default()
        };
        (id.into(), Arc::new(folder))
    }
    fn request(id: &str, parent: Option<&str>, sort: f64) -> (String, Arc<ApiRequest>) {
        let request = ApiRequest {
            id: id.into(),
            name: id.into(),
            url: format!("https://x/{id}"),
            folder_id: parent.map(str::to_owned),
            sort,
            ..ApiRequest::default()
        };
        (id.into(), Arc::new(request))
    }
    fn shelf(
        folders: Vec<(String, Arc<ApiFolder>)>,
        requests: Vec<(String, Arc<ApiRequest>)>,
    ) -> Shelf {
        Shelf {
            collection: Some(Arc::new(ApiCollection::default())),
            folders: folders.into_iter().collect(),
            requests: requests.into_iter().collect(),
            ..Shelf::default()
        }
    }

    #[test]
    fn the_tree_keeps_the_order_and_mixes_folders_and_requests() {
        let shelf = shelf(
            vec![folder("a", None, 2.0), folder("b", Some("a"), 1.0)],
            vec![
                request("first", None, 1.0),
                request("last", None, 3.0),
                request("in-a", Some("a"), 0.5),
                request("in-b", Some("b"), 1.0),
            ],
        );
        let ids: Vec<_> = shelf.walk(None).iter().map(|n| n.id().to_owned()).collect();
        assert_eq!(ids, ["first", "a", "in-a", "b", "in-b", "last"]);
        assert_eq!(shelf.place(Some("b")), "A / B");
        assert_eq!(shelf.last_sort(None), 4.0);
        assert_eq!(inside(&shelf, "a").len(), 2);
    }

    #[test]
    fn circles_and_orphans_are_drawn_once() {
        let shelf = shelf(
            vec![
                folder("a", Some("c"), 1.0),
                folder("b", Some("a"), 1.0),
                folder("c", Some("b"), 1.0),
                folder("below", Some("c"), 1.0),
                folder("self", Some("self"), 1.0),
                folder("lost", Some("nowhere"), 1.0),
            ],
            vec![
                request("r", Some("below"), 1.0),
                request("orphan", Some("nowhere"), 9.0),
            ],
        );
        let tree = shelf.tree(None).unwrap();
        assert_eq!(tree.folders.len(), 6);
        assert_eq!(tree.requests.len(), 2);
        let parent = |id: &str| {
            let folder = tree.folders.iter().find(|f| f.id == id).unwrap();
            folder.parent_id.clone()
        };
        assert_eq!(parent("a"), None);
        assert_eq!(parent("b").as_deref(), Some("a"));
        assert_eq!(parent("c").as_deref(), Some("b"));
        assert_eq!(parent("self"), None);
        assert_eq!(parent("lost"), None);
        assert_eq!(shelf.place(Some("below")), "A / B / C / BELOW");
        let orphan = tree.requests.iter().find(|r| r.id == "orphan").unwrap();
        assert_eq!(orphan.folder_id, None);
    }

    #[test]
    fn places_between_others_run_out() {
        assert_eq!(between(None, None, 2), Some(vec![1.0, 2.0]));
        assert_eq!(between(Some(4.0), None, 1), Some(vec![5.0]));
        assert_eq!(between(None, Some(1.0), 2), Some(vec![-1.0, 0.0]));
        assert_eq!(between(Some(1.0), Some(2.0), 1), Some(vec![1.5]));
        assert_eq!(between(Some(1.0), Some(1.0), 1), None);
    }

    #[test]
    fn permission_follows_the_content_only_in_a_linked_folder() {
        let mut shelf = shelf(vec![], vec![request("r", None, 1.0)]);
        let local = |allowed: Option<&str>| ApiLocal {
            allowed_scripts: allowed.map(str::to_owned),
            ..ApiLocal::default()
        };
        use ApiScriptAccess as A;
        assert_eq!(shelf.access(true, None), A::Allowed);
        assert_eq!(shelf.access(false, Some(&local(Some(ASK)))), A::Allowed);
        let mut edited = shelf.requests["r"].as_ref().clone();
        edited.scripts.test = "pm.test()".into();
        shelf.requests.insert("r".into(), Arc::new(edited.clone()));
        let hash = shelf.scripts_hash().unwrap();
        assert_eq!(shelf.access(true, None), A::Ask);
        assert_eq!(shelf.access(false, None), A::Allowed);
        assert_eq!(shelf.access(false, Some(&local(Some(ASK)))), A::Ask);
        assert_eq!(shelf.access(true, Some(&local(Some("")))), A::Refused);
        assert_eq!(shelf.access(true, Some(&local(Some(&hash)))), A::Allowed);
        // The same text before the request is another script.
        std::mem::swap(&mut edited.scripts.pre_request, &mut edited.scripts.test);
        shelf.requests.insert("r".into(), Arc::new(edited));
        assert_eq!(shelf.access(true, Some(&local(Some(&hash)))), A::Ask);
        assert_eq!(shelf.access(false, Some(&local(Some(&hash)))), A::Allowed);
    }
}
