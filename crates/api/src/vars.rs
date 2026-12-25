//! Variables: who hides whom, and `{{name}}` in the texts of a request.
use crate::secrets::MASKED;
use hostdeck_core::api::*;
use hostdeck_core::model::Credential;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_store::Store;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Times a text is searched again, for variables inside variables. The same as Postman.
const PASSES: usize = 20;
/// Largest text after replacing, so that variables that repeat each other end.
const MAX_TEXT: usize = 32 << 20;

#[derive(Debug, Clone)]
pub enum Content {
    Text(String),
    /// Given by a script while it runs: not in the store yet.
    Secret(Secret),
    /// Saved: read only when something uses it.
    Saved(ApiValue),
}

#[derive(Debug, Clone)]
pub struct Var {
    pub content: Content,
    pub secret: bool,
    /// Value of this computer.
    pub local: bool,
}

impl Var {
    fn saved(value: &ApiValue, secret: bool, local: bool) -> Self {
        let reference = value.secret_id.is_some() || value.credential.is_some();
        Self {
            content: if reference {
                Content::Saved(value.clone())
            } else {
                Content::Text(value.value.clone())
            },
            secret: secret || reference,
            local,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Layer {
    pub scope: ApiScope,
    /// Name of the environment, folder or collection.
    pub origin: String,
    pub vars: BTreeMap<String, Var>,
}

/// In order of precedence.
#[derive(Debug, Clone, Default)]
pub struct Variables {
    pub layers: Vec<Layer>,
}

fn layer(
    scope: ApiScope,
    origin: &str,
    shared: &[ApiVariable],
    local: Option<&BTreeMap<String, ApiValue>>,
) -> Layer {
    let mut vars = BTreeMap::new();
    let mut disabled = BTreeSet::new();
    let mut secrets = BTreeSet::new();
    for variable in shared {
        if variable.key.is_empty() {
            continue;
        }
        if !variable.enabled {
            disabled.insert(&variable.key);
            continue;
        }
        if variable.secret {
            secrets.insert(&variable.key);
        }
        // Of two with the same name, the last one counts, as in Postman.
        let var = Var::saved(&variable.value, variable.secret, false);
        vars.insert(variable.key.clone(), var);
    }
    for (key, value) in local.into_iter().flatten() {
        if disabled.contains(key) && !vars.contains_key(key) {
            continue;
        }
        let var = Var::saved(value, secrets.contains(key), true);
        vars.insert(key.clone(), var);
    }
    Layer {
        scope,
        origin: origin.to_owned(),
        vars,
    }
}

pub const COLLECTION_VALUES: &str = "collection";

impl Variables {
    /// `folders` goes from the root to the nearest.
    pub fn new(
        collection: &ApiCollection,
        folders: &[impl AsRef<ApiFolder>],
        environment: Option<&ApiEnvironment>,
        globals: Option<&ApiEnvironment>,
        local: &ApiLocal,
    ) -> Self {
        let empty = |scope| Layer {
            scope,
            origin: String::new(),
            vars: BTreeMap::new(),
        };
        let mut layers = vec![empty(ApiScope::Local), empty(ApiScope::Data)];
        if let Some(environment) = environment {
            layers.push(layer(
                ApiScope::Environment,
                &environment.name,
                &environment.variables,
                local.values.get(&environment.id),
            ));
        }
        layers.extend(folders.iter().rev().map(|folder| {
            let folder = folder.as_ref();
            layer(ApiScope::Folder, &folder.name, &folder.variables, None)
        }));
        layers.push(layer(
            ApiScope::Collection,
            &collection.name,
            &collection.variables,
            local.values.get(COLLECTION_VALUES),
        ));
        layers.push(layer(
            ApiScope::Global,
            globals.map_or("", |g| &g.name),
            globals.map_or(&[], |g| &g.variables),
            local.values.get(GLOBALS_ID),
        ));
        Self { layers }
    }

    pub fn find(&self, name: &str) -> Option<&Var> {
        self.layers.iter().find_map(|l| l.vars.get(name))
    }

    fn layer_mut(&mut self, scope: ApiScope) -> &mut Layer {
        let at = match self.layers.iter().position(|l| l.scope == scope) {
            Some(at) => at,
            None => {
                let at = self
                    .layers
                    .iter()
                    .position(|l| l.scope > scope)
                    .unwrap_or(self.layers.len());
                self.layers.insert(
                    at,
                    Layer {
                        scope,
                        origin: String::new(),
                        vars: BTreeMap::new(),
                    },
                );
                at
            }
        };
        &mut self.layers[at]
    }

    /// The variable of one scope; a folder counts as its collection.
    pub fn in_scope(&self, scope: ApiScope, name: &str) -> Option<&Var> {
        let folder = scope == ApiScope::Collection;
        self.layers
            .iter()
            .filter(|l| l.scope == scope || (folder && l.scope == ApiScope::Folder))
            .find_map(|l| l.vars.get(name))
    }

    /// Change made by a script. The flag says whether the value is secret; `None` removes.
    pub fn set_as(&mut self, scope: ApiScope, key: &str, value: Option<&(Secret, bool)>) {
        let vars = &mut self.layer_mut(scope).vars;
        match value {
            Some((value, secret)) => {
                let content = if *secret {
                    Content::Secret(value.clone())
                } else {
                    Content::Text(value.expose().to_owned())
                };
                let var = Var {
                    content,
                    secret: *secret,
                    local: true,
                };
                vars.insert(key.to_owned(), var);
            }
            None => {
                vars.remove(key);
            }
        }
    }

    pub fn set(&mut self, scope: ApiScope, key: &str, value: Option<&Secret>) {
        self.set_as(scope, key, value.map(|v| (v.clone(), false)).as_ref());
    }

    /// Row of the data file.
    pub fn set_data(&mut self, data: &Map<String, Value>) {
        self.layer_mut(ApiScope::Data).vars = data
            .iter()
            .map(|(key, value)| {
                let text = match value {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                let var = Var {
                    content: Content::Text(text),
                    secret: false,
                    local: false,
                };
                (key.clone(), var)
            })
            .collect();
    }

    pub fn visible(&self) -> Vec<ApiVisibleVariable> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for layer in &self.layers {
            for (key, var) in &layer.vars {
                if seen.insert(key) {
                    let value = match &var.content {
                        Content::Text(text) if !var.secret => text.clone(),
                        _ => String::new(),
                    };
                    out.push(ApiVisibleVariable {
                        key: key.clone(),
                        value,
                        secret: var.secret,
                        scope: layer.scope,
                        origin: layer.origin.clone(),
                        local: var.local,
                        dynamic: false,
                    });
                }
            }
        }
        out.extend(
            hostdeck_script::dynamic::NAMES
                .iter()
                .map(|name| ApiVisibleVariable {
                    key: (*name).to_owned(),
                    scope: ApiScope::Global,
                    dynamic: true,
                    ..ApiVisibleVariable::default()
                }),
        );
        out
    }
}

/// Start and end of each innermost `{{name}}`.
fn slots(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut open = None;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' if bytes.get(i + 1) == Some(&b'{') => {
                open = Some(i);
                // `{{{a}}`: the name starts at the last pair.
                i += 1;
                continue;
            }
            b'{' if open == Some(i.wrapping_sub(1)) => {}
            b'}' if bytes.get(i + 1) == Some(&b'}') => {
                if let Some(start) = open.take()
                    && i > start + 2
                {
                    out.push((start, i + 2));
                }
                i += 1;
            }
            b'{' | b'}' => open = None,
            _ => {}
        }
        i += 1;
    }
    out
}

/// Replaces the variables of the fields of one request.
pub struct Resolver<'a> {
    store: &'a Store,
    vars: &'a Variables,
    /// `false` writes `***` in the place of each secret.
    reveal: bool,
    credentials: Option<Vec<Credential>>,
    /// `None` has no value.
    known: HashMap<String, Option<(Secret, bool)>>,
    pub used: Vec<Secret>,
    pub unresolved: BTreeSet<String>,
}

impl<'a> Resolver<'a> {
    pub fn new(store: &'a Store, vars: &'a Variables, reveal: bool) -> Self {
        Self {
            store,
            vars,
            reveal,
            credentials: None,
            known: HashMap::new(),
            used: Vec::new(),
            unresolved: BTreeSet::new(),
        }
    }

    async fn secret(&self, id: &str) -> Result<Option<Secret>> {
        match self.store.secret_get(id).await {
            Ok(value) => Ok(Some(value)),
            Err(e) if e.code == ErrorCode::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn credential(
        &self,
        reference: &hostdeck_core::model::CredentialRef,
    ) -> Result<Option<Secret>> {
        let credential: Credential = match self.store.get(&reference.credential_id).await {
            Ok(c) => c,
            Err(e) if e.code == ErrorCode::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        match credential.value_id(reference.field_id.as_deref()) {
            Some(id) => self.secret(id).await,
            None => Ok(None),
        }
    }

    /// A saved key: its name, or "name/field". A name may have a `/` itself.
    pub async fn vault(&mut self, name: &str) -> Result<Option<Secret>> {
        if self.credentials.is_none() {
            self.credentials = Some(self.store.list::<Credential>().await?);
        }
        let all = self.credentials.as_deref().unwrap_or_default();
        let find = |name: &str| all.iter().find(|c| c.name.trim() == name.trim());
        let id = match find(name) {
            Some(credential) => credential.value_id(None),
            None => name.rsplit_once('/').and_then(|(name, field)| {
                let field = field.trim();
                let credential = find(name)?;
                let label = credential.fields.iter().find(|f| f.label.trim() == field);
                label?.secret_id.as_deref()
            }),
        };
        match id.map(str::to_owned) {
            Some(id) => self.secret(&id).await,
            None => Ok(None),
        }
    }

    /// Value of a secret or of a variable, and whether it is secret.
    async fn lookup(&mut self, name: &str) -> Result<Option<(Secret, bool)>> {
        if let Some(vault) = name.strip_prefix("vault:") {
            return Ok(self.vault(vault).await?.map(|v| (v, true)));
        }
        let vars = self.vars;
        let Some(var) = vars.find(name) else {
            return Ok(None);
        };
        Ok(match &var.content {
            Content::Secret(value) => Some((value.clone(), true)),
            // After opening a linked folder, the values of its secrets are still to be filled in.
            Content::Text(text) if var.secret && text.is_empty() => None,
            Content::Text(text) => Some((Secret::new(text.as_str()), var.secret)),
            Content::Saved(value) => self.saved(value).await?.map(|v| (v, true)),
        })
    }

    async fn saved(&self, value: &ApiValue) -> Result<Option<Secret>> {
        if let Some(reference) = &value.credential {
            self.credential(reference).await
        } else if let Some(id) = &value.secret_id {
            self.secret(id).await
        } else {
            Ok(Some(Secret::new(value.value.as_str())))
        }
    }

    pub async fn text(&mut self, text: &str) -> Result<String> {
        let mut text = text.to_owned();
        for _ in 0..PASSES {
            let mut out = String::with_capacity(text.len());
            let mut rest = 0;
            let mut replaced = false;
            for (start, end) in slots(&text) {
                let typed = text.get(start + 2..end - 2).unwrap_or_default();
                let name = typed.trim();
                let value = if name.starts_with('$') {
                    hostdeck_script::dynamic::value(name).map(|v| (Secret::new(v), false))
                } else {
                    match self.known.get(name) {
                        Some(value) => value.clone(),
                        None => {
                            let value = self.lookup(name).await?;
                            if let Some((value, true)) = &value {
                                self.used.push(value.clone());
                            }
                            self.known.insert(name.to_owned(), value.clone());
                            value
                        }
                    }
                };
                match value {
                    Some((value, secret)) => {
                        out.push_str(&text[rest..start]);
                        out.push_str(if secret && !self.reveal {
                            MASKED
                        } else {
                            value.expose()
                        });
                        rest = end;
                        replaced = true;
                    }
                    None => {
                        self.unresolved.insert(name.to_owned());
                    }
                }
                if out.len() + text.len() - rest > MAX_TEXT {
                    return Err(Error::invalid("the variables produce too much text"));
                }
            }
            if !replaced {
                return Ok(text);
            }
            out.push_str(&text[rest..]);
            text = out;
        }
        // What is left goes round in circles.
        for (start, end) in slots(&text) {
            let name = text.get(start + 2..end - 2).unwrap_or_default().trim();
            self.unresolved.insert(name.to_owned());
        }
        Ok(text)
    }

    /// Parameter of an authentication or passphrase.
    pub async fn value(&mut self, value: &ApiValue, secret: bool) -> Result<Secret> {
        if value.credential.is_none() && value.secret_id.is_none() {
            let text = self.text(&value.value).await?;
            let text = Secret::new(text);
            if secret && !text.is_empty() {
                if !self.reveal && !crate::secrets::has_variable(&value.value) {
                    return Ok(Secret::new(MASKED));
                }
                self.used.push(text.clone());
            }
            return Ok(text);
        }
        let Some(found) = self.saved(value).await? else {
            return Ok(Secret::default());
        };
        self.used.push(found.clone());
        Ok(if self.reveal {
            found
        } else {
            Secret::new(MASKED)
        })
    }

    /// Value of one variable, as `pm.*.get` gives it.
    pub async fn scoped(&mut self, scope: ApiScope, name: &str) -> Result<Option<Secret>> {
        let vars = self.vars;
        let var = vars.in_scope(scope, name);
        let value = match var.map(|v| &v.content) {
            None => None,
            Some(Content::Text(text)) => Some(Secret::new(text.as_str())),
            Some(Content::Secret(value)) => Some(value.clone()),
            Some(Content::Saved(value)) => self.saved(value).await?,
        };
        if var.is_some_and(|v| v.secret) {
            self.used.extend(value.clone());
        }
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<&str> {
        slots(text)
            .into_iter()
            .map(|(a, b)| &text[a + 2..b - 2])
            .collect()
    }

    #[test]
    fn finds_the_innermost_names() {
        assert_eq!(names("{{a}}/{{ b }}"), ["a", " b "]);
        assert_eq!(names("{{a{{b}}}}"), ["b"]);
        assert_eq!(names(r#"{"x":{"y":{{z}}}}"#), ["z"]);
        assert_eq!(names("{{{a}}}"), ["a"]);
        assert_eq!(names("{{}} {{a} }} {{ç}}"), ["ç"]);
        assert!(names("{{open").is_empty());
    }

    fn variable(key: &str, value: &str) -> ApiVariable {
        ApiVariable {
            key: key.into(),
            value: ApiValue::plain(value),
            enabled: true,
            ..ApiVariable::default()
        }
    }

    #[test]
    fn nearest_and_local_values_win() {
        let collection = ApiCollection {
            name: "Shop".into(),
            variables: vec![
                variable("a", "collection"),
                variable("b", "collection"),
                variable("c", "collection"),
                ApiVariable {
                    enabled: false,
                    ..variable("off", "x")
                },
            ],
            ..ApiCollection::default()
        };
        let folder = |name: &str, key: &str| {
            std::sync::Arc::new(ApiFolder {
                name: name.into(),
                variables: vec![variable(key, name), variable("both", name)],
                ..ApiFolder::default()
            })
        };
        let environment = ApiEnvironment {
            id: "env".into(),
            name: "Dev".into(),
            variables: vec![variable("a", "env")],
            ..ApiEnvironment::default()
        };
        let local = ApiLocal {
            values: BTreeMap::from([
                (
                    "collection".into(),
                    BTreeMap::from([
                        ("c".into(), ApiValue::plain("mine")),
                        ("off".into(), ApiValue::plain("mine")),
                    ]),
                ),
                (
                    "other".into(),
                    BTreeMap::from([("a".into(), ApiValue::plain("no"))]),
                ),
            ]),
            ..ApiLocal::default()
        };
        let mut vars = Variables::new(
            &collection,
            &[folder("outer", "b"), folder("inner", "x")],
            Some(&environment),
            None,
            &local,
        );
        let value = |vars: &Variables, name: &str| match &vars.find(name)?.content {
            Content::Text(text) => Some(text.clone()),
            _ => None,
        };
        assert_eq!(value(&vars, "a").as_deref(), Some("env"));
        assert_eq!(value(&vars, "b").as_deref(), Some("outer"));
        assert_eq!(value(&vars, "both").as_deref(), Some("inner"));
        assert_eq!(value(&vars, "c").as_deref(), Some("mine"));
        assert_eq!(value(&vars, "off"), None);
        vars.set(ApiScope::Local, "a", Some(&Secret::new("script")));
        let data = Map::from_iter([("a".to_owned(), 1.into()), ("n".to_owned(), 2.into())]);
        vars.set_data(&data);
        assert_eq!(value(&vars, "a").as_deref(), Some("script"));
        assert_eq!(value(&vars, "n").as_deref(), Some("2"));
        let visible = vars.visible();
        let all: Vec<_> = visible.iter().filter(|v| v.key == "both").collect();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].origin, "inner");
        assert!(visible.iter().any(|v| v.key == "$guid" && v.dynamic));
    }
}
