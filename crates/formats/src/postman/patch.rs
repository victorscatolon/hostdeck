//! What a file has and our records do not, so that a round trip gives the same file back.
//!
//! On reading, the record is written at once in its usual form and compared with the original. The
//! differences are the patch: fields we do not know, other ways to write the same thing (an address
//! as a text, a script as a list) and the order of the keys. On writing, each difference is
//! applied only if the part it refers to was not edited since, so that an old patch never brings an
//! old value back.
use crate::common::{is_reference, looks_like_secret, secret_name};
use hostdeck_core::api::secret_auth_param;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

// Operations. A patch is an object with one of these.
/// Replaces the value whose hash is in `IS`.
const REPLACE: &str = "=";
const IS: &str = "#";
/// List of lines to one text.
const JOIN: &str = "join";
/// Address as an object to its text.
const RAW: &str = "raw";
/// Text to `{content, type}`; has the rest of the object.
const CONTENT: &str = "content";
/// List of key and value to an object; has the values that are not text.
const COLLAPSE: &str = "map";
/// Object to a list that has it first; `TAIL` has the others.
const FIRST: &str = "first";
const TAIL: &str = "tail";
const OBJECT: &str = "object";
const ADD: &str = "+";
const REMOVE: &str = "-";
const INNER: &str = "~";
const KEYS: &str = "keys";
const LIST: &str = "list";
/// The order of the list is that of the patch, not that of the record.
const REORDER: &str = "reorder";
const ID: &str = "id";

/// Only to notice that something changed.
pub fn fingerprint(value: &Value) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in value.to_string().bytes() {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[derive(Debug, Default)]
pub struct Differ {
    /// Names of the fields whose value was a secret and was not kept.
    pub secrets: Vec<String>,
    /// Keeps them: the patch goes straight back to the file it came from, and is not saved.
    pub verbatim: bool,
}

#[derive(Clone, Copy, Default)]
struct Place<'a> {
    /// Name that tells whether the value is a secret.
    name: &'a str,
    auth: bool,
}

/// `None` when they are the same.
pub fn diff(differ: &mut Differ, ours: &Value, theirs: &Value) -> Option<Value> {
    differ.diff(ours, theirs, Place::default())
}

fn is_text_list(list: &[Value]) -> bool {
    list.iter().all(Value::is_string)
}

fn joined(list: &[Value]) -> String {
    let lines: Vec<&str> = list.iter().filter_map(Value::as_str).collect();
    lines.join("\n")
}

/// Text a scalar is read as in our records.
fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::Array(_) | Value::Object(_) => None,
        Value::Null => Some(String::new()),
        other => crate::common::text_of(other),
    }
}

/// What tells an element of a list from the others, without counting repetitions.
fn name_of(value: &Value) -> Option<String> {
    let map = value.as_object()?;
    ["key", "listen", "id", "type"].iter().find_map(|field| {
        let text = scalar_text(map.get(*field)?)?;
        // A disabled script is not in our records: it is another element.
        let off = *field == "listen" && map.get("disabled") == Some(&Value::Bool(true));
        // Version 3 writes `http:afterResponse` or, in a request, `afterResponse`.
        let text = text
            .strip_prefix("http:")
            .map_or(text.clone(), str::to_owned);
        Some(if off { format!("{text} (off)") } else { text })
    })
}

fn identities(list: &[Value]) -> Option<Vec<(String, usize)>> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    list.iter()
        .map(|item| {
            let name = name_of(item)?;
            let n = counts.entry(name.clone()).or_default();
            *n += 1;
            Some((name, *n - 1))
        })
        .collect()
}

/// `[{key, value}]` with nothing else and no repeated keys, as an object.
pub fn collapse(list: &[Value], originals: &Map<String, Value>) -> Option<Map<String, Value>> {
    let mut out = Map::new();
    for item in list {
        let map = item.as_object().filter(|m| m.len() == 2)?;
        let key = map.get("key")?.as_str()?;
        let value = map.get("value")?;
        let kept = originals
            .get(key)
            .filter(|o| scalar_text(o).is_some_and(|t| Some(t.as_str()) == value.as_str()));
        if out
            .insert(key.to_owned(), kept.unwrap_or(value).clone())
            .is_some()
        {
            return None;
        }
    }
    Some(out)
}

impl Differ {
    fn diff(&mut self, ours: &Value, theirs: &Value, place: Place<'_>) -> Option<Value> {
        if same(ours, theirs) {
            return None;
        }
        match (ours, theirs) {
            (Value::Object(a), Value::Object(b)) => self.objects(a, b, place),
            (Value::Array(a), Value::Array(b)) => self
                .lists(a, b, place)
                .unwrap_or_else(|| self.replace(ours, theirs, place)),
            (Value::Array(a), Value::String(b))
                if place.name == "exec" && is_text_list(a) && joined(a) == *b =>
            {
                Some(json!({JOIN: true}))
            }
            (Value::Object(a), Value::String(_)) if a.get("raw") == Some(theirs) => {
                Some(json!({RAW: true}))
            }
            (Value::String(_), Value::Object(b)) if b.get("content") == Some(ours) => {
                let mut rest = b.clone();
                rest.shift_remove("content");
                Some(json!({CONTENT: rest}))
            }
            (Value::Array(a), Value::Object(b)) => match collapse(a, b) {
                Some(map) if map == *b => {
                    let mut odd = b.clone();
                    odd.retain(|_, v| !v.is_string());
                    let mut out = json!({COLLAPSE: odd});
                    if map.keys().ne(b.keys()) {
                        out[KEYS] = b.keys().cloned().collect();
                    }
                    Some(out)
                }
                _ => self.replace(ours, theirs, place),
            },
            (Value::Object(_), Value::Array(b)) if b.first().is_some_and(Value::is_object) => {
                let first = self.diff(ours, &b[0], place);
                let tail: Vec<Value> = b[1..].iter().map(|v| self.clean(v, place)).collect();
                Some(json!({FIRST: first, TAIL: tail}))
            }
            _ => self.replace(ours, theirs, place),
        }
    }

    fn replace(&mut self, ours: &Value, theirs: &Value, place: Place<'_>) -> Option<Value> {
        let before = self.secrets.len();
        self.clean(theirs, place);
        // Blank, it could not go back to where the real value is.
        if self.secrets.len() > before {
            return None;
        }
        Some(json!({REPLACE: theirs, IS: fingerprint(ours)}))
    }

    fn objects(
        &mut self,
        ours: &Map<String, Value>,
        theirs: &Map<String, Value>,
        place: Place<'_>,
    ) -> Option<Value> {
        let own_name = theirs
            .get("key")
            .or_else(|| theirs.get("id"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let mut out = Map::new();
        let (mut add, mut remove, mut inner) = (Map::new(), Map::new(), Map::new());
        for (key, value) in theirs {
            let place = inside(place, key, &own_name);
            match ours.get(key) {
                None => {
                    add.insert(key.clone(), self.clean(value, place));
                }
                Some(our) => {
                    if let Some(patch) = self.diff(our, value, place) {
                        inner.insert(key.clone(), patch);
                    }
                }
            }
        }
        for (key, value) in ours {
            if !theirs.contains_key(key) {
                remove.insert(key.clone(), fingerprint(value).into());
            }
        }
        for (name, part) in [(ADD, add), (REMOVE, remove), (INNER, inner)] {
            if !part.is_empty() {
                out.insert(name.into(), Value::Object(part));
            }
        }
        let natural = ours
            .keys()
            .filter(|k| theirs.contains_key(*k))
            .chain(theirs.keys().filter(|k| !ours.contains_key(*k)));
        if !natural.eq(theirs.keys()) {
            let keys: Vec<&String> = theirs.keys().collect();
            out.insert(KEYS.into(), json!(keys));
        }
        (!out.is_empty()).then(|| json!({OBJECT: out}))
    }

    /// The outer `None` means that they can only be replaced as a whole.
    fn lists(
        &mut self,
        ours: &[Value],
        theirs: &[Value],
        place: Place<'_>,
    ) -> Option<Option<Value>> {
        let our_ids = identities(ours)?;
        let their_ids = identities(theirs)?;
        let position: HashMap<_, usize> = our_ids.iter().zip(0..).collect();
        let found = their_ids.iter().filter(|id| position.contains_key(id));
        if found.count() != ours.len()
            || their_ids
                .iter()
                .any(|id| id.1 > 0 && !position.contains_key(id))
        {
            return None;
        }
        let mut entries = Vec::new();
        let mut last = None;
        let (mut plain, mut reorder) = (true, false);
        for (id, value) in their_ids.iter().zip(theirs) {
            match position.get(id) {
                Some(at) => {
                    let patch = self.diff(&ours[*at], value, place);
                    plain &= patch.is_none();
                    reorder |= last.is_some_and(|l| l > *at);
                    last = Some(*at);
                    entries.push(json!({ID: [id.0, id.1], INNER: patch}));
                }
                None => {
                    plain = false;
                    entries.push(json!({ADD: self.clean(value, place)}));
                }
            }
        }
        if plain && !reorder {
            return Some(None);
        }
        let mut out = json!({LIST: entries});
        if reorder {
            out[REORDER] = true.into();
        }
        Some(Some(out))
    }

    /// An address or a JSON body without the secrets inside it, if it has any.
    fn blank_text(&mut self, text: &str) -> Option<String> {
        fn collect(value: &Value, name: &str, out: &mut Vec<(String, String)>) {
            match value {
                Value::Object(map) => map.iter().for_each(|(k, v)| collect(v, k, out)),
                Value::Array(list) => list.iter().for_each(|v| collect(v, name, out)),
                Value::String(s) if looks_like_secret(name, s) => {
                    out.push((name.to_owned(), Value::from(s.as_str()).to_string()));
                }
                _ => {}
            }
        }
        let mut found = Vec::new();
        let mut out = text.to_owned();
        if text.trim_start().starts_with(['{', '[']) {
            collect(&serde_json::from_str(text).ok()?, "", &mut found);
            for (_, literal) in &found {
                out = out.replace(literal, "\"\"");
            }
        } else if let (_, Some(query)) = super::shared::split_url(text) {
            for p in super::shared::parse_query(query) {
                if looks_like_secret(&p.key, &p.value) {
                    let pair = format!("{}={}", p.key, p.value);
                    out = out.replace(&pair, &format!("{}=", p.key));
                    found.push((p.key, p.value));
                }
            }
        }
        if found.is_empty() {
            return None;
        }
        self.secrets.extend(found.into_iter().map(|f| f.0));
        Some(out)
    }

    /// Without the values that are secrets.
    fn clean(&mut self, value: &Value, place: Place<'_>) -> Value {
        if self.verbatim {
            return value.clone();
        }
        match value {
            Value::Object(map) => {
                let own_name = map.get("key").and_then(Value::as_str).unwrap_or_default();
                let clean = |(k, v): (&String, &Value)| {
                    (k.clone(), self.clean(v, inside(place, k, own_name)))
                };
                Value::Object(map.iter().map(clean).collect())
            }
            Value::Array(list) => list.iter().map(|v| self.clean(v, place)).collect(),
            Value::Null | Value::Bool(_) => value.clone(),
            Value::String(_) | Value::Number(_) => {
                let text = scalar_text(value).unwrap_or_default();
                let secret = if place.auth {
                    !text.is_empty()
                        && !is_reference(&text)
                        && (secret_auth_param(place.name) || secret_name(place.name))
                } else {
                    looks_like_secret(place.name, &text)
                };
                if secret {
                    self.secrets.push(place.name.to_owned());
                    return Value::String(String::new());
                }
                let blank = match value {
                    Value::String(_)
                        if matches!(place.name, "raw" | "url" | "body" | "content") =>
                    {
                        self.blank_text(&text)
                    }
                    _ => None,
                };
                blank.map_or_else(|| value.clone(), Value::String)
            }
        }
    }
}

/// Place of the field `key` of an object which may be `{key: own_name, value}`.
fn inside<'a>(place: Place<'a>, key: &'a str, own_name: &'a str) -> Place<'a> {
    let own = matches!(key, "value" | "key" | "src") && !own_name.is_empty();
    Place {
        name: match key {
            "value" if own => own_name,
            // The name of a field is not its value.
            "key" if own => "",
            _ => key,
        },
        auth: place.auth || key == "auth",
    }
}

/// Equal, keys in the same order included.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|((ka, va), (kb, vb))| ka == kb && same(va, vb))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        _ => a == b,
    }
}

pub fn apply(ours: Value, patch: &Value) -> Value {
    let Some(patch) = patch.as_object() else {
        return ours;
    };
    if let Some(value) = patch.get(REPLACE) {
        let fits = patch.get(IS).and_then(Value::as_str) == Some(fingerprint(&ours).as_str());
        return if fits { value.clone() } else { ours };
    }
    if let Some(first) = patch.get(FIRST) {
        let mut list = vec![apply(ours, first)];
        if let Some(Value::Array(tail)) = patch.get(TAIL) {
            list.extend(tail.iter().cloned());
        }
        return Value::Array(list);
    }
    match (ours, patch.get(OBJECT), patch.get(LIST)) {
        (Value::Object(map), Some(Value::Object(parts)), _) => {
            Value::Object(apply_object(map, parts))
        }
        (Value::Array(list), _, Some(Value::Array(entries))) => {
            let reorder = patch.contains_key(REORDER);
            Value::Array(apply_list(list, entries, reorder))
        }
        (Value::Array(list), ..) if patch.contains_key(JOIN) && is_text_list(&list) => {
            joined(&list).into()
        }
        (Value::Object(map), ..) if patch.contains_key(RAW) && map.contains_key("raw") => {
            map.get("raw").cloned().unwrap_or_default()
        }
        (Value::String(text), ..) if patch.contains_key(CONTENT) => {
            let mut out = Map::from_iter([("content".to_owned(), Value::String(text))]);
            if let Some(Value::Object(rest)) = patch.get(CONTENT) {
                out.extend(rest.clone());
            }
            Value::Object(out)
        }
        (Value::Array(list), ..) => {
            let map = match patch.get(COLLAPSE) {
                Some(Value::Object(odd)) => collapse(&list, odd),
                _ => None,
            };
            match map {
                Some(map) => Value::Object(ordered(map, patch.get(KEYS))),
                None => Value::Array(list),
            }
        }
        (ours, ..) => ours,
    }
}

fn apply_object(mut map: Map<String, Value>, parts: &Map<String, Value>) -> Map<String, Value> {
    let part = |name: &str| parts.get(name).and_then(Value::as_object);
    for (key, hash) in part(REMOVE).into_iter().flatten() {
        if map.get(key).map(fingerprint).as_deref() == hash.as_str() && hash.is_string() {
            map.shift_remove(key);
        }
    }
    for (key, patch) in part(INNER).into_iter().flatten() {
        if let Some(value) = map.get_mut(key) {
            *value = apply(value.take(), patch);
        }
    }
    for (key, value) in part(ADD).into_iter().flatten() {
        if !map.contains_key(key) {
            map.insert(key.clone(), value.clone());
        }
    }
    ordered(map, parts.get(KEYS))
}

/// Those of `keys` first, in that order.
fn ordered(mut map: Map<String, Value>, keys: Option<&Value>) -> Map<String, Value> {
    let Some(Value::Array(keys)) = keys else {
        return map;
    };
    let mut out = Map::new();
    for key in keys.iter().filter_map(Value::as_str) {
        if let Some(value) = map.shift_remove(key) {
            out.insert(key.to_owned(), value);
        }
    }
    out.extend(map);
    out
}

fn apply_list(list: Vec<Value>, entries: &[Value], reorder: bool) -> Vec<Value> {
    let Some(ids) = identities(&list) else {
        return list;
    };
    let entry_id = |entry: &Value| {
        let id = entry.get(ID)?.as_array()?;
        let n = usize::try_from(id.get(1)?.as_u64()?).ok()?;
        Some((id.first()?.as_str()?.to_owned(), n))
    };
    // Elements of ours, each followed by those that came after it and only the file has.
    let mut head = Vec::new();
    let mut after: HashMap<(String, usize), Vec<Value>> = HashMap::new();
    let mut patches = HashMap::new();
    let mut order = Vec::new();
    for entry in entries {
        if let Some(id) = entry_id(entry) {
            patches.insert(id.clone(), &entry[INNER]);
            order.push(id);
        } else if let Some(value) = entry.get(ADD)
            // Now we have one with that name.
            && !name_of(value).is_some_and(|n| ids.iter().any(|id| id.0 == n))
        {
            match order.last() {
                Some(id) => after.entry(id.clone()).or_default().push(value.clone()),
                None => head.push(value.clone()),
            }
        }
    }
    let mut items: Vec<_> = ids.into_iter().zip(list).collect();
    if reorder {
        let rank: HashMap<_, usize> = order.iter().zip(0..).collect();
        // New ones go to the end.
        items.sort_by_key(|(id, _)| rank.get(id).copied().unwrap_or(usize::MAX));
    }
    let mut out = head;
    let mut left: Vec<Value> = Vec::new();
    for (id, value) in items {
        out.push(match patches.get(&id) {
            Some(patch) => apply(value, patch),
            None => value,
        });
        out.extend(after.remove(&id).unwrap_or_default());
    }
    // Their neighbour is gone, but they are still of the file.
    for id in &order {
        left.extend(after.remove(id).unwrap_or_default());
    }
    out.extend(left);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(ours: Value, theirs: Value) -> Value {
        let patch = diff(&mut Differ::default(), &ours, &theirs).expect("differs");
        let back = apply(ours, &patch);
        assert_eq!(back.to_string(), theirs.to_string(), "{patch}");
        patch
    }

    #[test]
    fn gives_the_original_back() {
        round(json!({"a": 1, "b": 2}), json!({"b": 2, "x": 1, "a": 3}));
        round(json!({"exec": ["a", "b"]}), json!({"exec": "a\nb"}));
        round(
            json!({"url": {"raw": "x", "host": []}}),
            json!({"url": "x"}),
        );
        round(
            json!({"d": "t"}),
            json!({"d": {"content": "t", "type": "text/markdown"}}),
        );
        round(
            json!([{"key": "a", "value": "1"}, {"key": "b", "value": "x"}]),
            json!({"a": 1, "b": "x"}),
        );
        round(
            json!({"type": "basic"}),
            json!([{"type": "basic", "id": 1}, {"type": "x"}]),
        );
        round(
            json!([{"key": "a", "value": "1"}, {"key": "a", "value": "2"}]),
            json!([{"key": "z"}, {"key": "a", "value": "1", "n": 1}, {"key": "a", "value": "2"}, {"key": "y"}]),
        );
        round(
            json!([{"listen": "prerequest"}, {"listen": "test"}]),
            json!([{"listen": "test"}, {"listen": "prerequest", "id": "x"}]),
        );
        round(json!([1, 2]), json!(null));
    }

    #[test]
    fn an_edited_part_is_not_brought_back() {
        let patch = round(
            json!({"url": {"raw": "a", "host": ["a"]}, "n": "1", "list": [{"key": "a", "value": "1"}]}),
            json!({"url": {"raw": "a", "host": "a"}, "n": 1, "list": [{"key": "a", "value": "1", "z": true}], "x": 1}),
        );
        assert_eq!(
            apply(
                json!({"url": {"raw": "b", "host": ["b"]}, "n": "2", "list": [{"key": "new", "value": ""}, {"key": "a", "value": "9"}]}),
                &patch
            ),
            json!({"url": {"raw": "b", "host": ["b"]}, "n": "2",
                "list": [{"key": "new", "value": ""}, {"key": "a", "value": "9", "z": true}], "x": 1})
        );
    }

    #[test]
    fn a_map_becomes_a_list_when_it_no_longer_fits() {
        let patch = round(json!([{"key": "a", "value": "1"}]), json!({"a": "1"}));
        let repeated = json!([{"key": "a", "value": "1"}, {"key": "a", "value": "2"}]);
        assert_eq!(apply(repeated.clone(), &patch), repeated);
    }

    #[test]
    fn secrets_are_never_in_the_patch() {
        let mut differ = Differ::default();
        let patch = diff(
            &mut differ,
            &json!({"auth": {"type": "basic", "basic": [{"key": "password", "value": "123456"}]}}),
            &json!({
                "auth": {"type": "basic", "basic": [{"key": "password", "value": 123456}],
                    "bearer": [{"key": "token", "value": "hunter2"}], "oauth2": {"clientSecret": "hunter2"}},
                "originalRequest": {"header": [{"key": "Authorization", "value": "Bearer hunter2"}]},
                "certificate": {"passphrase": "hunter2", "name": "x"}
            }),
        )
        .expect("differs");
        let text = patch.to_string();
        assert!(
            !text.contains("hunter2") && !text.contains("123456"),
            "{text}"
        );
        assert_eq!(differ.secrets.len(), 5, "{:?}", differ.secrets);
    }

    #[test]
    fn nor_inside_addresses_and_bodies() {
        let mut differ = Differ::default();
        let example = json!({"originalRequest": {
            "url": {"raw": "https://x/a?page=1&api_key=hunter2hunter2", "query": [{"key": "api_key", "value": "hunter2hunter2"}]},
            "body": {"mode": "raw", "raw": "{\n \"password\": \"hunter2\",\n \"n\": 1}"},
        }});
        let patch = diff(&mut differ, &json!({}), &example).expect("differs");
        let text = patch.to_string();
        assert!(!text.contains("hunter2"), "{text}");
        assert!(
            text.contains("page=1&api_key=") && text.contains("\\\"n\\\": 1"),
            "{text}"
        );
    }
}
