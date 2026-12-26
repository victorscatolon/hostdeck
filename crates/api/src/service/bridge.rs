//! What the scripts ask of the core.
use super::links::check_files;
use super::send::{Context, Flight, body_files, script_response};
use crate::build;
use crate::vars::{Resolver, Variables};
use async_trait::async_trait;
use portopus_core::api::*;
use portopus_core::{Error, Result, Secret};
use portopus_script::{Bridge, CookieOp, ScriptRequest, ScriptResponse, VariableChange};
use serde_json::{Map, Value};

pub(super) struct ScriptBridge<'a> {
    pub flight: &'a Flight,
    pub context: &'a Context,
}

impl ScriptBridge<'_> {
    /// With what the script changed until now.
    fn vars(&self) -> Variables {
        self.flight.variables(self.context)
    }
}

/// The value of `Set-Cookie`, when the script does not say the domain.
fn header(cookie: &ApiCookie) -> String {
    let mut out = format!("{}={}", cookie.name, cookie.value);
    if cookie.path.starts_with('/') {
        out.push_str(&format!("; Path={}", cookie.path));
    }
    if let Some(at) = cookie.expires {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        out.push_str(&format!("; Max-Age={}", (at - now) / 1000));
    }
    if cookie.secure {
        out.push_str("; Secure");
    }
    if cookie.http_only {
        out.push_str("; HttpOnly");
    }
    if let Some(same_site) = &cookie.same_site {
        out.push_str(&format!("; SameSite={same_site}"));
    }
    out
}

#[async_trait]
impl Bridge for ScriptBridge<'_> {
    async fn secret(&self, scope: ApiScope, key: &str) -> Result<Option<Secret>> {
        let known = self.vars();
        let mut vars = Resolver::new(&self.flight.api.0.store, &known, true);
        let value = vars.scoped(scope, key).await?;
        self.flight.hide(vars.used);
        Ok(value)
    }

    async fn send(&self, request: ScriptRequest) -> Result<ScriptResponse> {
        self.flight.count()?;
        let (request, auth) = build::from_script(&request)?;
        let api = &self.flight.api;
        let known = self.vars();
        let mut vars = Resolver::new(&api.0.store, &known, true);
        let ready = self
            .flight
            .prepare(self.context, &request, &auth, &mut vars)
            .await?;
        // A script only sends files that a request of the collection already has.
        let files = body_files(&ready.body);
        if !files.is_empty() && self.context.files.is_none() {
            let chosen = api.read(|index| {
                let shelf = index.shelf(&self.flight.collection_id)?;
                let all = shelf.requests.values();
                Ok(all.flat_map(|r| crate::folder::local_files(r)).collect())
            });
            check_files(files, chosen.await?).await?;
        }
        let outcome = api
            .0
            .engine
            .send(ready, &portopus_http::Quiet, &self.flight.cancel)
            .await;
        match (outcome.response, outcome.failure) {
            (_, Some(failure)) => Err(failure
                .error
                .unwrap_or_else(|| Error::internal("the request failed"))),
            (Some(response), None) => Ok(script_response(&response, outcome.body)),
            (None, None) => Err(Error::internal("the request had no response")),
        }
    }

    async fn cookies(&self, op: CookieOp) -> Result<Vec<ApiCookie>> {
        let jar = &self.flight.jar;
        let (CookieOp::List { url }
        | CookieOp::Set { url, .. }
        | CookieOp::Unset { url, .. }
        | CookieOp::Clear { url }) = &op;
        let known = self.vars();
        let mut vars = Resolver::new(&self.flight.api.0.store, &known, true);
        let url = vars.text(url).await?;
        match op {
            CookieOp::List { .. } => {}
            CookieOp::Set { cookie, .. } if cookie.domain.trim().is_empty() => {
                if jar.store(&url, [header(&cookie).as_str()]).is_empty() {
                    return Err(Error::invalid("the cookie was refused"));
                }
            }
            CookieOp::Set { cookie, .. } => jar.set(*cookie)?,
            CookieOp::Unset { name, .. } => {
                for cookie in jar.for_url(&url).iter().filter(|c| c.name == name) {
                    jar.remove(cookie);
                }
            }
            CookieOp::Clear { .. } => jar.for_url(&url).iter().for_each(|c| jar.remove(c)),
        }
        Ok(jar.for_url(&url))
    }

    async fn vault(&self, name: &str) -> Result<Option<Secret>> {
        let known = self.vars();
        let mut vars = Resolver::new(&self.flight.api.0.store, &known, true);
        let value = vars.vault(name).await?;
        self.flight.hide(value.clone());
        Ok(value)
    }

    async fn run_request(&self, id: &str, variables: Map<String, Value>) -> Result<ScriptResponse> {
        self.flight.run_nested(id, variables).await
    }

    fn changed(&self, change: &VariableChange) {
        self.flight.keep(self.context, change);
    }
}
