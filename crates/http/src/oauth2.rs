//! Obtains OAuth 2.0 tokens. Everything goes through the engine, so also through a host or a proxy.
//!
//! Parameters, with the names of the Postman format:
//! - `grant_type`: "authorization_code" (default), "authorization_code_with_pkce",
//!   "client_credentials", "password_credentials" or "device_code";
//! - `authUrl`, `accessTokenUrl`, `refreshTokenUrl`, `deviceAuthUrl`, `clientId`, `clientSecret`,
//!   `scope`, `state`, `username`, `password`, `audience`, `resource`, `refreshToken`;
//! - `redirect_uri`: on this computer; without one, a free port of `127.0.0.1`;
//! - `client_authentication`: "header" (default) or "body";
//! - `challengeAlgorithm`: "S256" (default) or "plain", and `code_verifier`;
//! - `authRequestParams`, `tokenRequestParams`, `refreshRequestParams`: JSON arrays of
//!   `{"key", "value", "enabled", "send_as"}`, with "request_body", "request_header" or "request_url".
use crate::address::{Target, encode_component, encode_form};
use crate::mask::Masks;
use crate::payload::random;
use crate::{Body, Engine, Options, Quiet, Request};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use portopus_core::api::ApiAuthKind;
use portopus_core::{Error, ErrorCode, Result, Secret};
use serde::Deserialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

/// For the user to finish in the browser.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_REDIRECT_REQUEST: usize = 64 << 10;

pub type Params = BTreeMap<String, Secret>;
/// Opens an address in the browser of the system, never in a window of the app.
pub type Open<'a> = &'a (dyn Fn(&str) -> Result<()> + Send + Sync);

#[derive(Debug, Clone)]
pub struct Token {
    pub access: Secret,
    pub refresh: Option<Secret>,
    /// Milliseconds since 1970.
    pub expires_at: Option<u64>,
    /// "Bearer", as the server says.
    pub kind: String,
}

/// What the user types in another device or in the browser.
#[derive(Debug, Clone)]
pub struct DeviceCode {
    pub user_code: String,
    pub verification_url: String,
    /// Milliseconds since 1970.
    pub expires_at: u64,
}

/// `on_code` is only called in the device flow, right before `open`.
pub async fn token(
    engine: &Engine,
    params: &Params,
    options: &Options,
    open: Open<'_>,
    on_code: &(dyn Fn(&DeviceCode) + Send + Sync),
    cancel: &CancellationToken,
) -> Result<Token> {
    let flow = Flow::new(engine, params, options, cancel);
    let work = async {
        match flow.get("grant_type").unwrap_or("authorization_code") {
            "client_credentials" => {
                flow.token(&[("grant_type", "client_credentials")], true)
                    .await
            }
            "password_credentials" | "password" => {
                flow.token(
                    &[
                        ("grant_type", "password"),
                        ("username", flow.get("username").unwrap_or_default()),
                        ("password", flow.raw("password")),
                    ],
                    true,
                )
                .await
            }
            "authorization_code" => flow.browser(open, false).await,
            "authorization_code_with_pkce" => flow.browser(open, true).await,
            "device_code" | "urn:ietf:params:oauth:grant-type:device_code" => {
                flow.device(open, on_code).await
            }
            _ => Err(Error::new(
                ErrorCode::Unsupported,
                "this OAuth 2.0 grant type is not supported",
            )),
        }
    };
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Error::cancelled()),
        result = work => result.map_err(|e| flow.masks.error(e)),
    }
}

/// Exchanges `refreshToken`. The answer keeps the old one if the server does not send another.
pub async fn refresh(
    engine: &Engine,
    params: &Params,
    options: &Options,
    cancel: &CancellationToken,
) -> Result<Token> {
    let flow = Flow::new(engine, params, options, cancel);
    let old = flow
        .get("refreshToken")
        .ok_or_else(|| Error::new(ErrorCode::AuthFailed, "there is no refresh token"))?;
    let url = flow
        .get("refreshTokenUrl")
        .or_else(|| flow.get("accessTokenUrl"))
        .ok_or_else(|| Error::invalid("the address of the token is missing"))?;
    let fields = [("grant_type", "refresh_token"), ("refresh_token", old)];
    let work = flow.request(url, &fields, "refreshRequestParams", true);
    let mut token = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Error::cancelled()),
        result = work => result.and_then(read_token).map_err(|e| flow.masks.error(e))?,
    };
    token.refresh.get_or_insert_with(|| Secret::new(old));
    Ok(token)
}

struct Flow<'a> {
    engine: &'a Engine,
    params: &'a Params,
    options: &'a Options,
    cancel: &'a CancellationToken,
    masks: Masks,
}

#[derive(Deserialize)]
#[serde(default)]
struct Extra {
    key: String,
    value: String,
    enabled: bool,
    send_as: String,
}
impl Default for Extra {
    fn default() -> Self {
        Self {
            key: String::new(),
            value: String::new(),
            enabled: true,
            send_as: String::new(),
        }
    }
}

impl<'a> Flow<'a> {
    fn new(
        engine: &'a Engine,
        params: &'a Params,
        options: &'a Options,
        cancel: &'a CancellationToken,
    ) -> Self {
        let mut masks = Masks::default();
        crate::auth::mask(
            &crate::Auth {
                kind: ApiAuthKind::Oauth2,
                params: params.clone(),
            },
            &mut masks,
        );
        Self {
            engine,
            params,
            options,
            cancel,
            masks,
        }
    }

    fn raw(&self, name: &str) -> &'a str {
        self.params.get(name).map_or("", |v| v.expose())
    }

    fn get(&self, name: &str) -> Option<&'a str> {
        Some(self.raw(name).trim()).filter(|v| !v.is_empty())
    }

    fn extra(&self, name: &str) -> Result<Vec<Extra>> {
        let Some(text) = self.get(name) else {
            return Ok(Vec::new());
        };
        let list: Vec<Extra> = serde_json::from_str(text)
            .map_err(|_| Error::invalid(format!("{name} is not a list of parameters")))?;
        Ok(list
            .into_iter()
            .filter(|e| e.enabled && !e.key.is_empty())
            .collect())
    }

    async fn token(&self, fields: &[(&str, &str)], scope: bool) -> Result<Token> {
        let url = self
            .get("accessTokenUrl")
            .ok_or_else(|| Error::invalid("the address of the token is missing"))?;
        self.request(url, fields, "tokenRequestParams", scope)
            .await
            .and_then(read_token)
    }

    async fn request(
        &self,
        url: &str,
        fields: &[(&str, &str)],
        extra: &str,
        scope: bool,
    ) -> Result<Map<String, Value>> {
        let (status, answer) = self.post(url, fields, extra, scope).await?;
        if (200..300).contains(&status) && !answer.contains_key("error") {
            return Ok(answer);
        }
        Err(refused(status, &answer))
    }

    async fn post(
        &self,
        url: &str,
        fields: &[(&str, &str)],
        extra: &str,
        scope: bool,
    ) -> Result<(u16, Map<String, Value>)> {
        let mut fields = fields.to_vec();
        if scope {
            for name in ["scope", "audience", "resource"] {
                fields.extend(self.get(name).map(|v| (name, v)));
            }
        }
        let id = self.get("clientId").unwrap_or_default();
        let secret = self.raw("clientSecret");
        let mut headers = vec![
            (
                "Content-Type".to_owned(),
                "application/x-www-form-urlencoded".to_owned(),
            ),
            ("Accept".to_owned(), "application/json".to_owned()),
        ];
        if !secret.is_empty() && self.get("client_authentication") != Some("body") {
            // Each one is encoded first (RFC 6749, 2.3.1).
            let pair = format!("{}:{}", encode_component(id), encode_component(secret));
            headers.push((
                "Authorization".to_owned(),
                format!("Basic {}", STANDARD.encode(pair)),
            ));
        } else {
            fields.push(("client_id", id));
            if !secret.is_empty() {
                fields.push(("client_secret", secret));
            }
        }
        let extra = self.extra(extra)?;
        let mut url = url.to_owned();
        for e in &extra {
            match e.send_as.as_str() {
                "request_header" => headers.push((e.key.clone(), e.value.clone())),
                "request_url" => url = with_query(&url, &[(&e.key, &e.value)]),
                _ => fields.push((&e.key, &e.value)),
            }
        }
        let outcome = self
            .engine
            .send(
                Request {
                    method: "POST".into(),
                    url,
                    headers,
                    body: Body::Bytes(encode_form(&fields).into_bytes()),
                    options: Options {
                        // The secret would go with it.
                        follow_redirects: false,
                        cookies: None,
                        max_body: 4 << 20,
                        ..self.options.clone()
                    },
                    ..Request::default()
                },
                &Quiet,
                self.cancel,
            )
            .await;
        if let Some(error) = outcome.failure.and_then(|f| f.error) {
            return Err(error);
        }
        let status = outcome.response.map_or(0, |r| r.status);
        // Some servers answer with a form.
        let answer = serde_json::from_slice(&outcome.body).unwrap_or_else(|_| {
            url::form_urlencoded::parse(&outcome.body)
                .map(|(k, v)| (k.into_owned(), Value::String(v.into_owned())))
                .collect()
        });
        Ok((status, answer))
    }

    async fn browser(&self, open: Open<'_>, pkce: bool) -> Result<Token> {
        let auth_url = self
            .get("authUrl")
            .ok_or_else(|| Error::invalid("the address of the authorization is missing"))?;
        let listener = Listener::bind(self.get("redirect_uri")).await?;
        let state = match self.get("state") {
            Some(state) => state.to_owned(),
            None => URL_SAFE_NO_PAD.encode(random::<24>()?),
        };
        let verifier = Secret::new(match self.get("code_verifier") {
            Some(verifier) => verifier.to_owned(),
            None => URL_SAFE_NO_PAD.encode(random::<32>()?),
        });
        let mut query = vec![
            ("response_type", "code"),
            ("client_id", self.get("clientId").unwrap_or_default()),
            ("redirect_uri", &listener.redirect),
            ("state", &state),
        ];
        for name in ["scope", "audience", "resource"] {
            query.extend(self.get(name).map(|v| (name, v)));
        }
        let challenge;
        if pkce {
            let plain = self
                .get("challengeAlgorithm")
                .is_some_and(|a| a.eq_ignore_ascii_case("plain"));
            challenge = if plain {
                verifier.expose().to_owned()
            } else {
                URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.expose()))
            };
            query.push(("code_challenge", &challenge));
            query.push((
                "code_challenge_method",
                if plain { "plain" } else { "S256" },
            ));
        }
        let extra = self.extra("authRequestParams")?;
        query.extend(extra.iter().map(|e| (e.key.as_str(), e.value.as_str())));
        Target::parse(auth_url, true, None)?;
        open(&with_query(auth_url, &query))?;
        let code = tokio::time::timeout(LOGIN_TIMEOUT, listener.code(&state))
            .await
            .map_err(|_| {
                Error::new(
                    ErrorCode::Timeout,
                    "the authorization was not finished in the browser",
                )
            })??;
        let mut fields = vec![
            ("grant_type", "authorization_code"),
            ("code", code.expose()),
            ("redirect_uri", listener.redirect.as_str()),
        ];
        if pkce {
            fields.push(("code_verifier", verifier.expose()));
        }
        self.token(&fields, false).await
    }

    async fn device(
        &self,
        open: Open<'_>,
        on_code: &(dyn Fn(&DeviceCode) + Send + Sync),
    ) -> Result<Token> {
        let url = self
            .get("deviceAuthUrl")
            .or_else(|| self.get("authUrl"))
            .ok_or_else(|| Error::invalid("the address of the device authorization is missing"))?;
        let answer = self.request(url, &[], "authRequestParams", true).await?;
        let text = |name: &str| answer.get(name).and_then(Value::as_str);
        let (Some(device), Some(user), Some(page)) = (
            text("device_code"),
            text("user_code"),
            text("verification_uri").or_else(|| text("verification_url")),
        ) else {
            return Err(Error::new(
                ErrorCode::Network,
                "invalid answer from the authorization server",
            ));
        };
        let life = number(answer.get("expires_in")).unwrap_or(600).min(3600);
        let expires_at = crate::now() + life * 1000;
        on_code(&DeviceCode {
            user_code: user.to_owned(),
            verification_url: page.to_owned(),
            expires_at,
        });
        let page = text("verification_uri_complete").unwrap_or(page);
        // It came from the server: nothing but a web page may be opened.
        if !matches!(
            Target::parse(page, true, None)?.scheme.as_str(),
            "http" | "https"
        ) {
            return Err(Error::invalid("invalid verification address"));
        }
        open(page)?;
        let token_url = self
            .get("accessTokenUrl")
            .ok_or_else(|| Error::invalid("the address of the token is missing"))?;
        let mut interval = number(answer.get("interval")).unwrap_or(5).clamp(1, 60);
        let fields = [
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("device_code", device),
        ];
        while crate::now() < expires_at {
            tokio::time::sleep(Duration::from_secs(interval)).await;
            let (status, answer) = self
                .post(token_url, &fields, "tokenRequestParams", false)
                .await?;
            match answer.get("error").and_then(Value::as_str) {
                None if (200..300).contains(&status) => return read_token(answer),
                Some("authorization_pending") => {}
                Some("slow_down") => interval += 5,
                _ => return Err(refused(status, &answer)),
            }
        }
        Err(Error::new(
            ErrorCode::Timeout,
            "the device code has expired",
        ))
    }
}

fn number(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    value
        .as_u64()
        .or_else(|| value.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))
        .or_else(|| value.as_str()?.trim().parse().ok())
}

/// Text of a server in a message: short and in one line.
fn clean(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(300).collect()
}

fn refused(status: u16, answer: &Map<String, Value>) -> Error {
    let text = |name: &str| answer.get(name).and_then(Value::as_str).map(clean);
    let Some(code) = text("error") else {
        return Error::new(
            if (400..500).contains(&status) {
                ErrorCode::AuthFailed
            } else {
                ErrorCode::Network
            },
            format!("the authorization server answered HTTP {status}"),
        );
    };
    let error = Error::new(
        ErrorCode::AuthFailed,
        format!("the authorization server refused: {code}"),
    );
    match text("error_description") {
        Some(detail) => error.with_detail(detail),
        None => error,
    }
}

fn read_token(answer: Map<String, Value>) -> Result<Token> {
    let text = |name: &str| {
        answer
            .get(name)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
    };
    let access = text("access_token").ok_or_else(|| {
        Error::new(
            ErrorCode::AuthFailed,
            "the answer of the authorization server has no token",
        )
    })?;
    Ok(Token {
        access: Secret::new(access),
        refresh: text("refresh_token").map(Secret::new),
        expires_at: number(answer.get("expires_in"))
            .map(|s| crate::now().saturating_add(s.saturating_mul(1000))),
        kind: text("token_type").unwrap_or("Bearer").to_owned(),
    })
}

fn with_query(url: &str, pairs: &[(&str, &str)]) -> String {
    let mut out = url.split('#').next().unwrap_or_default().to_owned();
    for (key, value) in pairs {
        out.push(if out.contains('?') { '&' } else { '?' });
        out.push_str(&encode_component(key));
        out.push('=');
        out.push_str(&encode_component(value));
    }
    out
}

/// Waits for the browser to come back (RFC 8252, 7.3).
struct Listener {
    v4: Option<TcpListener>,
    v6: Option<TcpListener>,
    redirect: String,
    path: String,
}

impl Listener {
    async fn bind(redirect: Option<&str>) -> Result<Self> {
        let given = redirect
            .map(|uri| {
                let target = Target::parse(uri, true, None)?;
                if target.tls || !target.is_loopback() {
                    return Err(Error::invalid(
                        "the redirect address has to be on this computer, such as http://localhost:8080/callback",
                    ));
                }
                Ok(target)
            })
            .transpose()?;
        let port = given.as_ref().map_or(0, |t| t.port);
        let failed = |e: std::io::Error| {
            Error::new(
                ErrorCode::Io,
                format!("could not listen on the redirect port {port}: {}", e.kind()),
            )
        };
        let Some(target) = given else {
            let v4 = TcpListener::bind(("127.0.0.1", 0)).await?;
            let port = v4.local_addr()?.port();
            return Ok(Self {
                v4: Some(v4),
                v6: None,
                redirect: format!("http://127.0.0.1:{port}/callback"),
                path: "/callback".into(),
            });
        };
        // "localhost" may be either one.
        let only = target.host.parse::<std::net::IpAddr>().ok();
        let v4 = match only {
            Some(ip) if ip.is_ipv6() => None,
            _ => Some(
                TcpListener::bind(("127.0.0.1", port))
                    .await
                    .map_err(failed)?,
            ),
        };
        let v6 = match only {
            Some(ip) if ip.is_ipv4() => None,
            Some(_) => Some(TcpListener::bind(("::1", port)).await.map_err(failed)?),
            None => TcpListener::bind(("::1", port)).await.ok(),
        };
        Ok(Self {
            v4,
            v6,
            redirect: redirect.unwrap_or_default().to_owned(),
            path: target.path_only().to_owned(),
        })
    }

    async fn code(&self, state: &str) -> Result<Secret> {
        async fn accept(listener: &Option<TcpListener>) -> std::io::Result<TcpStream> {
            match listener {
                Some(listener) => listener.accept().await.map(|(stream, _)| stream),
                None => std::future::pending().await,
            }
        }
        // Browsers open connections they may never use: none can hold the others.
        let mut open = JoinSet::new();
        loop {
            let stream = tokio::select! {
                stream = accept(&self.v4) => stream?,
                stream = accept(&self.v6) => stream?,
                Some(done) = open.join_next() => match done {
                    Ok(Some(result)) => return result,
                    _ => continue,
                },
            };
            if open.len() < 32 {
                open.spawn(serve(stream, self.path.clone(), state.to_owned()));
            }
        }
    }
}

/// `None` when the request is about something else.
async fn serve(mut stream: TcpStream, path: String, state: String) -> Option<Result<Secret>> {
    let mut head = Vec::new();
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        if head.len() > MAX_REDIRECT_REQUEST || stream.read_buf(&mut head).await.ok()? == 0 {
            return None;
        }
    }
    let head = String::from_utf8_lossy(&head);
    let mut words = head.lines().next()?.split(' ');
    let (method, target) = (words.next()?, words.next()?);
    let (found, query) = target.split_once('?').unwrap_or((target, ""));
    let values: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    let mine = method == "GET" && found == path && values.get("state") == Some(&state);
    let result = if !mine {
        None
    } else if let Some(error) = values.get("error") {
        let mut failure = Error::new(
            ErrorCode::AuthFailed,
            format!("the authorization was refused: {}", clean(error)),
        );
        failure.detail = values.get("error_description").map(|d| clean(d));
        Some(Err(failure))
    } else {
        values
            .get("code")
            .map(|code| Ok(Secret::new(code.as_str())))
    };
    let (status, text) = match &result {
        Some(Ok(_)) => (
            "200 OK",
            "Done. You can close this page and go back to Portopus.",
        ),
        Some(Err(_)) => (
            "200 OK",
            "The authorization was refused. Go back to Portopus.",
        ),
        None => ("404 Not Found", "Nothing here."),
    };
    let page = format!("<!doctype html><meta charset=utf-8><title>Portopus</title><p>{text}");
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
    let _ = stream.write_all(answer.as_bytes()).await;
    let _ = stream.shutdown().await;
    result
}
