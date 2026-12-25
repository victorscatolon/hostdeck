//! Updating a collection from a newer specification, without losing what the user did.
//!
//! Three versions of each request are compared: the one the old specification gives, the one the
//! new gives and the one the user has. Only what changed between the first two is touched, and only
//! where the user still had the first.
use super::{operation_id, operation_key};
use crate::Document;
use crate::common::new_id;
use hostdeck_core::api::{
    ApiAuth, ApiBody, ApiBodyMode, ApiCollection, ApiExample, ApiFolder, ApiFormField, ApiParam,
    ApiRequest, ApiSpec, ApiSpecChange, ApiSpecChangeKind, ApiSpecChoice,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The collection as it is now.
#[derive(Debug, Clone, Copy)]
pub struct Current<'a> {
    pub collection: &'a ApiCollection,
    pub folders: &'a [ApiFolder],
    pub requests: &'a [ApiRequest],
}

/// What to save. Everything already has the id and the collection it belongs to.
#[derive(Debug, Clone, Default)]
pub struct SpecUpdate {
    pub updated: Vec<ApiRequest>,
    pub added: Vec<ApiRequest>,
    /// Ids of requests to delete.
    pub removed: Vec<String>,
    /// New ones, parents first, for the requests of `added` and those that changed tag.
    pub folders: Vec<ApiFolder>,
    /// Of the requests in `added`.
    pub examples: Vec<ApiExample>,
    /// With new variables, and the base address and authentication if the specification changed
    /// them and the user did not.
    pub collection: Option<ApiCollection>,
    /// To save in place of the old one.
    pub spec: ApiSpec,
}

struct Pair<'a> {
    kind: ApiSpecChangeKind,
    /// In the new specification, except in a removed one.
    key: String,
    old: Option<&'a ApiRequest>,
    new: Option<&'a ApiRequest>,
    current: Option<&'a ApiRequest>,
}

fn by_key(doc: &Document) -> BTreeMap<&str, &ApiRequest> {
    doc.requests
        .iter()
        .filter_map(|r| Some((operation_key(r)?, r)))
        .collect()
}

fn by_id<'a>(
    all: &BTreeMap<&'a str, &'a ApiRequest>,
    other: &BTreeMap<&'a str, &'a ApiRequest>,
) -> HashMap<&'a str, &'a str> {
    all.iter()
        .filter(|(k, _)| !other.contains_key(*k))
        .filter_map(|(k, r)| Some((operation_id(r).filter(|i| !i.is_empty())?, *k)))
        .collect()
}

/// Operations of both specifications, with the request the user has for each.
fn pairs<'a>(old: &'a Document, new: &'a Document, current: &'a [ApiRequest]) -> Vec<Pair<'a>> {
    let (before, after) = (by_key(old), by_key(new));
    let ids: HashMap<&str, &ApiRequest> = current.iter().map(|r| (r.id.as_str(), r)).collect();
    // Copies of a request keep the key: the oldest is the original.
    let mut keys: HashMap<&str, &ApiRequest> = HashMap::new();
    for r in current {
        if let Some(k) = operation_key(r) {
            let first = keys.entry(k).or_insert(r);
            if r.id < first.id {
                *first = r;
            }
        }
    }
    let known = old.spec.as_ref().map(|s| &s.operations);
    let find = |key: &str| {
        known
            .and_then(|o| ids.get(o.get(key)?.as_str()))
            .or_else(|| keys.get(key))
            .copied()
    };
    // The same operation with another path or method.
    let (gone, come) = (by_id(&before, &after), by_id(&after, &before));
    let renamed: HashMap<&str, &str> = come
        .iter()
        .filter_map(|(id, new_key)| Some((*new_key, *gone.get(id)?)))
        .collect();
    let moved: HashSet<&str> = renamed.values().copied().collect();

    let mut out = Vec::new();
    // In the order of the new document.
    for r in &new.requests {
        let Some(key) = operation_key(r) else {
            continue;
        };
        let old_key = renamed.get(key).copied().unwrap_or(key);
        let old = before.get(old_key).copied();
        let current = find(old_key).or_else(|| find(key));
        let kind = match (old, current) {
            (None, None) => ApiSpecChangeKind::Added,
            // Deleted by the user: it does not come back.
            (Some(_), None) => continue,
            (_, Some(_)) => ApiSpecChangeKind::Changed,
        };
        out.push(Pair {
            kind,
            key: key.to_owned(),
            old,
            new: Some(r),
            current,
        });
    }
    for r in &old.requests {
        let Some(key) = operation_key(r) else {
            continue;
        };
        if after.contains_key(key) || moved.contains(key) {
            continue;
        }
        if let Some(current) = find(key) {
            out.push(Pair {
                kind: ApiSpecChangeKind::Removed,
                key: key.to_owned(),
                old: Some(r),
                new: None,
                current: Some(current),
            });
        }
    }
    out
}

/// What the new specification changes. `old_spec` is the saved text read again, with its `spec`
/// replaced by the saved record, which knows the ids of the requests.
///
/// A new request put by the user in another folder is only noticed by [`apply`].
pub fn diff(
    old_spec: &Document,
    new_spec: &Document,
    current: &[ApiRequest],
) -> Vec<ApiSpecChange> {
    let mut out = Vec::new();
    let (before, after) = (places(&old_spec.folders), places(&new_spec.folders));
    for p in pairs(old_spec, new_spec, current) {
        let (mut fields, mut edited) = (Vec::new(), Vec::new());
        match (p.old, p.new, p.current) {
            (Some(old), None, Some(now)) => edited = edits(old, now),
            (old, Some(new), Some(now)) => {
                let m = merge(old.unwrap_or(now), new, now, false);
                fields = m.fields;
                // Without the old one, any difference may be the user's.
                edited = if old.is_some() {
                    m.edited
                } else {
                    fields.clone()
                };
                if old.is_some() && place_of(&before, old) != place_of(&after, p.new) {
                    fields.push("folder".into());
                }
                if fields.is_empty() {
                    continue;
                }
            }
            _ => {}
        }
        out.push(ApiSpecChange {
            operation: p.key,
            name: p
                .new
                .or(p.current)
                .map(|r| r.name.clone())
                .unwrap_or_default(),
            kind: p.kind,
            request_id: p.current.map(|r| r.id.clone()),
            fields,
            edited,
        });
    }
    out
}

/// Applies the changes chosen. What the user edited stays, unless the choice has `force`; that
/// includes a removed operation, whose request is only deleted if it has no edits.
///
/// A change that is not chosen is not offered again, because the new specification is saved.
pub fn apply(
    old_spec: &Document,
    new_spec: &Document,
    current: Current,
    choices: &[ApiSpecChoice],
) -> SpecUpdate {
    let chosen: HashMap<&str, bool> = choices
        .iter()
        .map(|c| (c.operation.as_str(), c.force))
        .collect();
    let mut out = SpecUpdate::default();
    let mut tree = Tree::new(&current);
    let (before, after) = (places(&old_spec.folders), places(&new_spec.folders));
    let mut sort = current
        .requests
        .iter()
        .map(|r| r.sort)
        .chain(current.folders.iter().map(|f| f.sort))
        .fold(0.0, f64::max);
    let mut operations = BTreeMap::new();
    for p in pairs(old_spec, new_spec, current.requests) {
        let force = chosen.get(p.key.as_str()).copied();
        if let (Some(now), true) = (p.current, p.new.is_some()) {
            operations.insert(p.key.clone(), now.id.clone());
        }
        let Some(force) = force else { continue };
        match (p.old, p.new, p.current) {
            (_, Some(new), None) => {
                sort += 1.0;
                let mut r = new.clone();
                r.id = new_id();
                r.collection_id.clone_from(&current.collection.id);
                r.folder_id = tree.folder(place_of(&after, p.new), new_spec, &mut out.folders);
                r.sort = sort;
                for e in new_spec.examples.iter().filter(|e| e.request_id == new.id) {
                    out.examples.push(ApiExample {
                        id: new_id(),
                        collection_id: r.collection_id.clone(),
                        request_id: r.id.clone(),
                        ..e.clone()
                    });
                }
                operations.insert(p.key, r.id.clone());
                out.added.push(r);
            }
            (old, Some(new), Some(now)) => {
                if old.is_none() && !force {
                    continue;
                }
                let mut r = merge(old.unwrap_or(now), new, now, force).request;
                let (was, will) = (place_of(&before, old), place_of(&after, p.new));
                if old.is_some() && was != will {
                    let here = tree.place(now.folder_id.as_deref());
                    if force || here == was {
                        r.folder_id = tree.folder(will, new_spec, &mut out.folders);
                    }
                }
                if r != *now {
                    out.updated.push(r);
                }
            }
            (Some(old), None, Some(now)) if force || edits(old, now).is_empty() => {
                out.removed.push(now.id.clone());
            }
            _ => {}
        }
    }
    out.collection = collection(old_spec, new_spec, current.collection);
    out.spec = ApiSpec {
        id: current.collection.id.clone(),
        operations,
        ..new_spec.spec.clone().unwrap_or_default()
    };
    out
}

fn collection(old: &Document, new: &Document, current: &ApiCollection) -> Option<ApiCollection> {
    let (old, new) = (old.collection.as_ref()?, new.collection.as_ref()?);
    let mut out = current.clone();
    for v in &new.variables {
        let was = old.variables.iter().find(|o| o.key == v.key);
        match out.variables.iter_mut().find(|c| c.key == v.key) {
            Some(c) if was.is_some_and(|w| w.value == c.value) => c.value = v.value.clone(),
            Some(_) => {}
            // One the user deleted does not come back.
            None if was.is_some() => {}
            None => out.variables.push(v.clone()),
        }
    }
    if old.auth != new.auth && out.auth == old.auth {
        out.auth = new.auth.clone();
    }
    (out != *current).then_some(out)
}

// Folders, compared by their names from the root.

type Places<'a> = HashMap<&'a str, Vec<&'a str>>;

fn places(folders: &[ApiFolder]) -> Places<'_> {
    let ids: HashMap<&str, &ApiFolder> = folders.iter().map(|f| (f.id.as_str(), f)).collect();
    folders
        .iter()
        .map(|f| {
            let mut path = vec![f.name.as_str()];
            let mut seen = HashSet::from([f.id.as_str()]);
            let mut at = f;
            while let Some(parent) = at.parent_id.as_deref().and_then(|p| ids.get(p)) {
                if !seen.insert(parent.id.as_str()) {
                    break;
                }
                path.push(&parent.name);
                at = parent;
            }
            path.reverse();
            (f.id.as_str(), path)
        })
        .collect()
}

fn place_of<'a>(places: &Places<'a>, request: Option<&ApiRequest>) -> Vec<&'a str> {
    request
        .and_then(|r| places.get(r.folder_id.as_deref()?))
        .cloned()
        .unwrap_or_default()
}

struct Tree<'a> {
    collection: &'a ApiCollection,
    paths: Places<'a>,
    ids: HashMap<Vec<String>, String>,
    sort: f64,
}

impl<'a> Tree<'a> {
    fn new(current: &Current<'a>) -> Self {
        let paths = places(current.folders);
        let mut ids = HashMap::new();
        for f in current.folders {
            if let Some(p) = paths.get(f.id.as_str()) {
                ids.entry(p.iter().map(|s| s.to_string()).collect())
                    .or_insert_with(|| f.id.clone());
            }
        }
        Self {
            collection: current.collection,
            paths,
            ids,
            sort: current.folders.iter().map(|f| f.sort).fold(0.0, f64::max),
        }
    }

    fn place(&self, folder: Option<&str>) -> Vec<&'a str> {
        folder
            .and_then(|f| self.paths.get(f))
            .cloned()
            .unwrap_or_default()
    }

    /// The folder with this path, created if needed.
    fn folder(
        &mut self,
        path: Vec<&str>,
        from: &Document,
        made: &mut Vec<ApiFolder>,
    ) -> Option<String> {
        let mut parent = None;
        for depth in 1..=path.len() {
            let key: Vec<String> = path[..depth].iter().map(|s| s.to_string()).collect();
            let id = match self.ids.get(&key) {
                Some(id) => id.clone(),
                None => {
                    self.sort += 1.0;
                    let name = path[depth - 1];
                    let folder = ApiFolder {
                        id: new_id(),
                        collection_id: self.collection.id.clone(),
                        parent_id: parent.clone(),
                        name: name.to_owned(),
                        description: from
                            .folders
                            .iter()
                            .find(|f| f.name == name)
                            .map(|f| f.description.clone())
                            .unwrap_or_default(),
                        sort: self.sort,
                        ..ApiFolder::default()
                    };
                    let id = folder.id.clone();
                    made.push(folder);
                    self.ids.insert(key, id.clone());
                    id
                }
            };
            parent = Some(id);
        }
        parent
    }
}

// Three-way merge of one request.

struct Merged {
    request: ApiRequest,
    fields: Vec<String>,
    edited: Vec<String>,
}

#[derive(Default)]
struct Changes {
    force: bool,
    fields: BTreeSet<String>,
    edited: BTreeSet<String>,
}

impl Changes {
    fn mark(&mut self, field: &str, edited: bool) {
        self.fields.insert(field.to_owned());
        if edited {
            self.edited.insert(field.to_owned());
        }
    }

    fn value<T: PartialEq + Clone>(&mut self, field: &str, old: &T, new: &T, now: &mut T) {
        if old == new || now == new {
            return;
        }
        let edited = now != old;
        self.mark(field, edited);
        if !edited || self.force {
            *now = new.clone();
        }
    }
}

/// A row of a table: what identifies it, and how to merge two with the same name.
trait Row: Clone + PartialEq {
    fn key(&self) -> &str;
    fn join(changes: &mut Changes, field: &str, old: &Self, new: &Self, now: &mut Self);
}
impl Row for ApiParam {
    fn key(&self) -> &str {
        &self.key
    }
    fn join(c: &mut Changes, field: &str, old: &Self, new: &Self, now: &mut Self) {
        c.value(field, &old.value, &new.value, &mut now.value);
        c.value(field, &old.enabled, &new.enabled, &mut now.enabled);
        c.value(
            field,
            &old.description,
            &new.description,
            &mut now.description,
        );
    }
}
impl Row for ApiFormField {
    fn key(&self) -> &str {
        &self.key
    }
    fn join(c: &mut Changes, field: &str, old: &Self, new: &Self, now: &mut Self) {
        c.value(field, &old.value, &new.value, &mut now.value);
        c.value(field, &old.file, &new.file, &mut now.file);
        c.value(
            field,
            &old.content_type,
            &new.content_type,
            &mut now.content_type,
        );
        c.value(field, &old.enabled, &new.enabled, &mut now.enabled);
        c.value(
            field,
            &old.description,
            &new.description,
            &mut now.description,
        );
    }
}

type RowId = (String, usize);

/// Rows by name and, as a name may repeat, by turn.
fn numbered<T: Row>(rows: &[T], fold: bool) -> Vec<(RowId, &T)> {
    let mut turns: HashMap<String, usize> = HashMap::new();
    rows.iter()
        .map(|r| {
            let key = match fold {
                true => r.key().to_ascii_lowercase(),
                false => r.key().to_owned(),
            };
            let turn = turns.entry(key.clone()).or_default();
            *turn += 1;
            ((key, *turn), r)
        })
        .collect()
}

fn rows<T: Row>(c: &mut Changes, part: &str, old: &[T], new: &[T], now: &mut Vec<T>) {
    let fold = part == "headers";
    let (old, new) = (numbered(old, fold), numbered(new, fold));
    let was: HashMap<&RowId, &T> = old.iter().map(|(k, r)| (k, *r)).collect();
    let will: HashMap<&RowId, &T> = new.iter().map(|(k, r)| (k, *r)).collect();
    let mut out: Vec<(RowId, T)> = Vec::new();
    for (id, row) in numbered(now, fold) {
        let field = format!("{part}.{}", row.key());
        let mut row = row.clone();
        match (was.get(&id), will.get(&id)) {
            (Some(o), Some(n)) => T::join(c, &field, o, n, &mut row),
            (Some(o), None) => {
                let edited = row != **o;
                c.mark(&field, edited);
                if !edited || c.force {
                    continue;
                }
            }
            (None, Some(n)) if row != **n => {
                c.mark(&field, true);
                if c.force {
                    row = (*n).clone();
                }
            }
            _ => {}
        }
        out.push((id, row));
    }
    let places: HashMap<&RowId, usize> = out.iter().enumerate().map(|(i, (k, _))| (k, i)).collect();
    // Each new row goes after the one it follows in the specification.
    let mut inserted: BTreeMap<usize, Vec<T>> = BTreeMap::new();
    let mut after = 0;
    for (id, row) in &new {
        if let Some(at) = places.get(id) {
            after = at + 1;
            continue;
        }
        let field = format!("{part}.{}", row.key());
        match was.get(id) {
            // Deleted by the user.
            Some(o) if *o == *row => continue,
            Some(_) => {
                c.mark(&field, true);
                if !c.force {
                    continue;
                }
            }
            None => c.mark(&field, false),
        }
        inserted.entry(after).or_default().push((*row).clone());
    }
    now.clear();
    let end = out.len();
    for (i, (_, row)) in out.into_iter().enumerate() {
        now.extend(inserted.remove(&i).into_iter().flatten());
        now.push(row);
    }
    now.extend(inserted.remove(&end).into_iter().flatten());
}

/// Path variables that only changed their name, by their place in the address.
fn renames(old: &str, new: &str) -> Vec<(String, String)> {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.split('/').collect(), new.split('/').collect());
    if a.len() != b.len() {
        return Vec::new();
    }
    a.iter()
        .zip(&b)
        .filter(|(a, b)| a != b)
        .filter_map(|(a, b)| {
            Some((
                a.strip_prefix(':')?.to_owned(),
                b.strip_prefix(':')?.to_owned(),
            ))
        })
        .collect()
}

fn merge(old: &ApiRequest, new: &ApiRequest, now: &ApiRequest, force: bool) -> Merged {
    let mut c = Changes {
        force,
        ..Changes::default()
    };
    let mut r = now.clone();
    c.value("name", &old.name, &new.name, &mut r.name);
    c.value(
        "description",
        &old.description,
        &new.description,
        &mut r.description,
    );
    c.value("method", &old.method, &new.method, &mut r.method);
    c.value("url", &old.url, &new.url, &mut r.url);
    let mut variables = old.path_vars.clone();
    if r.url == new.url {
        for (from, to) in renames(&old.url, &new.url) {
            for v in variables.iter_mut().chain(&mut r.path_vars) {
                if v.key == from {
                    v.key.clone_from(&to);
                }
            }
        }
    }
    rows(&mut c, "query", &old.query, &new.query, &mut r.query);
    rows(
        &mut c,
        "pathVars",
        &variables,
        &new.path_vars,
        &mut r.path_vars,
    );
    rows(
        &mut c,
        "headers",
        &old.headers,
        &new.headers,
        &mut r.headers,
    );
    body(&mut c, &old.body, &new.body, &mut r.body);
    auth(&mut c, &old.auth, &new.auth, &mut r.auth);
    if let Some(v) = new.extra.get(super::EXTRA) {
        r.extra.insert(super::EXTRA.into(), v.clone());
    }
    Merged {
        request: r,
        fields: c.fields.into_iter().collect(),
        edited: c.edited.into_iter().collect(),
    }
}

fn auth(c: &mut Changes, old: &ApiAuth, new: &ApiAuth, now: &mut ApiAuth) {
    if old.kind != new.kind || now.kind != old.kind {
        c.value("auth", old, new, now);
        return;
    }
    let keys: BTreeSet<&String> = old.params.keys().chain(new.params.keys()).collect();
    for k in keys {
        let mut value = now.params.get(k).cloned();
        c.value(
            "auth",
            &old.params.get(k).cloned(),
            &new.params.get(k).cloned(),
            &mut value,
        );
        match value {
            Some(v) => now.params.insert(k.clone(), v),
            None => now.params.remove(k),
        };
    }
    c.value("auth", &old.extra, &new.extra, &mut now.extra);
}

/// The part of the body its mode uses. The file is chosen by the user, never by the specification.
fn used(b: &ApiBody) -> ApiBody {
    let mut out = ApiBody {
        mode: b.mode,
        ..ApiBody::default()
    };
    match b.mode {
        ApiBodyMode::Raw => {
            out.raw.clone_from(&b.raw);
            out.language = b.language;
        }
        ApiBodyMode::UrlEncoded => out.url_encoded.clone_from(&b.url_encoded),
        ApiBodyMode::FormData => out.form.clone_from(&b.form),
        ApiBodyMode::Graphql => {
            out.graphql_query.clone_from(&b.graphql_query);
            out.graphql_variables.clone_from(&b.graphql_variables);
            out.graphql_operation.clone_from(&b.graphql_operation);
        }
        ApiBodyMode::None | ApiBodyMode::File => {}
    }
    out
}

fn body(c: &mut Changes, old: &ApiBody, new: &ApiBody, now: &mut ApiBody) {
    if old.mode == new.mode && now.mode == old.mode {
        match old.mode {
            ApiBodyMode::UrlEncoded => {
                return rows(
                    c,
                    "body",
                    &old.url_encoded,
                    &new.url_encoded,
                    &mut now.url_encoded,
                );
            }
            ApiBodyMode::FormData => {
                return rows(c, "body", &old.form, &new.form, &mut now.form);
            }
            _ => {}
        }
    }
    let mut value = used(now);
    let before = value.clone();
    c.value("body", &used(old), &used(new), &mut value);
    if value == before {
        return;
    }
    // The content of the other modes stays, as when the user changes the mode.
    now.mode = value.mode;
    match value.mode {
        ApiBodyMode::Raw => {
            now.raw = value.raw;
            now.language = value.language;
        }
        ApiBodyMode::UrlEncoded => now.url_encoded = value.url_encoded,
        ApiBodyMode::FormData => now.form = value.form,
        _ => {}
    }
}

/// Fields the user changed in what the specification gave.
fn edits(old: &ApiRequest, now: &ApiRequest) -> Vec<String> {
    let mut out = differences(old, now);
    if now.scripts != old.scripts {
        out.push("scripts".into());
    }
    if now.settings != old.settings {
        out.push("settings".into());
    }
    out
}

/// Fields of `now` that are not as the specification gave them, without scripts and settings.
pub(super) fn differences(given: &ApiRequest, now: &ApiRequest) -> Vec<String> {
    merge(given, now, given, false).fields
}
