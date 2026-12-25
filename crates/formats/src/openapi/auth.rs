//! Security schemes to the authentication of a request. Credentials become variables, so that a
//! scheme used in several places is filled once.
use super::refs::Resolver;
use crate::assemble::{Assembly, fields, object, row, text};
use hostdeck_core::api::{
    ApiAuth, ApiAuthKind, ApiNoteCode, ApiNoteLevel, ApiParam, ApiValue, ApiVariable,
};
use serde_json::Value;

/// What a list of requirements asks for. `rows` are the ones that do not fit in the authentication.
#[derive(Debug, Clone, Default)]
pub(super) struct Secured {
    pub auth: ApiAuth,
    pub headers: Vec<ApiParam>,
    pub query: Vec<ApiParam>,
    /// `name={{variable}}`
    pub cookies: Vec<String>,
}

fn none() -> Secured {
    Secured {
        auth: ApiAuth {
            kind: ApiAuthKind::None,
            ..ApiAuth::default()
        },
        ..Secured::default()
    }
}

/// `security` of the document or of an operation.
pub(super) fn read(refs: &Resolver, security: &Value, place: &str, out: &mut Assembly) -> Secured {
    let options: Vec<&Value> = security.as_array().into_iter().flatten().collect();
    // Any one of them is enough: the first with a scheme we can send.
    let named = |o: &&&Value| o.as_object().is_some_and(|o| !o.is_empty());
    let usable = |o: &&&Value| {
        named(o)
            && o.as_object()
                .into_iter()
                .flatten()
                .all(|(name, _)| supported(refs.at(scheme(refs, name))))
    };
    let Some(chosen) = options
        .iter()
        .find(usable)
        .or_else(|| options.iter().find(named))
    else {
        return none();
    };
    let mut done = none();
    for (name, scopes) in chosen.as_object().into_iter().flatten() {
        let s = refs.at(scheme(refs, name));
        one(name, s, scopes, place, &mut done, out);
    }
    done
}

fn scheme<'a>(refs: &Resolver<'a>, name: &str) -> &'a Value {
    let found = refs
        .root
        .get("components")
        .and_then(|c| c.get("securitySchemes"))
        .and_then(|s| s.get(name));
    // From 3.2 on the name can also be a reference.
    found.or_else(|| refs.find(name)).unwrap_or(&Value::Null)
}

fn supported(s: &Value) -> bool {
    match text(s, "type") {
        "http" => matches!(
            text(s, "scheme").to_ascii_lowercase().as_str(),
            "basic" | "bearer" | "digest"
        ),
        "apiKey" | "oauth2" | "openIdConnect" => true,
        _ => false,
    }
}

/// Name of a variable: only what every tool accepts between `{{` and `}}`.
pub(super) fn variable_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        "auth".into()
    } else {
        clean
    }
}

fn credential(out: &mut Assembly, name: String, secret: bool, description: &str) -> String {
    let used = format!("{{{{{name}}}}}");
    out.variable(ApiVariable {
        key: name,
        secret,
        enabled: true,
        description: description.into(),
        ..ApiVariable::default()
    });
    used
}

fn one(name: &str, s: &Value, scopes: &Value, place: &str, done: &mut Secured, out: &mut Assembly) {
    let base = variable_name(name);
    let about = text(s, "description");
    let kind = text(s, "type");
    let way = text(s, "scheme").to_ascii_lowercase();
    let free = done.auth.kind == ApiAuthKind::None;
    if kind == "apiKey" {
        let value = credential(out, base, true, about);
        let key = text(s, "name");
        match text(s, "in") {
            "cookie" => done.cookies.push(format!("{key}={value}")),
            place if free => {
                done.auth = auth(
                    ApiAuthKind::ApiKey,
                    [
                        ("key", key.into()),
                        ("value", value),
                        (
                            "in",
                            if place == "query" { "query" } else { "header" }.into(),
                        ),
                    ],
                );
            }
            "query" => done.query.push(row(key, value, true)),
            _ => done.headers.push(row(key, value, true)),
        }
        return;
    }
    if !free {
        // Only one authentication fits in a request.
        if kind == "http" && way == "bearer" && done.auth.kind != ApiAuthKind::Bearer {
            let value = credential(out, base, true, about);
            done.headers
                .push(row("Authorization", format!("Bearer {value}"), true));
        } else {
            out.note(
                ApiNoteLevel::Lossy,
                ApiNoteCode::UnsupportedAuth,
                place,
                name,
            );
        }
        return;
    }
    match (kind, way.as_str()) {
        ("http", "bearer") => {
            let token = credential(out, base, true, about);
            done.auth = auth(ApiAuthKind::Bearer, [("token", token)]);
        }
        ("http", "basic" | "digest") => {
            let user = credential(out, format!("{base}Username"), false, about);
            let password = credential(out, format!("{base}Password"), true, about);
            let kind = match way.as_str() {
                "basic" => ApiAuthKind::Basic,
                _ => ApiAuthKind::Digest,
            };
            done.auth = auth(kind, [("username", user), ("password", password)]);
        }
        ("oauth2", _) => done.auth = oauth2(&base, s, scopes, about, out),
        ("openIdConnect", _) => {
            // Its addresses are in a document that only the server has.
            let mut a = oauth2(
                &base,
                &serde_json::json!({"flows": {"authorizationCode": {}}}),
                scopes,
                about,
                out,
            );
            a.extra = object([(
                "openapi",
                Value::Object(object([(
                    "openIdConnectUrl",
                    text(s, "openIdConnectUrl").into(),
                )])),
            )]);
            done.auth = a;
            out.note(
                ApiNoteLevel::Lossy,
                ApiNoteCode::UnsupportedAuth,
                place,
                format!("{name} (openIdConnect)"),
            );
        }
        // The certificate is chosen in the settings of the collection.
        ("mutualTLS", _) => out.note(
            ApiNoteLevel::Info,
            ApiNoteCode::UnsupportedAuth,
            place,
            format!("{name} (mutualTLS)"),
        ),
        _ => {
            done.auth = ApiAuth {
                kind: ApiAuthKind::Unsupported,
                extra: object([(
                    "openapi",
                    Value::Object(object([("scheme", name.into()), ("definition", s.clone())])),
                )]),
                ..ApiAuth::default()
            };
            let what = if way.is_empty() { kind } else { &way };
            out.note(
                ApiNoteLevel::Lossy,
                ApiNoteCode::UnsupportedAuth,
                place,
                format!("{name} ({what})"),
            );
        }
    }
}

pub(super) fn auth<const N: usize>(kind: ApiAuthKind, params: [(&str, String); N]) -> ApiAuth {
    ApiAuth {
        kind,
        params: params
            .into_iter()
            .map(|(k, v)| (k.to_owned(), ApiValue::plain(v)))
            .collect(),
        ..ApiAuth::default()
    }
}

fn oauth2(base: &str, s: &Value, scopes: &Value, about: &str, out: &mut Assembly) -> ApiAuth {
    const FLOWS: [(&str, &str); 5] = [
        ("authorizationCode", "authorization_code"),
        ("clientCredentials", "client_credentials"),
        ("password", "password_credentials"),
        ("deviceAuthorization", "device_code"),
        ("implicit", "implicit"),
    ];
    let flows = s.get("flows").unwrap_or(&Value::Null);
    let (flow, grant) = FLOWS
        .iter()
        .find_map(|(k, grant)| flows.get(k).map(|f| (f, *grant)))
        .unwrap_or((&Value::Null, "authorization_code"));
    let mut wanted: Vec<&str> = scopes
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if wanted.is_empty() {
        wanted = fields(flow, "scopes").map(|(k, _)| k.as_str()).collect();
    }
    let mut a = auth(
        ApiAuthKind::Oauth2,
        [
            ("grant_type", grant.into()),
            ("scope", wanted.join(" ")),
            ("addTokenTo", "header".into()),
            (
                "clientId",
                credential(out, format!("{base}ClientId"), false, about),
            ),
        ],
    );
    let mut put = |k: &str, v: String| {
        if !v.is_empty() {
            a.params.insert(k.into(), ApiValue::plain(v));
        }
    };
    put("accessTokenUrl", text(flow, "tokenUrl").into());
    put("authUrl", text(flow, "authorizationUrl").into());
    put("refreshTokenUrl", text(flow, "refreshUrl").into());
    put("deviceAuthUrl", text(flow, "deviceAuthorizationUrl").into());
    if grant != "implicit" {
        put(
            "clientSecret",
            credential(out, format!("{base}ClientSecret"), true, about),
        );
    }
    if grant == "password_credentials" {
        put(
            "username",
            credential(out, format!("{base}Username"), false, about),
        );
        put(
            "password",
            credential(out, format!("{base}Password"), true, about),
        );
    }
    a
}
