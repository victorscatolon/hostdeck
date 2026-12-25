//! Moves what the user types in secret fields to `Secret` records, and finds those that nothing uses
//! any more.
use hostdeck_core::api::*;
use hostdeck_core::{ErrorCode, Result, Secret};
use hostdeck_store::{ApiRecord, Store, is_local_secret, local_secret_id};
use std::collections::{HashMap, HashSet};

/// A field that may be secret.
pub struct Slot<'a> {
    /// The same field in another version of the record has the same place.
    pub place: String,
    pub secret: bool,
    pub value: &'a mut ApiValue,
}

fn variables<'a>(out: &mut Vec<Slot<'a>>, list: &'a mut [ApiVariable]) {
    out.extend(list.iter_mut().map(|v| Slot {
        place: format!("var:{}", v.key),
        secret: v.secret,
        value: &mut v.value,
    }));
}
fn auth<'a>(out: &mut Vec<Slot<'a>>, auth: &'a mut ApiAuth) {
    out.extend(auth.params.iter_mut().map(|(name, value)| Slot {
        place: format!("auth:{name}"),
        secret: secret_auth_param(name),
        value,
    }));
}

/// Fields of a record of the collection. Those of an [`ApiLocal`] are handled one by one.
pub fn slots(record: &mut ApiRecord) -> Vec<Slot<'_>> {
    let mut out = Vec::new();
    match record {
        ApiRecord::Collection(r) => {
            variables(&mut out, &mut r.variables);
            auth(&mut out, &mut r.auth);
            out.extend(r.client_certs.iter_mut().map(|c| Slot {
                place: format!("cert:{}", c.host),
                secret: true,
                value: &mut c.passphrase,
            }));
        }
        ApiRecord::Folder(r) => {
            variables(&mut out, &mut r.variables);
            auth(&mut out, &mut r.auth);
        }
        ApiRecord::Request(r) => auth(&mut out, &mut r.auth),
        ApiRecord::Environment(r) => variables(&mut out, &mut r.variables),
        ApiRecord::Example(_) | ApiRecord::Spec(_) | ApiRecord::Local(_) => {}
    }
    out
}

/// Ids of the secrets a record uses, drafts and local values included.
pub fn used(record: &ApiRecord) -> HashSet<String> {
    let mut out = HashSet::new();
    if let ApiRecord::Local(local) = record {
        for value in local.values.values().flat_map(|v| v.values()) {
            out.extend(value.secret_id.clone());
        }
        if let Some(link) = &local.link {
            out.extend(link.secrets.values().filter_map(|v| v.secret_id.clone()));
            out.extend(used(&ApiRecord::Collection(link.collection.clone())));
        }
        for draft in local.drafts.values() {
            out.extend(request_secrets(draft));
        }
        return out;
    }
    let mut copy = record.clone();
    out.extend(
        slots(&mut copy)
            .into_iter()
            .filter_map(|s| s.value.secret_id.clone()),
    );
    out
}

pub fn request_secrets(request: &ApiRequest) -> impl Iterator<Item = String> + '_ {
    let values = request.auth.params.values();
    values.filter_map(|v| v.secret_id.clone())
}

/// Text that is replaced when sending, so it is not a secret itself.
pub fn has_variable(text: &str) -> bool {
    text.find("{{").is_some_and(|at| text[at..].contains("}}"))
}

/// Who a record belongs to decides where its secrets may go.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// Record that syncs.
    Shared,
    /// Draft or value of this computer.
    Local,
}

pub struct Settler<'a> {
    store: &'a Store,
    /// To write together with the records.
    pub secrets: Vec<(String, Secret)>,
}

impl<'a> Settler<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self {
            store,
            secrets: Vec::new(),
        }
    }

    fn new_id(owner: Owner) -> String {
        match owner {
            Owner::Shared => hostdeck_core::new_id(),
            Owner::Local => local_secret_id(),
        }
    }

    async fn read(&self, id: &str) -> Result<Option<Secret>> {
        if let Some((_, value)) = self.secrets.iter().rev().find(|(i, _)| i == id) {
            return Ok(Some(value.clone()));
        }
        match self.store.secret_get(id).await {
            Ok(value) => Ok(Some(value)),
            Err(e) if e.code == ErrorCode::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Leaves one value ready to be saved. `previous` is the id this field had, which is reused so
    /// that two devices changing it meet in the same record.
    pub async fn value(
        &mut self,
        value: &mut ApiValue,
        secret: bool,
        previous: Option<String>,
        owned: &HashSet<String>,
        taken: &mut HashSet<String>,
        owner: Owner,
    ) -> Result<()> {
        if value.credential.is_some() {
            value.value.clear();
            value.secret_id = None;
            return Ok(());
        }
        if !secret && value.secret_id.is_none() {
            return Ok(());
        }
        let reusable = |id: &String| owner == Owner::Local || !is_local_secret(id);
        if has_variable(&value.value) {
            value.secret_id = None;
            return Ok(());
        }
        let content = if !value.value.is_empty() {
            Secret::new(std::mem::take(&mut value.value))
        } else {
            let Some(id) = value.secret_id.clone() else {
                return Ok(());
            };
            if owned.contains(&id) && reusable(&id) && taken.insert(id.clone()) {
                return Ok(());
            }
            // Copied from another record, or moved from a draft: each one has its own.
            match self.read(&id).await? {
                Some(content) => content,
                // Not here yet: secrets may be left out of the sync.
                None if reusable(&id) => return Ok(()),
                None => {
                    value.secret_id = None;
                    return Ok(());
                }
            }
        };
        let id = previous
            .filter(|id| reusable(id) && (owner == Owner::Shared || is_local_secret(id)))
            .filter(|id| !taken.contains(id))
            .unwrap_or_else(|| Self::new_id(owner));
        taken.insert(id.clone());
        self.secrets.push((id.clone(), content));
        value.secret_id = Some(id);
        Ok(())
    }

    /// `old` is the saved version. `owned` are other ids that may stay where they are.
    pub async fn record(
        &mut self,
        record: &mut ApiRecord,
        old: Option<&ApiRecord>,
        owned: HashSet<String>,
        owner: Owner,
    ) -> Result<()> {
        let mut places: HashMap<String, String> = HashMap::new();
        let mut owned = owned;
        if let Some(old) = old {
            let mut copy = old.clone();
            for slot in slots(&mut copy) {
                if let Some(id) = &slot.value.secret_id {
                    owned.insert(id.clone());
                    places.insert(slot.place, id.clone());
                }
            }
        }
        // First those that stay, so that a new value does not take the id of one of them.
        let kept: HashSet<String> = slots(record)
            .into_iter()
            .filter(|s| s.value.value.is_empty())
            .filter_map(|s| s.value.secret_id.clone())
            .collect();
        places.retain(|_, id| !kept.contains(id));
        let mut taken = HashSet::new();
        for slot in slots(record) {
            let previous = places.get(&slot.place).cloned();
            self.value(slot.value, slot.secret, previous, &owned, &mut taken, owner)
                .await?;
        }
        Ok(())
    }
}

/// Masks texts that are shown or kept: the console, the history and the errors.
#[derive(Clone, Default)]
pub struct Mask(Vec<Secret>);

/// Shorter values would hide ordinary text.
const MASK_MIN: usize = 4;
pub const MASKED: &str = "***";

impl Mask {
    pub fn new(values: impl IntoIterator<Item = Secret>) -> Self {
        let mut all: Vec<Secret> = Vec::new();
        for value in values {
            let text = value.expose();
            if text.len() < MASK_MIN {
                continue;
            }
            // As it appears inside a JSON text and in an address.
            let json = serde_json::to_string(text).unwrap_or_default();
            let json = json.get(1..json.len().saturating_sub(1)).unwrap_or(text);
            for form in [json, &percent(text), &percent(text).replace("%20", "+")] {
                if form != text {
                    all.push(Secret::new(form));
                }
            }
            all.push(value);
        }
        // The longest first: one value may contain another.
        all.sort_by(|a, b| {
            let key = |s: &Secret| std::cmp::Reverse(s.expose().len());
            key(a).cmp(&key(b)).then_with(|| a.expose().cmp(b.expose()))
        });
        all.dedup();
        Self(all)
    }
    pub fn text(&self, text: &mut String) {
        for secret in &self.0 {
            if text.contains(secret.expose()) {
                *text = text.replace(secret.expose(), MASKED);
            }
        }
    }
    pub fn headers(&self, headers: &mut [ApiHeader]) {
        for header in headers {
            if secret_header(&header.name) {
                header.value = MASKED.into();
            } else {
                self.text(&mut header.value);
            }
        }
    }
    pub fn sent(&self, sent: &mut ApiSent) {
        self.text(&mut sent.url);
        self.headers(&mut sent.headers);
        if let Some(body) = &mut sent.body {
            self.text(body);
        }
    }
    pub fn log(&self, log: &mut ApiLog) {
        self.text(&mut log.text);
        if let Some(sent) = &mut log.request {
            self.sent(sent);
        }
    }
}

/// Everything but the unreserved characters.
pub fn percent(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Headers whose value is a credential.
pub fn secret_header(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    matches!(
        name.as_str(),
        "authorization"
            | "proxy-authorization"
            | "cookie"
            | "set-cookie"
            | "x-api-key"
            | "api-key"
            | "apikey"
            | "x-auth-token"
            | "x-access-token"
            | "x-csrf-token"
            | "x-xsrf-token"
            | "x-amz-security-token"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_hidden_in_every_form_it_takes() {
        let mask = Mask::new([
            Secret::new("p@ss \"word\""),
            Secret::new("p@ss"),
            Secret::new("abc"),
        ]);
        let mut text = String::from(
            r#"raw p@ss "word" json {"a":"p@ss \"word\""} url ?a=p%40ss%20%22word%22 form p%40ss+%22word%22 short abc"#,
        );
        mask.text(&mut text);
        assert_eq!(
            text,
            r#"raw *** json {"a":"***"} url ?a=*** form *** short abc"#
        );
        let mut sent = ApiSent {
            headers: vec![ApiHeader {
                name: "X-Api-Key".into(),
                value: "abc".into(),
            }],
            ..ApiSent::default()
        };
        mask.sent(&mut sent);
        assert_eq!(sent.headers[0].value, "***");
    }

    #[test]
    fn variables_are_recognised() {
        assert!(has_variable("Bearer {{token}}"));
        assert!(!has_variable("{{open"));
        assert!(!has_variable("}} {{"));
    }
}
