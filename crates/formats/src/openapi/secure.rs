//! Authentication of requests to security schemes.
use super::EXTRA;
use crate::assemble::{object, text};
use crate::fill::Values;
use portopus_core::api::{ApiAuth, ApiAuthKind};
use serde_json::{Map, Value, json};

/// `components.securitySchemes`, without repeating an equal one.
pub(super) struct Schemes {
    pub all: Map<String, Value>,
}

impl Schemes {
    fn add(&mut self, name: &str, definition: Value) -> String {
        if let Some((k, _)) = self.all.iter().find(|(_, v)| **v == definition) {
            return k.clone();
        }
        let mut free = name.to_owned();
        let mut n = 2;
        while self.all.contains_key(&free) {
            free = format!("{name}{n}");
            n += 1;
        }
        self.all.insert(free.clone(), definition);
        free
    }

    /// `security` for an authentication; `Err` has the name of what does not exist in OpenAPI.
    pub fn security(&mut self, auth: &ApiAuth, values: &Values) -> Result<Value, &'static str> {
        let get = |k: &str| {
            let v = auth
                .params
                .get(k)
                .map(|v| v.value.as_str())
                .unwrap_or_default();
            values.fill(v).unwrap_or_default()
        };
        let (name, definition) = match auth.kind {
            ApiAuthKind::Inherit | ApiAuthKind::None => return Ok(json!([])),
            ApiAuthKind::Basic => ("basicAuth", json!({"type": "http", "scheme": "basic"})),
            ApiAuthKind::Digest => ("digestAuth", json!({"type": "http", "scheme": "digest"})),
            ApiAuthKind::Bearer => ("bearerAuth", json!({"type": "http", "scheme": "bearer"})),
            ApiAuthKind::Jwt => (
                "bearerAuth",
                json!({"type": "http", "scheme": "bearer", "bearerFormat": "JWT"}),
            ),
            ApiAuthKind::ApiKey => {
                let place = if get("in") == "query" {
                    "query"
                } else {
                    "header"
                };
                let key = match get("key") {
                    k if k.is_empty() => "X-API-Key".to_owned(),
                    k => k,
                };
                (
                    "apiKeyAuth",
                    json!({"type": "apiKey", "in": place, "name": key}),
                )
            }
            ApiAuthKind::Oauth2 => {
                if let Some(url) = auth
                    .extra
                    .get(EXTRA)
                    .map(|e| text(e, "openIdConnectUrl"))
                    .filter(|u| !u.is_empty())
                {
                    let name = self.add(
                        "openId",
                        json!({"type": "openIdConnect", "openIdConnectUrl": url}),
                    );
                    return Ok(json!([{name: scopes(&get("scope"))}]));
                }
                let name = self.oauth2(&get);
                return Ok(json!([{name: scopes(&get("scope"))}]));
            }
            ApiAuthKind::Unsupported => {
                let Some(e) = auth.extra.get(EXTRA) else {
                    return Err("unsupported");
                };
                let definition = e.get("definition").cloned().unwrap_or_default();
                if !definition.is_object() {
                    return Err("unsupported");
                }
                let name = self.add(text(e, "scheme"), definition);
                return Ok(json!([{name: []}]));
            }
            ApiAuthKind::Oauth1 => return Err("oauth1"),
            ApiAuthKind::AwsV4 => return Err("awsv4"),
            ApiAuthKind::Hawk => return Err("hawk"),
            ApiAuthKind::Ntlm => return Err("ntlm"),
        };
        let name = self.add(name, definition);
        Ok(json!([{name: []}]))
    }

    fn oauth2(&mut self, get: &dyn Fn(&str) -> String) -> String {
        let grant = get("grant_type");
        let (name, needs_auth, needs_token) = match grant.as_str() {
            "client_credentials" => ("clientCredentials", false, true),
            "password_credentials" => ("password", false, true),
            "implicit" => ("implicit", true, false),
            // 3.1 has no flow for devices.
            _ => ("authorizationCode", true, true),
        };
        let mut flow = Map::new();
        if needs_auth {
            flow.insert("authorizationUrl".into(), get("authUrl").into());
        }
        if needs_token {
            flow.insert("tokenUrl".into(), get("accessTokenUrl").into());
        }
        if !get("refreshTokenUrl").is_empty() {
            flow.insert("refreshUrl".into(), get("refreshTokenUrl").into());
        }
        let list: Map<String, Value> = scopes(&get("scope"))
            .into_iter()
            .map(|s| (s, "".into()))
            .collect();
        flow.insert("scopes".into(), Value::Object(list.clone()));
        // Requests that only differ in the scopes use the same scheme.
        let same = self.all.iter_mut().find(|(_, v)| {
            let old = v.get("flows").and_then(|f| f.get(name));
            old.is_some_and(|old| {
                ["authorizationUrl", "tokenUrl", "refreshUrl"]
                    .iter()
                    .all(|k| old.get(*k) == flow.get(*k))
            })
        });
        if let Some((key, v)) = same {
            if let Some(Value::Object(known)) = v.pointer_mut(&format!("/flows/{name}/scopes")) {
                for (k, about) in list {
                    known.entry(k).or_insert(about);
                }
            }
            return key.clone();
        }
        let flows = Value::Object(object([(name, Value::Object(flow))]));
        self.add("oauth2", json!({"type": "oauth2", "flows": flows}))
    }
}

fn scopes(text: &str) -> Vec<String> {
    text.split([' ', ','])
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
