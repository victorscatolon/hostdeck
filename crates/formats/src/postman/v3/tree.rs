//! Reads the folder of a collection. A file with a problem does not stop the others, and nothing
//! outside the folder is read: links are not followed.
use super::*;
use crate::detect::{is_hidden, read_text};
use crate::yaml;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[derive(Debug, Clone, Default)]
pub struct Scan {
    /// Its notes include those of each file; the problems are apart.
    pub document: Document,
    /// Id of each request and example to its file, of each folder to the folder, and of the
    /// collection to "".
    pub paths: HashMap<String, String>,
    pub problems: Vec<ApiFileProblem>,
}

/// `sort` is the `order` of the file, see [`UNORDERED`]. The secrets that were written as a reference
/// come empty. Paths of local files come as they are in the file: whoever sends the request decides
/// whether to trust them.
pub fn scan(root: &Path) -> Result<Scan> {
    let mut scanner = Scanner::new(root, read::Reader::linked())?;
    scanner.run()?;
    let mut scan = scanner.scan;
    scan.document.notes = scanner.reader.notes.into_list();
    Ok(scan)
}

pub(super) fn import(root: &Path) -> Result<Document> {
    let mut scanner = Scanner::new(root, read::Reader::import())?;
    scanner.run()?;
    let Scan {
        mut document,
        problems,
        ..
    } = scanner.scan;
    document.notes = scanner.reader.notes.into_list();
    document
        .notes
        .extend(problems.into_iter().map(problem_note));
    // Ids made from the path would repeat if the same folder were imported twice.
    let mut ids = HashMap::new();
    let mut fresh = |id: &mut String| {
        let new = ids.entry(id.clone()).or_insert_with(new_id);
        id.clone_from(new);
    };
    if let Some(c) = &mut document.collection {
        fresh(&mut c.id);
    }
    for f in &mut document.folders {
        fresh(&mut f.id);
        fresh(&mut f.collection_id);
        f.parent_id.as_mut().map(&mut fresh);
    }
    for r in &mut document.requests {
        fresh(&mut r.id);
        fresh(&mut r.collection_id);
        r.folder_id.as_mut().map(&mut fresh);
    }
    for e in &mut document.examples {
        fresh(&mut e.id);
        fresh(&mut e.collection_id);
        fresh(&mut e.request_id);
    }
    Ok(document)
}

pub(super) fn problem_note(problem: ApiFileProblem) -> ApiConversionNote {
    ApiConversionNote {
        level: ApiNoteLevel::Skipped,
        code: ApiNoteCode::InvalidPart,
        place: problem.path,
        detail: match problem.line {
            Some(line) => format!("{}, line {line}", problem.message),
            None => problem.message,
        },
    }
}

/// Each one with its path, and the files that could not be read.
pub type Environments = (Vec<(String, ApiEnvironment)>, Vec<ApiFileProblem>);

/// Environments and globals of a folder, not of those inside it.
pub fn scan_environments(folder: &Path) -> Result<Environments> {
    environments(folder, false)
}

pub(super) fn environments(folder: &Path, import: bool) -> Result<Environments> {
    let (mut out, mut problems) = (Vec::new(), Vec::new());
    std::fs::read_dir(folder)?;
    for name in names_in(folder) {
        let global = is_file_of(&name, GLOBALS);
        if !global && !is_file_of(&name, ENVIRONMENT) {
            continue;
        }
        let path = folder.join(&name);
        if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let mut reader = match import {
            true => read::Reader::import(),
            false => read::Reader::linked(),
        };
        match load(&path) {
            Ok(map) => {
                let mut record = reader.environment(&map, stem(&name), global);
                record.id = match (global, import) {
                    (true, _) => GLOBALS_ID.into(),
                    (false, true) => new_id(),
                    (false, false) => {
                        file_id(&map).unwrap_or_else(|| derived(&folder.to_string_lossy(), &name))
                    }
                };
                record.sort = sort_at(out.len());
                out.push((name, record));
            }
            Err(problem) => problems.push(ApiFileProblem {
                path: name,
                ..problem
            }),
        }
    }
    Ok((out, problems))
}

/// The path of the problem is for the caller to fill.
fn load(path: &Path) -> std::result::Result<Map<String, Value>, ApiFileProblem> {
    let problem = |message: String, line| ApiFileProblem {
        path: String::new(),
        message,
        line,
    };
    let text = read_text(path).map_err(|e| problem(e.message, None))?;
    match yaml::parse_with(&text, &yaml::Limits::default()) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(Value::Null) => Ok(Map::new()),
        Ok(_) => Err(problem("the file is not a mapping".into(), Some(1))),
        Err(e) => Err(problem(e.message, e.line)),
    }
}

fn derived(seed: &str, path: &str) -> String {
    let name = format!("hostdeck:{seed}/{path}");
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, name.as_bytes()).to_string()
}

/// `id` of the file, if it is one that can be used as such.
fn file_id(map: &Map<String, Value>) -> Option<String> {
    let id = map.get("id")?.as_str()?;
    let valid = (8..=100).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    valid.then(|| id.to_owned())
}

struct Scanner<'a> {
    root: &'a Path,
    /// Real path, to refuse what leads out of it.
    real_root: PathBuf,
    /// Id of the collection.
    id: String,
    reader: read::Reader,
    used: HashSet<String>,
    files: usize,
    bytes: u64,
    scan: Scan,
}

type Fields = Map<String, Value>;

/// Position in the list of folders or requests of the document.
enum Node {
    Folder(usize),
    Request(usize),
}

impl<'a> Scanner<'a> {
    fn new(root: &'a Path, reader: read::Reader) -> Result<Self> {
        let real_root = root.canonicalize()?;
        let mut scan = Scan::default();
        scan.document.format = ApiFormat::Postman3;
        Ok(Self {
            root,
            id: derived(&real_root.to_string_lossy(), ""),
            real_root,
            reader,
            used: HashSet::new(),
            files: 0,
            bytes: 0,
            scan,
        })
    }

    fn run(&mut self) -> Result<()> {
        let name = self.real_root.file_name().unwrap_or_default();
        let name = name.to_string_lossy().into_owned();
        // Unlike what is inside, the root has to be readable.
        std::fs::read_dir(self.root)?;
        let map = self.definition("")?.unwrap_or_default();
        let mut collection = self.reader.collection(&map, &name);
        collection.id.clone_from(&self.id);
        self.scan.document.collection = Some(collection);
        self.scan.paths.insert(self.id.clone(), String::new());
        self.folder("", None, 0).map(|_| ())
    }

    fn count(&mut self, path: &Path) -> Result<()> {
        self.files += 1;
        self.bytes += std::fs::symlink_metadata(path).map_or(0, |m| m.len());
        if self.files > MAX_FILES || self.bytes > MAX_FOLDER_BYTES {
            return Err(Error::invalid("the folder is too large"));
        }
        Ok(())
    }

    /// A file inside the root, without links on the way.
    fn regular(&self, relative: &str) -> Option<PathBuf> {
        let path = self.root.join(relative);
        let real = path.canonicalize().ok()?;
        let expected = self.real_root.join(relative);
        // Compared by parts: a link anywhere gives another path.
        let same = real.components().count() == expected.components().count()
            && real.starts_with(&self.real_root);
        let file = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file());
        (same && file).then_some(path)
    }

    fn load(&mut self, relative: &str) -> Result<Option<Fields>> {
        let Some(path) = self.regular(relative) else {
            return Ok(None);
        };
        self.count(&path)?;
        Ok(match load(&path) {
            Ok(content) => Some(content),
            Err(problem) => {
                self.scan.problems.push(ApiFileProblem {
                    path: relative.to_owned(),
                    ..problem
                });
                None
            }
        })
    }

    fn definition(&mut self, folder: &str) -> Result<Option<Fields>> {
        let yaml = definition_path(folder);
        let yml = yaml.replace(".yaml", ".yml");
        let path = if self.root.join(&yaml).is_file() {
            yaml
        } else {
            yml
        };
        self.load(&path)
    }

    fn record_id(&mut self, map: &Fields, path: &str) -> String {
        // A copied file has the id of the original: only the first keeps it.
        match file_id(map).filter(|id| !self.used.contains(id)) {
            Some(id) => {
                self.used.insert(id.clone());
                id
            }
            None => derived(&self.id, path),
        }
    }

    /// Whether there was anything of ours in it.
    fn folder(&mut self, folder: &str, id: Option<&str>, depth: usize) -> Result<bool> {
        if depth > MAX_FOLDER_DEPTH {
            return Err(Error::invalid("the folders are nested too deeply"));
        }
        let here = self.root.join(folder);
        let (mut folders, mut requests) = (Vec::new(), Vec::new());
        match std::fs::read_dir(&here) {
            Ok(entries) => {
                for entry in entries.flatten().take(MAX_FILES) {
                    let name = entry.file_name().into_string();
                    // Does not follow links, and a link is neither.
                    let (Ok(kind), Ok(name)) = (entry.file_type(), name) else {
                        continue;
                    };
                    if kind.is_dir() && !is_hidden(&name) {
                        folders.push(name);
                    } else if kind.is_file() && is_file_of(&name, REQUEST) {
                        requests.push(name);
                    }
                }
            }
            Err(e) => {
                self.scan.problems.push(ApiFileProblem {
                    path: folder.to_owned(),
                    message: Error::from(e).message,
                    line: None,
                });
                return Ok(true);
            }
        }
        folders.sort();
        requests.sort();
        let mut found = !requests.is_empty();
        let mut nodes = Vec::new();
        for name in requests {
            let path = join(folder, &name);
            if let Some(order) = self.request(folder, &path, id)? {
                let at = self.scan.document.requests.len() - 1;
                nodes.push((order, path, Node::Request(at)));
            }
        }
        for name in folders {
            let path = join(folder, &name);
            let definition = self.definition(&path)?;
            let known = definition.is_some() || self.root.join(definition_path(&path)).exists();
            let map = definition.unwrap_or_default();
            self.reader.notes.enter(&name);
            let mut record = self.reader.folder(&map, &name);
            record.id = self.record_id(&map, &path);
            record.collection_id.clone_from(&self.id);
            record.parent_id = id.map(str::to_owned);
            let own = record.id.clone();
            let at = self.scan.document.folders.len();
            self.scan.document.folders.push(record);
            let any = self.folder(&path, Some(&own), depth + 1)?;
            self.reader.notes.leave();
            if any || known {
                found = true;
                self.scan.paths.insert(own, path.clone());
                nodes.push((
                    map.get("order").and_then(Value::as_f64),
                    path,
                    Node::Folder(at),
                ));
            } else {
                // A folder of something else, such as `docs`: there is nothing after it.
                self.scan.document.folders.truncate(at);
            }
        }
        self.sort(nodes);
        Ok(found)
    }

    /// Those without an order go last, by name.
    fn sort(&mut self, mut nodes: Vec<(Option<f64>, String, Node)>) {
        nodes.sort_by_cached_key(|n| n.1.to_lowercase());
        for (i, (order, _, node)) in nodes.into_iter().enumerate() {
            let sort = order_or(order, i);
            match node {
                Node::Folder(at) => self.scan.document.folders[at].sort = sort,
                Node::Request(at) => self.scan.document.requests[at].sort = sort,
            }
        }
    }

    /// Order in the file, or `None` when it could not be read.
    fn request(
        &mut self,
        folder: &str,
        path: &str,
        parent: Option<&str>,
    ) -> Result<Option<Option<f64>>> {
        let Some(map) = self.load(path)? else {
            return Ok(None);
        };
        let name = stem(path);
        self.reader.notes.enter(name);
        let record = self.reader.request(&map, name);
        self.reader.notes.leave();
        let mut record = match record {
            Ok(record) => record,
            Err(kind) => {
                self.scan.problems.push(ApiFileProblem {
                    path: path.to_owned(),
                    message: format!("this kind of request is not supported: {kind}"),
                    line: None,
                });
                return Ok(None);
            }
        };
        record.id = self.record_id(&map, path);
        record.collection_id.clone_from(&self.id);
        record.folder_id = parent.map(str::to_owned);
        let id = record.id.clone();
        self.scan.paths.insert(id.clone(), path.to_owned());
        let examples = map
            .get("examples")
            .and_then(Value::as_str)
            .and_then(|given| resolve(folder, given))
            .unwrap_or_else(|| format!("{}/examples", resources_path(path)));
        self.examples(&examples, &id)?;
        self.scan.document.requests.push(record);
        Ok(Some(map.get("order").and_then(Value::as_f64)))
    }

    fn examples(&mut self, folder: &str, request: &str) -> Result<()> {
        let names = names_in(&self.root.join(folder));
        for (i, name) in names.iter().filter(|n| is_file_of(n, EXAMPLE)).enumerate() {
            let path = join(folder, name);
            let Some(map) = self.load(&path)? else {
                continue;
            };
            let mut record = self.reader.example(&map, stem(name));
            // Two requests may point to the same folder of examples.
            record.id = self.record_id(&map, &format!("{request}/{path}"));
            record.collection_id.clone_from(&self.id);
            record.request_id = request.to_owned();
            record.sort = order_or(map.get("order").and_then(Value::as_f64), i);
            self.scan.paths.insert(record.id.clone(), path);
            self.scan.document.examples.push(record);
        }
        Ok(())
    }
}

fn order_or(order: Option<f64>, position: usize) -> f64 {
    // At this size the numbers next to each other are 16 apart.
    order.unwrap_or(UNORDERED + position as f64 * 1024.0)
}

/// Path written in a file, relative to its folder. `None` when it leads out of the root.
fn resolve(folder: &str, given: &str) -> Option<String> {
    let given = given.replace('\\', "/");
    if given.starts_with('/') || given.contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
    for part in given.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_do_not_leave_the_root() {
        let at = |folder, given| resolve(folder, given);
        assert_eq!(at("a", "./.resources/x").as_deref(), Some("a/.resources/x"));
        assert_eq!(
            at("a", ".\\.resources\\x").as_deref(),
            Some("a/.resources/x")
        );
        assert_eq!(at("a", "../b/x").as_deref(), Some("b/x"));
        for given in ["../../x", "/etc", "C:/x", "C:\\x", "\\\\server\\x", ".."] {
            assert_eq!(at("a", given), None, "{given}");
        }
    }
}
