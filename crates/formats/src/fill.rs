//! What the writers need to know about a document: its tree, the authentication in effect and the
//! values of the variables.
use crate::Document;
use portopus_core::api::{ApiAuth, ApiAuthKind, ApiExample, ApiFolder, ApiRequest};
use std::cmp::Ordering;
use std::collections::HashMap;

/// Non-secret values of the variables, to show real examples.
pub(crate) struct Values<'a>(HashMap<&'a str, &'a str>);

impl<'a> Values<'a> {
    pub fn new(doc: &'a Document) -> Self {
        let mut all = HashMap::new();
        let own = doc.collection.iter().flat_map(|c| &c.variables);
        let folders = doc.folders.iter().flat_map(|f| &f.variables);
        let environments = doc.environments.iter().flat_map(|e| &e.variables);
        for v in own.chain(folders).chain(environments) {
            if v.enabled && !v.secret && !v.value.value.is_empty() {
                all.entry(v.key.as_str()).or_insert(v.value.value.as_str());
            }
        }
        Self(all)
    }

    pub fn get(&self, name: &str) -> Option<&'a str> {
        self.0.get(name).copied()
    }

    /// Replaces the variables that have a value; `None` if any is left.
    pub fn fill(&self, text: &str) -> Option<String> {
        let mut out = text.to_owned();
        for _ in 0..8 {
            if !out.contains("{{") {
                return Some(out);
            }
            let (next, changed) = self.once(&out);
            if !changed || next.len() > 1 << 20 {
                return None;
            }
            out = next;
        }
        None
    }

    fn once(&self, text: &str) -> (String, bool) {
        let (mut out, mut changed) = (String::new(), false);
        let mut rest = text;
        while let Some((before, after)) = rest.split_once("{{") {
            out.push_str(before);
            let Some((name, end)) = after.split_once("}}") else {
                out.push_str("{{");
                rest = after;
                continue;
            };
            match self.get(name.trim()) {
                Some(v) => {
                    out.push_str(v);
                    changed = true;
                }
                None => out.push_str(&format!("{{{{{name}}}}}")),
            }
            rest = end;
        }
        out.push_str(rest);
        (out, changed)
    }
}

pub(crate) struct Tree<'a> {
    doc: &'a Document,
    folders: HashMap<&'a str, &'a ApiFolder>,
    examples: HashMap<&'a str, Vec<&'a ApiExample>>,
}

impl<'a> Tree<'a> {
    pub fn new(doc: &'a Document) -> Self {
        let mut examples: HashMap<&str, Vec<&ApiExample>> = HashMap::new();
        for e in &doc.examples {
            examples.entry(e.request_id.as_str()).or_default().push(e);
        }
        for list in examples.values_mut() {
            list.sort_by(|a, b| a.sort.total_cmp(&b.sort));
        }
        Self {
            doc,
            folders: doc.folders.iter().map(|f| (f.id.as_str(), f)).collect(),
            examples,
        }
    }

    pub fn examples(&self, request: &ApiRequest) -> &[&'a ApiExample] {
        let found = self.examples.get(request.id.as_str());
        found.map(Vec::as_slice).unwrap_or_default()
    }

    /// Folder a request is in; `None` for the root, or if it does not exist.
    pub fn parent(&self, request: &ApiRequest) -> Option<&'a ApiFolder> {
        let id = request.folder_id.as_deref()?;
        self.folders.get(id).copied()
    }

    /// Folders from the root to the one of the request.
    pub fn path(&self, request: &ApiRequest) -> Vec<&'a ApiFolder> {
        let mut out: Vec<&ApiFolder> = Vec::new();
        let mut at = request.folder_id.as_deref();
        while let Some(f) = at.and_then(|id| self.folders.get(id)) {
            if out.iter().any(|o| o.id == f.id) {
                break;
            }
            out.push(f);
            at = f.parent_id.as_deref();
        }
        out.reverse();
        out
    }

    /// In the order of the tree.
    pub fn requests(&self) -> Vec<&'a ApiRequest> {
        let mut keyed: Vec<(Vec<f64>, &ApiRequest)> = self
            .doc
            .requests
            .iter()
            .map(|r| {
                let mut key: Vec<f64> = self.path(r).iter().map(|f| f.sort).collect();
                key.push(r.sort);
                (key, r)
            })
            .collect();
        keyed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
        keyed.into_iter().map(|(_, r)| r).collect()
    }

    /// The authentication of the request or of a folder it is in; `None` if it is the one of the
    /// collection.
    pub fn own_auth(&self, request: &'a ApiRequest) -> Option<&'a ApiAuth> {
        let set = |a: &&ApiAuth| a.kind != ApiAuthKind::Inherit;
        let folders = self.path(request).into_iter().rev().map(|f| &f.auth);
        std::iter::once(&request.auth).chain(folders).find(set)
    }

    /// The authentication in effect.
    pub fn auth(&self, request: &'a ApiRequest) -> Option<&'a ApiAuth> {
        self.own_auth(request)
            .or_else(|| self.doc.collection.as_ref().map(|c| &c.auth))
    }
}

pub(crate) fn auth_name(kind: ApiAuthKind) -> &'static str {
    match kind {
        ApiAuthKind::Inherit => "inherit",
        ApiAuthKind::None => "none",
        ApiAuthKind::Basic => "basic",
        ApiAuthKind::Bearer => "bearer",
        ApiAuthKind::ApiKey => "apikey",
        ApiAuthKind::Digest => "digest",
        ApiAuthKind::Oauth1 => "oauth1",
        ApiAuthKind::Oauth2 => "oauth2",
        ApiAuthKind::AwsV4 => "awsv4",
        ApiAuthKind::Hawk => "hawk",
        ApiAuthKind::Ntlm => "ntlm",
        ApiAuthKind::Jwt => "jwt",
        ApiAuthKind::Unsupported => "unsupported",
    }
}

/// Puts the value of a path variable in its segments.
pub(crate) fn path_value(url: &str, name: &str, value: &str) -> String {
    if value.is_empty() {
        return url.to_owned();
    }
    let variable = format!(":{name}");
    let (scheme, rest) = match url.split_once("://") {
        Some((s, r)) => (format!("{s}://"), r),
        None => (String::new(), url),
    };
    let segments: Vec<&str> = rest
        .split('/')
        .enumerate()
        .map(|(i, s)| if i > 0 && s == variable { value } else { s })
        .collect();
    scheme + &segments.join("/")
}
