//! Collections, folders, requests and examples.
use super::links::only_chosen;
use super::{Api, Edit};
use crate::index::{self, Node, Shelf};
use crate::secrets::{self, Owner, Settler};
use portopus_core::api::*;
use portopus_core::model::EntityKind;
use portopus_core::{Error, ErrorCode, Result};
use portopus_store::{ApiRecord, api_revision};
use std::collections::{HashMap, HashSet};

/// "Name 2", or the next number that is free.
pub(crate) fn free_name<'a>(name: &str, others: impl Iterator<Item = &'a str>) -> String {
    let used: HashSet<&str> = others.collect();
    if !used.contains(name) {
        return name.to_owned();
    }
    let base = match name.rsplit_once(' ') {
        Some((base, n)) if n.parse::<u32>().is_ok_and(|n| n > 1) => base,
        _ => name,
    };
    (2u32..)
        .map(|n| format!("{base} {n}"))
        .find(|n| !used.contains(n.as_str()))
        .unwrap_or_else(|| name.to_owned())
}

fn check_name(name: &str) -> Result<()> {
    if name.trim().is_empty() {
        return Err(Error::invalid("the name is empty").with_detail("nameEmpty"));
    }
    Ok(())
}

/// Removes the values of this computer whose variable went away.
pub(crate) fn drop_values(
    local: &mut ApiLocal,
    scope: &str,
    before: &[ApiVariable],
    after: &[ApiVariable],
) {
    if let Some(values) = local.values.get_mut(scope) {
        let has = |list: &[ApiVariable], key: &str| list.iter().any(|v| v.key == key);
        values.retain(|key, _| !has(before, key) || has(after, key));
        if values.is_empty() {
            local.values.remove(scope);
        }
    }
}

/// Copies of the items of `nodes`, with new ids. `folders` and `requests` say which became which.
#[derive(Default)]
struct Copies {
    folders: HashMap<String, String>,
    requests: HashMap<String, String>,
    save: Vec<ApiRecord>,
}

impl Copies {
    fn add(&mut self, nodes: &[Node<'_>], collection: &str) {
        for node in nodes {
            match node {
                Node::Folder(f) => {
                    self.folders.insert(f.id.clone(), portopus_core::new_id());
                }
                Node::Request(r) => {
                    self.requests.insert(r.id.clone(), portopus_core::new_id());
                }
            }
        }
        let place = |id: &Option<String>| {
            let id = id.as_ref()?;
            Some(self.folders.get(id).unwrap_or(id).clone())
        };
        let copies = nodes.iter().map(|node| match node {
            Node::Folder(f) => ApiRecord::Folder(ApiFolder {
                id: self.folders.get(&f.id).cloned().unwrap_or_default(),
                collection_id: collection.to_owned(),
                parent_id: place(&f.parent_id),
                ..(*f).clone()
            }),
            Node::Request(r) => ApiRecord::Request(ApiRequest {
                id: self.requests.get(&r.id).cloned().unwrap_or_default(),
                collection_id: collection.to_owned(),
                folder_id: place(&r.folder_id),
                ..(*r).clone()
            }),
        });
        let copies: Vec<_> = copies.collect();
        self.save.extend(copies);
    }
}

impl Api {
    pub async fn collections(&self) -> Result<Vec<ApiCollection>> {
        self.read(|index| {
            let mut out: Vec<ApiCollection> = index
                .shelves
                .values()
                .filter_map(|s| Some(s.collection.as_ref()?.as_ref().clone()))
                .collect();
            let key = |c: &ApiCollection| (c.name.to_lowercase(), c.id.clone());
            out.sort_by_cached_key(key);
            Ok(out)
        })
        .await
    }

    /// An empty id creates.
    pub async fn collection_save(&self, mut value: ApiCollection) -> Result<ApiCollection> {
        check_name(&value.name)?;
        value.link = None;
        if value.id.is_empty() {
            self.ready().await?;
            let _guard = self.0.write.lock().await;
            value.id = portopus_core::new_id();
            let mut record = ApiRecord::Collection(value);
            let mut settler = Settler::new(&self.0.store);
            settler
                .record(&mut record, None, HashSet::new(), Owner::Shared)
                .await?;
            let id = record.id().to_owned();
            self.write(portopus_store::ApiWrite {
                save: vec![record],
                secrets: settler.secrets,
                ..Default::default()
            })
            .await?;
            return self.collection(&id).await;
        }
        let mut edit = self.edit(&value.id).await?;
        let id = value.id.clone();
        if edit.linked {
            edit.local.link_group_id.clone_from(&value.group_id);
        }
        let before = edit.shelf.collection()?.variables.clone();
        drop_values(
            &mut edit.local,
            crate::vars::COLLECTION_VALUES,
            &before,
            &value.variables,
        );
        edit.save(&self.0.store, ApiRecord::Collection(value))
            .await?;
        self.commit(edit).await?;
        self.collection(&id).await
    }

    pub(crate) async fn collection(&self, id: &str) -> Result<ApiCollection> {
        self.read(|index| Ok(index.shelf(id)?.collection()?.as_ref().clone()))
            .await
    }

    /// A linked one is only unlinked: its files stay.
    pub async fn collection_delete(&self, id: &str) -> Result<()> {
        let mut edit = self.edit(id).await?;
        let shelf = edit.shelf.clone();
        if !edit.linked {
            edit.delete(&ApiRecord::Collection(shelf.collection()?.as_ref().clone()));
            for folder in shelf.folders.values() {
                edit.delete(&ApiRecord::Folder(folder.as_ref().clone()));
            }
            for request in shelf.requests.values() {
                edit.delete(&ApiRecord::Request(request.as_ref().clone()));
            }
            let examples = shelf.examples.keys().cloned();
            let examples = examples.map(|e| (EntityKind::ApiExample, e));
            edit.write.delete.extend(examples);
            edit.write.delete.push((EntityKind::ApiSpec, id.to_owned()));
        }
        let own: Vec<ApiEnvironment> = self
            .read(|index| {
                let all = index.environments.values();
                let own = all.filter(|e| e.collection_id.as_deref() == Some(id));
                Ok(own.map(|e| e.as_ref().clone()).collect())
            })
            .await?;
        for environment in own {
            edit.delete(&ApiRecord::Environment(environment));
        }
        edit.write
            .delete
            .push((EntityKind::ApiLocal, id.to_owned()));
        edit.write.purge.push(id.to_owned());
        if edit.linked {
            // The records of the files are not in the store.
            edit.linked = false;
            self.commit(edit).await?;
            self.unlink(id).await;
            return Ok(());
        }
        self.commit(edit).await?;
        self.forget_cookies(id);
        Ok(())
    }

    /// Always in the vault, also when the original is in a folder.
    pub async fn collection_duplicate(&self, id: &str) -> Result<ApiCollection> {
        let (shelf, local, environments, names, access) = self
            .read(|index| {
                let shelf = index.shelf(id)?.clone();
                let own = index
                    .environments
                    .values()
                    .filter(|e| e.collection_id.as_deref() == Some(id));
                let names: Vec<String> = index
                    .shelves
                    .values()
                    .filter_map(|s| Some(s.collection.as_ref()?.name.clone()))
                    .collect();
                Ok((
                    shelf,
                    index.local(id),
                    own.map(|e| e.as_ref().clone()).collect::<Vec<_>>(),
                    names,
                    index.access(id)?,
                ))
            })
            .await?;
        let original = shelf.collection()?.as_ref().clone();
        let original_link =
            (original.link.is_some()).then(|| local.link.clone().unwrap_or_default());
        let new_id = portopus_core::new_id();
        let collection = ApiCollection {
            id: new_id.clone(),
            name: free_name(&original.name, names.iter().map(String::as_str)),
            link: None,
            ..original
        };
        let mut copies = Copies::default();
        copies.save.push(ApiRecord::Collection(collection));
        copies.add(&shelf.walk(None), &new_id);
        for example in self.all_examples(id, &shelf).await? {
            let Some(request_id) = copies.requests.get(&example.request_id).cloned() else {
                continue;
            };
            copies.save.push(ApiRecord::Example(ApiExample {
                id: portopus_core::new_id(),
                collection_id: new_id.clone(),
                request_id,
                ..example
            }));
        }
        let mut renamed: HashMap<String, String> = HashMap::new();
        for environment in environments {
            let copy = portopus_core::new_id();
            renamed.insert(environment.id.clone(), copy.clone());
            copies.save.push(ApiRecord::Environment(ApiEnvironment {
                id: copy,
                collection_id: Some(new_id.clone()),
                ..environment
            }));
        }
        if let Some(spec) = self.0.get::<ApiSpec>(id).await? {
            let operations = spec
                .operations
                .into_iter()
                .filter_map(|(key, request)| Some((key, copies.requests.get(&request)?.clone())))
                .collect();
            copies.save.push(ApiRecord::Spec(ApiSpec {
                id: new_id.clone(),
                operations,
                ..spec
            }));
        }
        let mut settler = Settler::new(&self.0.store);
        for record in &mut copies.save {
            settler
                .record(record, None, HashSet::new(), Owner::Shared)
                .await?;
        }
        if let Some(link) = original_link {
            let (requests, others): (Vec<_>, Vec<_>) = (copies.save.into_iter())
                .partition(|record| matches!(record, ApiRecord::Request(_)));
            let requests = requests.into_iter().filter_map(|record| match record {
                ApiRecord::Request(request) => Some(request),
                _ => None,
            });
            let requests = only_chosen(requests.collect(), link.files).await?;
            copies.save = others;
            (copies.save).extend(requests.into_iter().map(ApiRecord::Request));
        }
        let mut own = ApiLocal {
            id: new_id.clone(),
            environment_id: local
                .environment_id
                .map(|e| renamed.get(&e).cloned().unwrap_or(e)),
            trusted_certs: local.trusted_certs,
            allowed_scripts: match access {
                ApiScriptAccess::Allowed => None,
                ApiScriptAccess::Ask => Some(index::ASK.into()),
                ApiScriptAccess::Refused => Some(String::new()),
            },
            ..ApiLocal::default()
        };
        let mut taken = HashSet::new();
        for (scope, values) in local.values {
            let scope = renamed.get(&scope).cloned().unwrap_or(scope);
            for (key, mut value) in values {
                let secret = value.secret_id.is_some();
                let none = HashSet::new();
                settler
                    .value(&mut value, secret, None, &none, &mut taken, Owner::Local)
                    .await?;
                own.values
                    .entry(scope.clone())
                    .or_default()
                    .insert(key, value);
            }
        }
        copies.save.push(ApiRecord::Local(own));
        let _guard = self.0.write.lock().await;
        self.write(portopus_store::ApiWrite {
            save: copies.save,
            secrets: settler.secrets,
            ..Default::default()
        })
        .await?;
        self.collection(&new_id).await
    }

    pub async fn tree(&self, collection_id: &str) -> Result<ApiTree> {
        self.read(|index| {
            index
                .shelf(collection_id)?
                .tree(index.locals.get(collection_id).map(AsRef::as_ref))
        })
        .await
    }

    pub async fn folder_save(&self, mut value: ApiFolder) -> Result<ApiFolder> {
        check_name(&value.name)?;
        let mut edit = self.edit(&value.collection_id).await?;
        let shelf = edit.shelf.clone();
        if let Some(parent) = &value.parent_id {
            shelf.folder(parent)?;
            if index::inside(&shelf, &value.id).contains(parent) && !value.id.is_empty() {
                return Err(Error::invalid("a folder cannot be inside itself"));
            }
        }
        if value.id.is_empty() {
            value.id = portopus_core::new_id();
            if value.sort == 0.0 {
                value.sort = shelf.last_sort(value.parent_id.as_deref());
            }
        } else {
            shelf.folder(&value.id)?;
        }
        let (collection, id) = (value.collection_id.clone(), value.id.clone());
        edit.save(&self.0.store, ApiRecord::Folder(value)).await?;
        self.commit(edit).await?;
        self.read(|index| {
            let folder = index.shelf(&collection)?.folder(&id)?;
            Ok(folder.as_ref().clone())
        })
        .await
    }

    pub async fn request(&self, collection_id: &str, id: &str) -> Result<ApiRequestDoc> {
        self.read(|index| {
            let request = index.shelf(collection_id)?.request(id)?.as_ref().clone();
            let local = index.locals.get(collection_id);
            Ok(ApiRequestDoc {
                revision: api_revision(&request)?,
                draft: local.and_then(|l| l.drafts.get(id)).cloned(),
                request,
            })
        })
        .await
    }

    /// `Conflict` if the request changed since `revision`; without one, overwrites, and brings back a
    /// request that was deleted meanwhile.
    pub async fn request_save(
        &self,
        mut value: ApiRequest,
        revision: Option<&str>,
    ) -> Result<ApiRequestDoc> {
        let mut edit = self.edit(&value.collection_id).await?;
        let shelf = edit.shelf.clone();
        if let Some(folder) = &value.folder_id
            && !shelf.folders.contains_key(folder)
        {
            // Deleted while the request was open: it goes to the root.
            value.folder_id = None;
        }
        if value.id.is_empty() {
            value.id = portopus_core::new_id();
            if value.sort == 0.0 {
                value.sort = shelf.last_sort(value.folder_id.as_deref());
            }
        } else if let Some(revision) = revision {
            let current = shelf.requests.get(&value.id).map(|r| api_revision(r));
            if current.transpose()?.as_deref() != Some(revision) {
                return Err(Error::new(
                    ErrorCode::Conflict,
                    "the request changed since it was read",
                ));
            }
            edit.write.expected = Some((value.id.clone(), revision.to_owned()));
        } else {
            edit.force = true;
        }
        let (collection, id) = (value.collection_id.clone(), value.id.clone());
        edit.save(&self.0.store, ApiRecord::Request(value)).await?;
        edit.drop_draft(&id);
        self.commit(edit).await?;
        self.request(&collection, &id).await
    }

    /// Unsaved edit. `None` drops it.
    pub async fn draft_set(
        &self,
        collection_id: &str,
        id: &str,
        draft: Option<ApiRequest>,
    ) -> Result<()> {
        let mut edit = self.edit(collection_id).await?;
        match draft {
            None => edit.drop_draft(id),
            Some(mut draft) => {
                draft.id = id.to_owned();
                draft.collection_id = collection_id.to_owned();
                let saved = edit.shelf.requests.get(id);
                let owned = saved.map(|r| secrets::request_secrets(r).collect());
                let old = edit.local.drafts.get(id).cloned().map(ApiRecord::Request);
                let mut record = ApiRecord::Request(draft);
                let mut settler = Settler::new(&self.0.store);
                settler
                    .record(
                        &mut record,
                        old.as_ref(),
                        owned.unwrap_or_default(),
                        Owner::Local,
                    )
                    .await?;
                edit.write.secrets.append(&mut settler.secrets);
                // One it shares with the saved request, or shared with it until now, stays.
                if let Some(saved) = edit.shelf.requests.get(id) {
                    edit.kept.extend(secrets::request_secrets(saved));
                }
                if let ApiRecord::Request(draft) = record {
                    edit.local.drafts.insert(id.to_owned(), draft);
                }
            }
        }
        if let Some(saved) = edit.shelf.requests.get(id) {
            edit.kept.extend(secrets::request_secrets(saved));
        }
        self.commit(edit).await
    }

    /// Before `before`, or at the end of the folder.
    pub async fn items_move(
        &self,
        collection_id: &str,
        items: &[ApiItemRef],
        folder_id: Option<&str>,
        before: Option<&ApiItemRef>,
    ) -> Result<()> {
        let mut edit = self.edit(collection_id).await?;
        let shelf = edit.shelf.clone();
        if let Some(folder) = folder_id {
            shelf.folder(folder)?;
        }
        let mut moved: Vec<Node<'_>> = Vec::new();
        for item in items {
            let node = match item {
                ApiItemRef::Folder(id) => {
                    if folder_id.is_some_and(|f| index::inside(&shelf, id).contains(f)) {
                        return Err(Error::invalid("a folder cannot be inside itself"));
                    }
                    Node::Folder(shelf.folder(id)?)
                }
                ApiItemRef::Request(id) => Node::Request(shelf.request(id)?),
            };
            if !moved.iter().any(|n| n.id() == node.id()) {
                moved.push(node);
            }
        }
        let children = shelf.children();
        let siblings: Vec<Node<'_>> = children
            .get(&folder_id)
            .into_iter()
            .flatten()
            .filter(|n| !moved.iter().any(|m| m.id() == n.id()))
            .copied()
            .collect();
        let at = match before {
            None => siblings.len(),
            Some(before) => siblings
                .iter()
                .position(|n| n.item() == *before)
                .unwrap_or(siblings.len()),
        };
        let previous = at.checked_sub(1).and_then(|i| siblings.get(i));
        let places = index::between(
            previous.map(Node::sort),
            siblings.get(at).map(Node::sort),
            moved.len(),
        );
        let order: Vec<(Node<'_>, f64)> = match places {
            Some(places) => moved.into_iter().zip(places).collect(),
            None => {
                // No room between the two: the folder is numbered again.
                let (left, right) = siblings.split_at(at);
                let all = left
                    .iter()
                    .copied()
                    .chain(moved)
                    .chain(right.iter().copied());
                all.zip(1u32..).map(|(n, i)| (n, i.into())).collect()
            }
        };
        let parent = folder_id.map(str::to_owned);
        for (node, sort) in order {
            let record = match node {
                Node::Folder(f) => ApiRecord::Folder(ApiFolder {
                    parent_id: parent.clone(),
                    sort,
                    ..f.clone()
                }),
                Node::Request(r) => ApiRecord::Request(ApiRequest {
                    folder_id: parent.clone(),
                    sort,
                    ..r.clone()
                }),
            };
            if edit.old(&record).as_ref() != Some(&record) {
                edit.save(&self.0.store, record).await?;
            }
        }
        self.commit(edit).await
    }

    /// Folders with what is inside them.
    pub async fn items_delete(&self, collection_id: &str, items: &[ApiItemRef]) -> Result<()> {
        let mut edit = self.edit(collection_id).await?;
        let shelf = edit.shelf.clone();
        let mut gone: HashMap<String, ApiRecord> = HashMap::new();
        for item in items {
            match item {
                ApiItemRef::Folder(id) => {
                    // Already deleted, here or on another device: nothing to do.
                    let Some(folder) = shelf.folders.get(id) else {
                        continue;
                    };
                    gone.insert(id.clone(), ApiRecord::Folder(folder.as_ref().clone()));
                    for node in shelf.walk(Some(id)) {
                        let record = match node {
                            Node::Folder(f) => ApiRecord::Folder(f.clone()),
                            Node::Request(r) => ApiRecord::Request(r.clone()),
                        };
                        gone.insert(node.id().to_owned(), record);
                    }
                }
                ApiItemRef::Request(id) => {
                    if let Some(request) = shelf.requests.get(id) {
                        gone.insert(id.clone(), ApiRecord::Request(request.as_ref().clone()));
                    }
                }
            }
        }
        for (id, record) in &gone {
            edit.delete(record);
            if record.kind() == EntityKind::ApiRequest {
                edit.drop_draft(id);
                let examples = shelf.examples_of(id).into_iter();
                let examples = examples.map(|e| (EntityKind::ApiExample, e));
                edit.write.delete.extend(examples);
            }
        }
        self.commit(edit).await
    }

    /// Next to the original.
    pub async fn item_duplicate(
        &self,
        collection_id: &str,
        item: &ApiItemRef,
    ) -> Result<ApiItemRef> {
        let mut edit = self.edit(collection_id).await?;
        let shelf = edit.shelf.clone();
        let (node, parent) = match item {
            ApiItemRef::Folder(id) => {
                let folder = shelf.folder(id)?;
                let parent = shelf.parent(folder).map(|p| p.id.clone());
                (Node::Folder(folder), parent)
            }
            ApiItemRef::Request(id) => {
                let request = shelf.request(id)?;
                let folder = request.folder_id.clone();
                let folder = folder.filter(|f| shelf.folders.contains_key(f));
                (Node::Request(request), folder)
            }
        };
        let children = shelf.children();
        let siblings = children
            .get(&parent.as_deref())
            .map(Vec::as_slice)
            .unwrap_or_default();
        let next = siblings
            .iter()
            .position(|n| n.id() == node.id())
            .and_then(|i| siblings.get(i + 1));
        let sort = index::between(Some(node.sort()), next.map(Node::sort), 1)
            .and_then(|s| s.first().copied())
            .unwrap_or(node.sort());
        let names = siblings.iter().map(|n| match n {
            Node::Folder(f) => f.name.as_str(),
            Node::Request(r) => r.name.as_str(),
        });
        let mut nodes = vec![node];
        if let Node::Folder(folder) = node {
            nodes.extend(shelf.walk(Some(&folder.id)));
        }
        let mut copies = Copies::default();
        copies.add(&nodes, collection_id);
        let created = match copies.save.first_mut() {
            Some(ApiRecord::Folder(f)) => {
                f.name = free_name(&f.name, names);
                f.sort = sort;
                f.parent_id = parent;
                ApiItemRef::Folder(f.id.clone())
            }
            Some(ApiRecord::Request(r)) => {
                r.name = free_name(&r.name, names);
                r.sort = sort;
                r.folder_id = parent;
                ApiItemRef::Request(r.id.clone())
            }
            _ => return Err(Error::not_found("item")),
        };
        for (original, copy) in &copies.requests {
            for id in shelf.examples_of(original) {
                let example = self.example(collection_id, &shelf, &id).await?;
                edit.write.save.push(ApiRecord::Example(ApiExample {
                    id: portopus_core::new_id(),
                    request_id: copy.clone(),
                    ..example
                }));
            }
        }
        for record in copies.save {
            edit.save(&self.0.store, record).await?;
        }
        self.commit(edit).await?;
        Ok(created)
    }

    pub async fn search(&self, query: &str, limit: u32) -> Result<Vec<ApiSearchHit>> {
        self.read(|index| Ok(index.search(query, limit as usize)))
            .await
    }

    /// `Shelf` only has the references.
    pub(crate) async fn example(
        &self,
        collection_id: &str,
        shelf: &Shelf,
        id: &str,
    ) -> Result<ApiExample> {
        if !shelf.examples.contains_key(id) {
            return Err(Error::not_found("example"));
        }
        if shelf.collection()?.link.is_some() {
            return self.linked_example(collection_id, id).await;
        }
        self.0.store.get(id).await
    }

    pub(crate) async fn all_examples(
        &self,
        collection_id: &str,
        shelf: &Shelf,
    ) -> Result<Vec<ApiExample>> {
        let mut out = Vec::with_capacity(shelf.examples.len());
        for id in shelf.examples.keys() {
            out.push(self.example(collection_id, shelf, id).await?);
        }
        out.sort_by(|a, b| {
            (a.request_id.cmp(&b.request_id))
                .then_with(|| a.sort.total_cmp(&b.sort))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(out)
    }

    pub async fn examples(&self, collection_id: &str, request_id: &str) -> Result<Vec<ApiExample>> {
        let shelf = self.shelf(collection_id).await?;
        let mut out = Vec::new();
        for id in shelf.examples_of(request_id) {
            out.push(self.example(collection_id, &shelf, &id).await?);
        }
        Ok(out)
    }

    pub async fn example_save(&self, mut value: ApiExample) -> Result<ApiExample> {
        check_name(&value.name)?;
        if value.body.len() > portopus_formats::MAX_EXAMPLE {
            return Err(Error::invalid("the example is too large").with_detail("tooLarge"));
        }
        let mut edit = self.edit(&value.collection_id).await?;
        edit.shelf.request(&value.request_id)?;
        // A saved answer often brings a session with it.
        for header in &mut value.headers {
            if secrets::secret_header(&header.key) {
                header.value = secrets::MASKED.into();
            }
        }
        if value.id.is_empty() {
            value.id = portopus_core::new_id();
            if value.sort == 0.0 {
                let own = edit.shelf.examples.values();
                let own = own.filter(|e| e.request_id == value.request_id);
                value.sort = own.map(|e| e.sort).fold(0.0, f64::max).floor() + 1.0;
            }
        }
        edit.write.save.push(ApiRecord::Example(value.clone()));
        self.commit(edit).await?;
        Ok(value)
    }

    pub async fn example_delete(&self, collection_id: &str, id: &str) -> Result<()> {
        let mut edit = self.edit(collection_id).await?;
        edit.write
            .delete
            .push((EntityKind::ApiExample, id.to_owned()));
        self.commit(edit).await
    }

    pub async fn scripts(&self, collection_id: &str) -> Result<Vec<ApiScriptText>> {
        self.read(|index| Ok(index.shelf(collection_id)?.scripts()))
            .await
    }

    pub async fn scripts_allow(&self, collection_id: &str, allow: bool) -> Result<()> {
        let mut edit = self.edit(collection_id).await?;
        edit.local.allowed_scripts = Some(match allow {
            false => String::new(),
            // Not the hash of what is there now without scripts, which would allow the first ones.
            true => edit.shelf.scripts_hash().unwrap_or_default(),
        })
        .filter(|hash| !allow || !hash.is_empty());
        self.commit(edit).await
    }

    pub async fn certificate_trust(
        &self,
        collection_id: &str,
        address: &str,
        fingerprint: Option<&str>,
    ) -> Result<()> {
        let mut edit = self.edit(collection_id).await?;
        let certs = &mut edit.local.trusted_certs;
        match fingerprint {
            Some(fingerprint) if fingerprint.starts_with("SHA256:") => {
                certs.insert(address.to_owned(), fingerprint.to_owned());
            }
            Some(_) => return Err(Error::invalid("invalid fingerprint")),
            None => {
                certs.remove(address);
            }
        }
        self.commit(edit).await
    }
}

impl Edit<'_> {
    /// Requests whose scripts came from outside in this change have to be allowed again.
    pub(crate) fn came_from_outside(&mut self) {
        self.local.allowed_scripts = Some(index::ASK.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_get_the_next_free_number() {
        let used = ["List", "List 2", "Item 9"];
        let name = |n: &str| free_name(n, used.iter().copied());
        assert_eq!(name("List"), "List 3");
        assert_eq!(name("List 2"), "List 3");
        assert_eq!(name("Item 9"), "Item 2");
        assert_eq!(name("New"), "New");
    }
}
