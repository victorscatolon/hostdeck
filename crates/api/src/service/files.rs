//! Import, export and updating from a specification.
use super::records::free_name;
use super::{Api, Edit, blocking};
use crate::index::{self, ASK};
use crate::secrets::{self, Owner, Settler};
use crate::vars::{Resolver, Variables};
use crate::{build, disk};
use portopus_core::api::*;
use portopus_core::{Error, ErrorCode, Result};
use portopus_formats::openapi::{self, Current};
use portopus_formats::{Document, Input, MAX_FILE, OutFile, ReadOptions, WriteOptions};
use portopus_http::Body;
use portopus_store::{ApiRecord, ApiWrite};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const SAMPLE: usize = 5;
const DOWNLOAD: Duration = Duration::from_secs(60);
/// Sources in one import.
const MAX_SOURCES: usize = 200;

/// Where a document came from, as shown.
struct Read {
    id: String,
    source: String,
    document: Result<Document>,
}

fn label(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.to_string_lossy(), |n| n.to_string_lossy())
        .into_owned()
}

fn read_all(inputs: &[(String, Input)], options: &ReadOptions) -> Vec<Read> {
    let mut out = Vec::new();
    for (i, (source, input)) in inputs.iter().enumerate() {
        match portopus_formats::read(input, options) {
            Ok(documents) => out.extend(documents.into_iter().enumerate().map(|(j, d)| Read {
                id: format!("{i}.{j}"),
                source: source.clone(),
                document: Ok(d),
            })),
            Err(e) => out.push(Read {
                id: format!("{i}.0"),
                source: source.clone(),
                document: Err(e),
            }),
        }
    }
    out
}

/// Records of a document, for what is the same in all of them.
fn records(doc: &Document) -> Vec<ApiRecord> {
    let mut out = Vec::new();
    out.extend(doc.collection.iter().cloned().map(ApiRecord::Collection));
    out.extend(doc.folders.iter().cloned().map(ApiRecord::Folder));
    out.extend(doc.requests.iter().cloned().map(ApiRecord::Request));
    out.extend(doc.environments.iter().cloned().map(ApiRecord::Environment));
    out
}

fn scripts_of(doc: &Document) -> u32 {
    let count = |s: &ApiScripts| {
        u32::from(!s.pre_request.trim().is_empty()) + u32::from(!s.test.trim().is_empty())
    };
    doc.collection
        .iter()
        .map(|c| count(&c.scripts))
        .sum::<u32>()
        + doc.folders.iter().map(|f| count(&f.scripts)).sum::<u32>()
        + doc.requests.iter().map(|r| count(&r.scripts)).sum::<u32>()
}

fn preview(read: Read) -> ApiImportItem {
    let doc = match read.document {
        Ok(doc) => doc,
        Err(e) => {
            return ApiImportItem {
                id: read.id,
                name: read.source.clone(),
                source: read.source,
                error: Some(e),
                ..ApiImportItem::default()
            };
        }
    };
    let mut secret = 0u32;
    for mut record in records(&doc) {
        let slots = secrets::slots(&mut record).into_iter();
        let filled = slots.filter(|s| {
            s.secret && !s.value.value.is_empty() && !secrets::has_variable(&s.value.value)
        });
        secret += filled.count() as u32;
    }
    let variables = doc.collection.iter().map(|c| c.variables.len());
    let variables = variables
        .chain(doc.folders.iter().map(|f| f.variables.len()))
        .chain(doc.environments.iter().map(|e| e.variables.len()))
        .sum::<usize>();
    let name = match (&doc.collection, doc.environments.first()) {
        (Some(c), _) if !c.name.trim().is_empty() => c.name.clone(),
        (None, Some(e)) if !e.name.trim().is_empty() => e.name.clone(),
        _ => read.source.clone(),
    };
    ApiImportItem {
        id: read.id,
        format: doc.format,
        name,
        source: read.source,
        folders: doc.folders.len() as u32,
        requests: doc.requests.len() as u32,
        examples: doc.examples.len() as u32,
        variables: variables as u32,
        environments: doc.environments.len() as u32,
        scripts: scripts_of(&doc),
        secrets: secret,
        sample: doc
            .requests
            .iter()
            .take(SAMPLE)
            .map(|r| format!("{} {}", index::method(r), r.url))
            .collect(),
        notes: {
            let mut doc = doc;
            clear_paths(&mut doc);
            doc.notes
        },
        error: None,
    }
}

/// A file must not make the app send another one: the paths have to be chosen again.
pub(super) fn clear_paths(doc: &mut Document) {
    let mut found: Vec<(String, String)> = Vec::new();
    let names: HashMap<&str, (&str, Option<&str>)> = doc
        .folders
        .iter()
        .map(|f| (f.id.as_str(), (f.name.as_str(), f.parent_id.as_deref())))
        .collect();
    let place = |folder: Option<&str>, name: &str| {
        let mut parts = vec![name];
        let mut at = folder;
        for _ in 0..64 {
            let Some((name, parent)) = at.and_then(|id| names.get(id)) else {
                break;
            };
            parts.push(name);
            at = *parent;
        }
        parts.reverse();
        parts.join(" / ")
    };
    for request in &mut doc.requests {
        let at = place(request.folder_id.as_deref(), &request.name);
        let mut note = |detail: &str| found.push((at.clone(), detail.to_owned()));
        for field in &mut request.body.form {
            if !field.files.is_empty() {
                if field.files.iter().any(|f| !f.is_empty()) {
                    note(&field.key);
                }
                field.files.clear();
            }
        }
        if request.body.file_path.take().is_some_and(|p| !p.is_empty()) {
            note("body");
        }
        let grpc = &mut request.grpc;
        if !grpc.proto_paths.is_empty() || !grpc.include_paths.is_empty() {
            note("proto");
            grpc.proto_paths.clear();
            grpc.include_paths.clear();
        }
    }
    if let Some(collection) = &mut doc.collection {
        for cert in &mut collection.client_certs {
            let paths = [&mut cert.cert_path, &mut cert.key_path, &mut cert.pfx_path];
            if paths.into_iter().filter_map(Option::take).count() > 0 {
                found.push((String::new(), cert.host.clone()));
            }
        }
    }
    for (place, detail) in found {
        let known = |n: &ApiConversionNote| n.code == ApiNoteCode::LocalFile && n.place == place;
        if !doc.notes.iter().any(known) {
            doc.notes.push(ApiConversionNote {
                level: ApiNoteLevel::Skipped,
                code: ApiNoteCode::LocalFile,
                place,
                detail,
            });
        }
    }
}

fn no_scripts(scripts: &ApiScripts) -> bool {
    scripts.pre_request.trim().is_empty() && scripts.test.trim().is_empty()
}

/// Leaves a document ready to be added to a collection that already exists. What the imported
/// collection had for everything in it goes to a folder with its name.
fn wrap(doc: &mut Document, collection_id: &str, sort: f64) {
    let own = doc.collection.take().unwrap_or_default();
    let plain = own.variables.is_empty()
        && matches!(own.auth.kind, ApiAuthKind::Inherit | ApiAuthKind::None)
        && no_scripts(&own.scripts);
    let wrapper =
        (!plain || !doc.folders.is_empty() || doc.requests.len() > 1).then(|| ApiFolder {
            id: portopus_core::new_id(),
            collection_id: collection_id.to_owned(),
            name: own.name,
            description: own.description,
            sort,
            variables: own.variables,
            auth: own.auth,
            scripts: own.scripts,
            settings: own.settings,
            ..ApiFolder::default()
        });
    let root = wrapper.as_ref().map(|w| w.id.clone());
    for folder in &mut doc.folders {
        folder.collection_id = collection_id.to_owned();
        if folder.parent_id.is_none() {
            folder.parent_id.clone_from(&root);
        }
    }
    for request in &mut doc.requests {
        request.collection_id = collection_id.to_owned();
        if request.folder_id.is_none() {
            request.folder_id.clone_from(&root);
            if root.is_none() {
                request.sort = sort;
            }
        }
    }
    for example in &mut doc.examples {
        example.collection_id = collection_id.to_owned();
    }
    doc.folders.extend(wrapper);
}

/// The values of the file replace those with the same name.
fn merge_globals(old: Option<ApiEnvironment>, new: ApiEnvironment) -> ApiEnvironment {
    let mut out = old.unwrap_or(ApiEnvironment {
        id: GLOBALS_ID.into(),
        name: "Globals".into(),
        global: true,
        ..ApiEnvironment::default()
    });
    for variable in new.variables {
        match out.variables.iter_mut().find(|v| v.key == variable.key) {
            Some(old) => *old = variable,
            None => out.variables.push(variable),
        }
    }
    out
}

fn same_place(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Writes the files at `path`: the file itself, or a folder when there are several.
fn write_files(path: &Path, files: &[OutFile], folder: bool) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let single = !folder && files.len() == 1 && !path.is_dir();
    for file in files {
        let target = if single {
            path.to_path_buf()
        } else {
            disk::join(path, &file.path)?
        };
        if !single {
            disk::check_links(path, &target)?;
        }
        disk::write(&target, &file.data)?;
        out.push(target.to_string_lossy().into_owned());
    }
    Ok(out)
}

/// Names of the folders of a request, from the root.
fn folder_names(doc: &Document, request: &ApiRequest) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = request.folder_id.as_deref();
    while let Some(folder) = at.and_then(|id| doc.folders.iter().find(|f| f.id == id)) {
        if out.len() > doc.folders.len() {
            break;
        }
        out.push(folder.name.clone());
        at = folder.parent_id.as_deref();
    }
    out.reverse();
    out
}

/// What the specification gave before, for the changes that were not chosen: the new one becomes the
/// base of the next comparison, which has to offer them again.
fn left_out(
    old: &Document,
    changes: &[ApiSpecChange],
    choices: &[ApiSpecChoice],
) -> BTreeMap<String, ApiSpecLeft> {
    let chosen: HashSet<&str> = choices.iter().map(|c| c.operation.as_str()).collect();
    let left = |c: &&ApiSpecChange| !chosen.contains(c.operation.as_str());
    let given = |change: &ApiSpecChange| {
        let same = |r: &&ApiRequest| openapi::operation_key(r) == Some(change.operation.as_str());
        let exact = old.requests.iter().find(same);
        exact.or_else(|| {
            // With another path or method, the request of the user still has the old key.
            let spec = old.spec.as_ref()?;
            if let Some(was) = spec.left.get(&change.operation) {
                let key = openapi::operation_key(was.request.as_ref()?);
                return old
                    .requests
                    .iter()
                    .find(|r| openapi::operation_key(r) == key);
            }
            let known = &spec.operations;
            let id = change.request_id.as_ref()?;
            let key = known.iter().find(|(_, request)| *request == id)?.0;
            let mut all = old.requests.iter();
            all.find(|r| openapi::operation_key(r) == Some(key.as_str()))
        })
    };
    let entry = |change: &ApiSpecChange| {
        let request = given(change);
        let left = ApiSpecLeft {
            folder: request.map(|r| folder_names(old, r)).unwrap_or_default(),
            request: request.cloned(),
        };
        (change.operation.clone(), left)
    };
    changes.iter().filter(left).map(entry).collect()
}

/// Undoes in `doc` the changes of [`left_out`].
fn put_back(doc: &mut Document, left: &BTreeMap<String, ApiSpecLeft>) {
    doc.requests
        .retain(|r| openapi::operation_key(r).is_none_or(|key| !left.contains_key(key)));
    for was in left.values() {
        let Some(mut request) = was.request.clone() else {
            continue;
        };
        let mut parent: Option<String> = None;
        for name in &was.folder {
            let here = |f: &&ApiFolder| f.parent_id == parent && f.name == *name;
            let id = match doc.folders.iter().find(here) {
                Some(folder) => folder.id.clone(),
                None => {
                    let folder = ApiFolder {
                        id: portopus_core::new_id(),
                        parent_id: parent.clone(),
                        name: name.clone(),
                        ..ApiFolder::default()
                    };
                    let id = folder.id.clone();
                    doc.folders.push(folder);
                    id
                }
            };
            parent = Some(id);
        }
        request.folder_id = parent;
        doc.requests.push(request);
    }
}

/// Formats made of a folder with the environments inside.
fn is_folder(format: ApiFormat) -> bool {
    matches!(format, ApiFormat::Postman3 | ApiFormat::OpenCollection)
}

impl Api {
    /// Text of an address, on an explicit request of the user. Without cookies or variables.
    async fn download(&self, url: &str) -> Result<Input> {
        let url = url.trim();
        let request = portopus_http::Request {
            method: "GET".into(),
            url: url.to_owned(),
            body: Body::None,
            options: portopus_http::Options {
                timeout: Some(DOWNLOAD),
                max_body: MAX_FILE,
                ..portopus_http::Options::default()
            },
            ..portopus_http::Request::default()
        };
        let cancel = CancellationToken::new();
        let outcome = self
            .0
            .engine
            .send(request, &portopus_http::Quiet, &cancel)
            .await;
        if let Some(failure) = outcome.failure {
            return Err(failure
                .error
                .unwrap_or_else(|| Error::new(ErrorCode::Network, "the address was not read")));
        }
        let response = outcome
            .response
            .ok_or_else(|| Error::new(ErrorCode::Network, "the address did not answer"))?;
        if !(200..300).contains(&response.status) {
            let status = response.status;
            return Err(
                Error::new(ErrorCode::Network, format!("the address answered {status}"))
                    .with_detail(status.to_string()),
            );
        }
        if response.truncated {
            return Err(Error::invalid("the file is too large").with_detail("tooLarge"));
        }
        let text = portopus_http::body::decode_text(&outcome.body, &response.content_type, false);
        Ok(Input::Text {
            name: url.to_owned(),
            text: text.ok_or_else(|| Error::new(ErrorCode::Unsupported, "the file is not text"))?,
        })
    }

    async fn inputs(&self, source: &ApiImportSource) -> Result<Vec<(String, Input)>> {
        Ok(match source {
            ApiImportSource::Paths(paths) => {
                if paths.len() > MAX_SOURCES {
                    return Err(Error::invalid("too many files at once"));
                }
                paths
                    .iter()
                    .map(|p| (label(Path::new(p)), Input::Path(PathBuf::from(p))))
                    .collect()
            }
            ApiImportSource::Text(text) => {
                if text.len() as u64 > MAX_FILE {
                    return Err(Error::invalid("the text is too large").with_detail("tooLarge"));
                }
                let input = Input::Text {
                    name: String::new(),
                    text: text.clone(),
                };
                vec![(String::new(), input)]
            }
            ApiImportSource::Url(url) => vec![(url.clone(), self.download(url).await?)],
        })
    }

    async fn read_source(
        &self,
        source: &ApiImportSource,
        options: &ApiImportOptions,
    ) -> Result<Vec<Read>> {
        let inputs = self.inputs(source).await?;
        let options = ReadOptions {
            group_by_path: options.group_by_path,
            external_refs: options.external_refs,
        };
        blocking(move || Ok(read_all(&inputs, &options))).await
    }

    /// Nothing is sent, run or saved.
    pub async fn import_preview(
        &self,
        source: &ApiImportSource,
        options: &ApiImportOptions,
    ) -> Result<ApiImportPreview> {
        self.ready().await?;
        let read = self.read_source(source, options).await?;
        blocking(move || {
            Ok(ApiImportPreview {
                items: read.into_iter().map(preview).collect(),
            })
        })
        .await
    }

    /// Imports the items of the preview with these ids, all in one transaction.
    pub async fn import(
        &self,
        source: &ApiImportSource,
        options: &ApiImportOptions,
        ids: &[String],
    ) -> Result<ApiImportSummary> {
        self.ready().await?;
        let read = self.read_source(source, options).await?;
        let mut documents = Vec::new();
        for item in read {
            if ids.contains(&item.id) {
                let mut document = item.document?;
                clear_paths(&mut document);
                documents.push((item.source, document));
            }
        }
        if documents.is_empty() {
            return Err(Error::invalid("nothing was chosen to import"));
        }
        match &options.collection_id {
            Some(id) => self.import_into(id, documents).await,
            None => self.import_new(documents, options).await,
        }
    }

    async fn import_new(
        &self,
        documents: Vec<(String, Document)>,
        options: &ApiImportOptions,
    ) -> Result<ApiImportSummary> {
        let _guard = self.0.write.lock().await;
        let (mut names, globals) = self
            .read(|index| {
                let all = index.shelves.values();
                let names: Vec<String> = all
                    .filter_map(|s| Some(s.collection.as_ref()?.name.clone()))
                    .collect();
                let globals = index.environments.get(GLOBALS_ID);
                Ok((names, globals.map(|g| g.as_ref().clone())))
            })
            .await?;
        let mut out = ApiImportSummary::default();
        let mut save = Vec::new();
        let mut merged = globals.clone();
        let mut touched_globals = false;
        for (source, mut doc) in documents {
            let scripts = scripts_of(&doc) > 0;
            let mut collection_id = None;
            if let Some(mut collection) = doc.collection.take() {
                if collection.name.trim().is_empty() {
                    collection.name = if source.is_empty() {
                        "API".into()
                    } else {
                        source.clone()
                    };
                }
                let name = free_name(&collection.name, names.iter().map(String::as_str));
                if name != collection.name {
                    doc.notes.push(ApiConversionNote {
                        level: ApiNoteLevel::Info,
                        code: ApiNoteCode::Renamed,
                        place: collection.name.clone(),
                        detail: name.clone(),
                    });
                }
                names.push(name.clone());
                collection.name = name;
                collection.group_id.clone_from(&options.group_id);
                collection.host_id.clone_from(&options.host_id);
                collection.link = None;
                let id = collection.id.clone();
                if scripts {
                    save.push(ApiRecord::Local(ApiLocal {
                        id: id.clone(),
                        allowed_scripts: Some(ASK.into()),
                        ..ApiLocal::default()
                    }));
                }
                out.collection_ids.push(id.clone());
                save.push(ApiRecord::Collection(collection));
                collection_id = Some(id);
            }
            out.requests += doc.requests.len() as u32;
            save.extend(doc.folders.into_iter().map(ApiRecord::Folder));
            save.extend(doc.requests.into_iter().map(ApiRecord::Request));
            save.extend(doc.examples.into_iter().map(ApiRecord::Example));
            if let (Some(spec), Some(id)) = (doc.spec, &collection_id) {
                save.push(ApiRecord::Spec(ApiSpec {
                    id: id.clone(),
                    ..spec
                }));
            }
            for environment in doc.environments {
                if environment.global {
                    merged = Some(merge_globals(merged, environment));
                    touched_globals = true;
                    continue;
                }
                out.environment_ids.push(environment.id.clone());
                save.push(ApiRecord::Environment(ApiEnvironment {
                    collection_id: collection_id.clone(),
                    ..environment
                }));
            }
            out.notes.append(&mut doc.notes);
        }
        let old_globals = globals.map(ApiRecord::Environment);
        if let Some(merged) = merged.filter(|_| touched_globals) {
            out.environment_ids.push(GLOBALS_ID.to_owned());
            save.push(ApiRecord::Environment(merged));
        }
        let mut settler = Settler::new(&self.0.store);
        let mut write = ApiWrite::default();
        for mut record in save {
            let old = old_globals.as_ref().filter(|o| o.id() == record.id());
            settler
                .record(&mut record, old, HashSet::new(), Owner::Shared)
                .await?;
            if let Some(old) = old {
                let kept = secrets::used(&record);
                write
                    .forget
                    .extend(secrets::used(old).difference(&kept).cloned());
            }
            write.save.push(record);
        }
        write.secrets = settler.secrets;
        self.write(write).await?;
        Ok(out)
    }

    async fn import_into(
        &self,
        id: &str,
        documents: Vec<(String, Document)>,
    ) -> Result<ApiImportSummary> {
        let mut out = ApiImportSummary::default();
        let mut edit = self.edit(id).await?;
        let mut sort = edit.shelf.last_sort(None);
        let mut environments = Vec::new();
        for (source, mut doc) in documents {
            let had_scripts = scripts_of(&doc) > 0;
            if let Some(collection) = &mut doc.collection
                && collection.name.trim().is_empty()
            {
                collection.name = source;
            }
            environments.append(&mut doc.environments);
            out.notes.append(&mut doc.notes);
            if doc.requests.is_empty() && doc.folders.is_empty() {
                continue;
            }
            wrap(&mut doc, id, sort);
            sort += 1.0;
            if had_scripts {
                edit.came_from_outside();
            }
            out.requests += doc.requests.len() as u32;
            for folder in doc.folders {
                edit.save(&self.0.store, ApiRecord::Folder(folder)).await?;
            }
            for request in doc.requests {
                edit.save(&self.0.store, ApiRecord::Request(request))
                    .await?;
            }
            let examples = doc.examples.into_iter().map(ApiRecord::Example);
            edit.write.save.extend(examples);
        }
        if out.requests > 0 {
            out.collection_ids.push(id.to_owned());
        }
        let globals = self
            .read(|index| Ok(index.environments.get(GLOBALS_ID).cloned()))
            .await?;
        let mut global: Option<ApiEnvironment> = globals.map(|g| g.as_ref().clone());
        let old = global.clone().map(ApiRecord::Environment);
        let mut touched = false;
        let mut settler = Settler::new(&self.0.store);
        for environment in environments {
            if environment.global {
                global = Some(merge_globals(global, environment));
                touched = true;
                continue;
            }
            out.environment_ids.push(environment.id.clone());
            let mut record = ApiRecord::Environment(ApiEnvironment {
                collection_id: Some(id.to_owned()),
                ..environment
            });
            settler
                .record(&mut record, None, HashSet::new(), Owner::Shared)
                .await?;
            edit.write.save.push(record);
        }
        if let Some(global) = global.filter(|_| touched) {
            let mut record = ApiRecord::Environment(global);
            settler
                .record(&mut record, old.as_ref(), HashSet::new(), Owner::Shared)
                .await?;
            edit.dropped.extend(old.iter().flat_map(secrets::used));
            edit.kept.extend(secrets::used(&record));
            edit.write.save.push(record);
            out.environment_ids.push(GLOBALS_ID.to_owned());
        }
        edit.write.secrets.append(&mut settler.secrets);
        self.commit(edit).await?;
        Ok(out)
    }

    /// Puts the values of the secrets in the text, for an export that asks for them.
    async fn fill_secrets(&self, record: &mut ApiRecord) -> Result<()> {
        let none = Variables::default();
        for slot in secrets::slots(record) {
            if slot.value.secret_id.is_some() || slot.value.credential.is_some() {
                let mut resolver = Resolver::new(&self.0.store, &none, true);
                let text = resolver.value(slot.value, true).await?;
                *slot.value = ApiValue::plain(build::expose(&text));
            }
        }
        Ok(())
    }

    /// The whole collection, for the writers of files. Without `secrets` the values stay behind.
    pub(crate) async fn document(
        &self,
        collection_id: &str,
        environments: &[String],
        examples: bool,
        secrets: bool,
    ) -> Result<Document> {
        let shelf = self.shelf(collection_id).await?;
        let mut doc = Document {
            collection: Some(shelf.collection()?.as_ref().clone()),
            ..Document::default()
        };
        for node in shelf.walk(None) {
            match node {
                index::Node::Folder(f) => doc.folders.push(ApiFolder {
                    parent_id: shelf.parent(f).map(|p| p.id.clone()),
                    ..f.clone()
                }),
                index::Node::Request(r) => doc.requests.push(ApiRequest {
                    folder_id: r
                        .folder_id
                        .clone()
                        .filter(|id| shelf.folders.contains_key(id)),
                    ..r.clone()
                }),
            }
        }
        if examples {
            doc.examples = self.all_examples(collection_id, &shelf).await?;
        }
        for id in environments {
            doc.environments.push(self.environment(id).await?);
        }
        doc.spec = self.0.get::<ApiSpec>(collection_id).await?;
        if secrets {
            macro_rules! fill {
                ($list:expr, $variant:ident) => {
                    for item in $list {
                        let mut record = ApiRecord::$variant(item.clone());
                        self.fill_secrets(&mut record).await?;
                        if let ApiRecord::$variant(filled) = record {
                            *item = filled;
                        }
                    }
                };
            }
            fill!(&mut doc.collection, Collection);
            fill!(&mut doc.folders, Folder);
            fill!(&mut doc.requests, Request);
            fill!(&mut doc.environments, Environment);
        }
        Ok(doc)
    }

    pub async fn export(
        &self,
        collection_id: &str,
        path: &Path,
        options: &ApiExportOptions,
    ) -> Result<ApiExportSummary> {
        let mut doc = self
            .document(
                collection_id,
                &options.environment_ids,
                options.examples,
                options.secrets,
            )
            .await?;
        let format = options.format;
        let write = WriteOptions {
            secrets: options.secrets,
            examples: options.examples,
        };
        let path = path.to_path_buf();
        blocking(move || {
            let mut out = ApiExportSummary::default();
            let folder = is_folder(format);
            if folder && !disk::is_free(&path)? {
                return Err(
                    Error::new(ErrorCode::AlreadyExists, "the folder is not empty")
                        .with_detail("folderNotEmpty"),
                );
            }
            let apart = match folder {
                true => Vec::new(),
                false => std::mem::take(&mut doc.environments),
            };
            // The name chosen says which of the two languages of a specification it is in.
            let json = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"));
            let (files, notes) = match format {
                ApiFormat::Openapi30 | ApiFormat::Openapi31 | ApiFormat::Openapi32 if json => {
                    openapi::write_as(&doc, &write, true)?
                }
                _ => portopus_formats::write(&doc, format, &write)?,
            };
            out.notes = notes;
            out.files = write_files(&path, &files, folder)?;
            let next_to = if path.is_dir() {
                path.clone()
            } else {
                path.parent().map(Path::to_path_buf).unwrap_or_default()
            };
            for environment in apart {
                let format = if environment.global {
                    ApiFormat::PostmanGlobals
                } else {
                    ApiFormat::PostmanEnvironment
                };
                let doc = Document {
                    environments: vec![environment],
                    ..Document::default()
                };
                let (files, notes) = portopus_formats::write(&doc, format, &write)?;
                out.notes.extend(notes);
                for file in &files {
                    let mut target = disk::join(&next_to, &file.path)?;
                    if out.files.iter().any(|f| same_place(Path::new(f), &target)) {
                        target = disk::join(&next_to, &format!("{} 2", file.path))?;
                    }
                    disk::write(&target, &file.data)?;
                    out.files.push(target.to_string_lossy().into_owned());
                }
            }
            Ok(out)
        })
        .await
    }

    pub async fn environment_export(
        &self,
        id: &str,
        path: &Path,
        secrets: bool,
    ) -> Result<ApiExportSummary> {
        let mut record = ApiRecord::Environment(self.environment(id).await?);
        if secrets {
            self.fill_secrets(&mut record).await?;
        }
        let ApiRecord::Environment(environment) = record else {
            return Err(Error::not_found("environment"));
        };
        let format = if environment.global {
            ApiFormat::PostmanGlobals
        } else {
            ApiFormat::PostmanEnvironment
        };
        let doc = Document {
            environments: vec![environment],
            ..Document::default()
        };
        let path = path.to_path_buf();
        blocking(move || {
            let options = WriteOptions {
                secrets,
                examples: false,
            };
            let (files, notes) = portopus_formats::write(&doc, format, &options)?;
            Ok(ApiExportSummary {
                files: write_files(&path, &files, false)?,
                notes,
            })
        })
        .await
    }

    /// The saved specification and the new one, read in the same way.
    async fn specs(
        &self,
        collection_id: &str,
        source: Option<&ApiImportSource>,
    ) -> Result<(Document, Document)> {
        let shelf = self.shelf(collection_id).await?;
        let saved = self
            .0
            .get::<ApiSpec>(collection_id)
            .await?
            .ok_or_else(|| Error::not_found("specification of the collection"))?;
        let again = match saved.source.as_str() {
            url if url.starts_with("http://") || url.starts_with("https://") => {
                ApiImportSource::Url(url.to_owned())
            }
            "" => ApiImportSource::Text(String::new()),
            path => ApiImportSource::Paths(vec![path.to_owned()]),
        };
        if source.is_none() && saved.source.is_empty() {
            return Err(Error::invalid(
                "the specification was pasted: choose the new one",
            ));
        }
        let inputs = self.inputs(source.unwrap_or(&again)).await?;
        let [(_, input)] =
            <[_; 1]>::try_from(inputs).map_err(|_| Error::invalid("choose one specification"))?;
        blocking(move || {
            let old_input = Input::Text {
                name: saved.source.clone(),
                text: saved.text.clone(),
            };
            let one = |input: &Input, group_by_path: bool| -> Result<Document> {
                let options = ReadOptions {
                    group_by_path,
                    external_refs: true,
                };
                let found = portopus_formats::read(input, &options)?;
                let mut specs = found.into_iter().filter(|d| d.spec.is_some());
                specs.next().ok_or_else(|| {
                    Error::new(ErrorCode::Unsupported, "the file is not a specification")
                })
            };
            // How the import grouped the requests is not saved: the way that explains more of the
            // folders of today is the one.
            let score = |doc: &Document| {
                let mut places: HashMap<&str, HashSet<&str>> = HashMap::new();
                let names: HashMap<&str, &str> = doc
                    .folders
                    .iter()
                    .map(|f| (f.id.as_str(), f.name.as_str()))
                    .collect();
                for request in &doc.requests {
                    if let Some(key) = openapi::operation_key(request) {
                        let folder = request.folder_id.as_deref();
                        let name = folder.and_then(|f| names.get(f)).copied();
                        places.entry(key).or_default().insert(name.unwrap_or(""));
                    }
                }
                let agrees = |(key, id): (&String, &String)| {
                    let now = shelf.requests.get(id)?.folder_id.as_deref();
                    let now = now.and_then(|f| shelf.folders.get(f));
                    let now = now.map_or("", |f| f.name.as_str());
                    places.get(key.as_str())?.contains(now).then_some(())
                };
                saved.operations.iter().filter_map(agrees).count()
            };
            let (by_tag, by_path) = (one(&old_input, false)?, one(&old_input, true)?);
            let paths = score(&by_path) > score(&by_tag);
            let mut old = if paths { by_path } else { by_tag };
            old.spec = Some(saved.clone());
            put_back(&mut old, &saved.left);
            Ok((old, one(&input, paths)?))
        })
        .await
    }

    pub async fn spec_compare(
        &self,
        collection_id: &str,
        source: Option<&ApiImportSource>,
    ) -> Result<Vec<ApiSpecChange>> {
        let (old, new) = self.specs(collection_id, source).await?;
        let shelf = self.shelf(collection_id).await?;
        blocking(move || {
            let requests: Vec<ApiRequest> = shelf
                .requests
                .values()
                .map(|r| r.as_ref().clone())
                .collect();
            Ok(openapi::diff(&old, &new, &requests))
        })
        .await
    }

    pub async fn spec_apply(
        &self,
        collection_id: &str,
        source: Option<&ApiImportSource>,
        choices: Vec<ApiSpecChoice>,
    ) -> Result<ApiImportSummary> {
        let (old, new) = self.specs(collection_id, source).await?;
        let mut edit = self.edit(collection_id).await?;
        let shelf = edit.shelf.clone();
        let mut notes = new.notes.clone();
        let update = blocking(move || {
            let collection = shelf.collection()?.clone();
            let folders: Vec<ApiFolder> =
                shelf.folders.values().map(|f| f.as_ref().clone()).collect();
            let requests: Vec<ApiRequest> = shelf
                .requests
                .values()
                .map(|r| r.as_ref().clone())
                .collect();
            let current = Current {
                collection: &collection,
                folders: &folders,
                requests: &requests,
            };
            let left = left_out(&old, &openapi::diff(&old, &new, &requests), &choices);
            let mut update = openapi::apply(&old, &new, current, &choices);
            update.spec.left = left;
            Ok(update)
        })
        .await?;
        let mut changed = Document {
            folders: update.folders,
            requests: update.added,
            examples: update.examples,
            ..Document::default()
        };
        clear_paths(&mut changed);
        notes.append(&mut changed.notes);
        if scripts_of(&changed) > 0 {
            edit.came_from_outside();
        }
        let count = changed.requests.len() + update.updated.len();
        if let Some(collection) = update.collection {
            edit.save(&self.0.store, ApiRecord::Collection(collection))
                .await?;
        }
        for folder in changed.folders {
            edit.save(&self.0.store, ApiRecord::Folder(folder)).await?;
        }
        for request in update.updated.into_iter().chain(changed.requests) {
            edit.save(&self.0.store, ApiRecord::Request(request))
                .await?;
        }
        self.drop_requests(&mut edit, &update.removed);
        let examples = changed.examples.into_iter().map(ApiRecord::Example);
        edit.write.save.extend(examples);
        edit.write.save.push(ApiRecord::Spec(ApiSpec {
            id: collection_id.to_owned(),
            ..update.spec
        }));
        self.commit(edit).await?;
        self.forget_spec();
        Ok(ApiImportSummary {
            collection_ids: vec![collection_id.to_owned()],
            requests: count as u32,
            notes,
            ..ApiImportSummary::default()
        })
    }

    fn drop_requests(&self, edit: &mut Edit<'_>, ids: &[String]) {
        let shelf = edit.shelf.clone();
        for id in ids {
            let Some(request) = shelf.requests.get(id) else {
                continue;
            };
            edit.delete(&ApiRecord::Request(request.as_ref().clone()));
            edit.drop_draft(id);
            let examples = shelf.examples_of(id).into_iter();
            let examples = examples.map(|e| (portopus_core::model::EntityKind::ApiExample, e));
            edit.write.delete.extend(examples);
        }
    }
}
