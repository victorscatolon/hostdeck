//! "Copy as code" and requests described by a command.
use super::files::clear_paths;
use super::{Api, blocking};
use crate::build;
use crate::secrets::percent;
use crate::vars::Resolver;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hostdeck_core::api::*;
use hostdeck_core::{Error, ErrorCode, Result};
use hostdeck_formats::Document;
use hostdeck_formats::codegen::{self, CodeBody, CodePart, CodePartContent, CodeRequest};
use hostdeck_http::{Auth, Body, PartContent};

const HIDDEN: &str = "***";

fn add_query(url: &mut String, key: &str, value: &str) {
    let at = url.find('#').unwrap_or(url.len());
    let mark = if url[..at].contains('?') { '&' } else { '?' };
    let value = match value {
        HIDDEN => HIDDEN.to_owned(),
        value => percent(value),
    };
    url.insert_str(at, &format!("{mark}{}={value}", percent(key)));
}

/// Puts the authentication where the code can send it.
fn authenticate(auth: &Auth, reveal: bool, out: &mut CodeRequest) -> Result<()> {
    let param = |name: &str| auth.params.get(name).map_or("", |v| v.expose()).trim();
    let mut header = |name: &str, value: String| {
        // The one written by the user wins, as when sending.
        if !out
            .headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case(name))
        {
            out.headers.push((name.to_owned(), value));
        }
    };
    match auth.kind {
        ApiAuthKind::None | ApiAuthKind::Inherit => {}
        ApiAuthKind::Basic => {
            let value = |name: &str| auth.params.get(name).map_or("", |v| v.expose());
            let pair = format!("{}:{}", value("username"), value("password"));
            let text = match reveal {
                true => STANDARD.encode(pair),
                false => HIDDEN.to_owned(),
            };
            header("Authorization", format!("Basic {text}"));
        }
        ApiAuthKind::Bearer => {
            if !param("token").is_empty() {
                header("Authorization", format!("Bearer {}", param("token")));
            }
        }
        ApiAuthKind::ApiKey => match param("key") {
            "" => return Err(Error::invalid("the API key has no name")),
            key if param("in") == "query" => add_query(&mut out.url, key, param("value")),
            key => header(key, param("value").to_owned()),
        },
        ApiAuthKind::Oauth2 => {
            let token = param("accessToken");
            if token.is_empty() {
                return Err(Error::new(
                    ErrorCode::AuthFailed,
                    "there is no OAuth 2.0 token yet",
                ));
            }
            if param("addTokenTo") == "queryParams" {
                add_query(&mut out.url, "access_token", token);
            } else {
                let prefix = match auth.params.contains_key("headerPrefix") {
                    true => param("headerPrefix"),
                    false => "Bearer",
                };
                let value = format!("{prefix} {token}").trim().to_owned();
                header("Authorization", value);
            }
        }
        _ => {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "this authentication is calculated for each request, so it does not fit in code",
            )
            .with_detail("signedAuth"));
        }
    }
    Ok(())
}

fn body(body: Body) -> CodeBody {
    match body {
        Body::None => CodeBody::None,
        Body::Bytes(bytes) => CodeBody::Text(String::from_utf8_lossy(&bytes).into_owned()),
        Body::File(path) => CodeBody::File(path.to_string_lossy().into_owned()),
        Body::Form(parts) => {
            let parts = parts.into_iter().map(|part| CodePart {
                name: part.name,
                content_type: part.content_type,
                content: match part.content {
                    PartContent::Text(text) => CodePartContent::Text(text),
                    PartContent::File(path) => {
                        CodePartContent::File(path.to_string_lossy().into_owned())
                    }
                },
            });
            CodeBody::Multipart(parts.collect())
        }
    }
}

impl Api {
    pub fn code_targets(&self) -> Vec<ApiCodeTarget> {
        codegen::targets()
    }

    /// Nothing is sent and no file is read. Without `secrets`, their values are `***`.
    pub async fn code(&self, call: &ApiCall, target: &str, secrets: bool) -> Result<String> {
        let context = self.context(call).await?;
        let request = &context.request;
        if request.kind != ApiRequestKind::Http {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "only HTTP requests can be copied as code",
            ));
        }
        let vars = context.variables();
        let mut vars = Resolver::new(&self.0.store, &vars, secrets);
        let encoded = context.settings.encode_url.unwrap_or(true);
        let ready = build::request(&mut vars, request, &context.auth, encoded).await?;
        let mut out = CodeRequest {
            method: ready.method,
            url: ready.url,
            headers: ready.headers,
            body: body(ready.body),
        };
        if request.body.mode == ApiBodyMode::UrlEncoded {
            let mut fields = Vec::new();
            for field in request.body.url_encoded.iter().filter(|f| f.enabled) {
                fields.push((vars.text(&field.key).await?, vars.text(&field.value).await?));
            }
            out.body = CodeBody::UrlEncoded(fields);
        }
        authenticate(&ready.auth, secrets, &mut out)?;
        codegen::generate(target, &out)
    }

    /// `None` when the text is not a cURL command.
    pub async fn parse_curl(&self, text: &str) -> Result<Option<ApiRequest>> {
        self.ready().await?;
        let text = text.to_owned();
        blocking(move || {
            let Some(request) = hostdeck_formats::curl::parse(&text).transpose()? else {
                return Ok(None);
            };
            // A command copied from a page must not choose a file of this computer.
            let mut doc = Document {
                requests: vec![request],
                ..Document::default()
            };
            clear_paths(&mut doc);
            Ok(doc.requests.pop())
        })
        .await
    }
}
