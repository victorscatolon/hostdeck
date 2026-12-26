//! OAuth 2.0 tokens: obtained on request, and renewed when they expire.
use super::Api;
use super::send::{Context, Flight, lock};
use crate::vars::Resolver;
use portopus_core::api::*;
use portopus_core::{Error, ErrorCode, Result, Secret};
use portopus_http::oauth2::{self, DeviceCode, Params, Token};
use portopus_store::{ApiRecord, ApiWrite};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use tokio_util::sync::CancellationToken;

/// Renewed this long before it expires.
const EARLY: u64 = 30_000;
const EXPIRES: &str = "expiresAt";

/// What is known of the tokens and is not in the records.
#[derive(Default)]
pub(super) struct Tokens {
    /// Hash of an access token to when it expires.
    expiry: HashMap<String, u64>,
    /// Hash of a refresh token already used to what it gave, for a request that was never saved.
    renewed: HashMap<String, Token>,
}

fn hash(secret: &Secret) -> String {
    crate::hex(&Sha256::digest(secret.expose()))
}

/// Record the authentication comes from.
enum Source {
    Request,
    Folder(String),
    Collection,
}

fn source(context: &Context) -> Source {
    if context.request.auth.kind != ApiAuthKind::Inherit {
        return Source::Request;
    }
    let mut folders = context.folders.iter().rev();
    match folders.find(|f| f.auth.kind != ApiAuthKind::Inherit) {
        Some(folder) => Source::Folder(folder.id.clone()),
        None => Source::Collection,
    }
}

fn put(auth: &mut ApiAuth, token: &Token, expiry: bool) {
    let mut set = |name: &str, value: Option<&str>| match value {
        Some(value) => {
            auth.params.insert(name.into(), ApiValue::plain(value));
        }
        None => {
            auth.params.remove(name);
        }
    };
    set("accessToken", Some(token.access.expose()));
    set("refreshToken", token.refresh.as_ref().map(Secret::expose));
    let at = token.expires_at.filter(|_| expiry).map(|at| at.to_string());
    set(EXPIRES, at.as_deref());
}

async fn resolved(vars: &mut Resolver<'_>, auth: &ApiAuth) -> Result<Params> {
    let mut out = Params::new();
    for (name, value) in &auth.params {
        let value = vars.value(value, secret_auth_param(name)).await?;
        if !value.is_empty() {
            out.insert(name.clone(), value);
        }
    }
    Ok(out)
}

impl Api {
    fn remember(&self, token: &Token) {
        if let Some(at) = token.expires_at {
            lock(&self.0.tokens).expiry.insert(hash(&token.access), at);
        }
    }

    /// The authentication with a token that is still valid, if there is a way to renew it.
    pub(super) async fn fresh_token(
        &self,
        flight: &Flight,
        context: &Context,
        auth: &ApiAuth,
        vars: &mut Resolver<'_>,
    ) -> Result<ApiAuth> {
        if auth.kind != ApiAuthKind::Oauth2 || !auth.params.contains_key("refreshToken") {
            return Ok(auth.clone());
        }
        // One at a time: many servers accept a refresh token only once.
        let _guard = self.0.renewing.lock().await;
        let mut params = resolved(vars, auth).await?;
        let mut out = auth.clone();
        if let Some(refresh) = params.get("refreshToken") {
            let newer = lock(&self.0.tokens).renewed.get(&hash(refresh)).cloned();
            if let Some(token) = newer {
                put(&mut out, &token, false);
                params.insert("accessToken".into(), token.access);
                if let Some(refresh) = token.refresh {
                    params.insert("refreshToken".into(), refresh);
                }
                params.remove(EXPIRES);
            }
        }
        let known = params.get("accessToken").and_then(|access| {
            let tokens = lock(&self.0.tokens);
            tokens.expiry.get(&hash(access)).copied()
        });
        let written = || params.get(EXPIRES)?.expose().parse().ok();
        let valid = match known.or_else(written) {
            Some(at) => at > self.0.store.now().saturating_add(EARLY),
            // The server did not say, so it is used until the user asks for another.
            None => params.contains_key("accessToken"),
        };
        if valid || !params.contains_key("refreshToken") {
            return Ok(out);
        }
        let options = portopus_http::Options {
            cookies: None,
            ..flight.options(context, vars).await?
        };
        let token = oauth2::refresh(&self.0.engine, &params, &options, &flight.cancel).await?;
        self.remember(&token);
        flight.hide(
            [token.access.clone()]
                .into_iter()
                .chain(token.refresh.clone()),
        );
        // Only the values change, not the records: a linked folder has nothing to write.
        let mut write = ApiWrite::default();
        let mut stored = true;
        for (name, value) in [
            ("accessToken", Some(&token.access)),
            ("refreshToken", token.refresh.as_ref()),
        ] {
            let id = auth.params.get(name).and_then(|v| v.secret_id.clone());
            match (id, value) {
                (Some(id), Some(value)) => write.secrets.push((id, value.clone())),
                _ => stored = false,
            }
        }
        if stored {
            let _guard = self.0.write.lock().await;
            self.write(write).await?;
        } else if let Some(old) = params.get("refreshToken") {
            let mut tokens = lock(&self.0.tokens);
            tokens.renewed.insert(hash(old), token.clone());
        }
        put(&mut out, &token, false);
        Ok(out)
    }

    /// Gets a token as the authentication in effect says, and keeps it in the vault, in the record
    /// the authentication comes from. `open` opens the browser of the system.
    pub async fn oauth2_token(
        &self,
        call: ApiCall,
        open: &(dyn Fn(&str) -> Result<()> + Send + Sync),
        on_code: &(dyn Fn(&DeviceCode) + Send + Sync),
        cancel: &CancellationToken,
    ) -> Result<ApiAuth> {
        let context = self.context(&call).await?;
        if context.auth.kind != ApiAuthKind::Oauth2 {
            return Err(Error::invalid("the request does not use OAuth 2.0"));
        }
        let place = source(&context);
        if matches!(place, Source::Request) && call.request.id.is_empty() {
            return Err(
                Error::invalid("save the request before getting a token").with_detail("saveFirst")
            );
        }
        let id = call.request.collection_id.as_str();
        let flight = Flight::new(
            self,
            id,
            call.environment_id.as_deref(),
            call.host_id.as_deref(),
            cancel.clone(),
        )
        .await?;
        let vars = flight.variables(&context);
        let mut vars = Resolver::new(&self.0.store, &vars, true);
        let params = resolved(&mut vars, &context.auth).await?;
        if let Some(name) = vars.unresolved.first() {
            return Err(Error::invalid(format!("the variable {name} has no value"))
                .with_detail("unresolved"));
        }
        let options = portopus_http::Options {
            cookies: None,
            ..flight.options(&context, &mut vars).await?
        };
        let token = oauth2::token(&self.0.engine, &params, &options, open, on_code, cancel).await?;
        self.remember(&token);

        let linked = context.collection.link.is_some();
        // A file under git would change at each token.
        let expiry = !linked;
        match place {
            Source::Collection => {
                let mut edit = self.edit(id).await?;
                let mut record = edit.shelf.collection()?.as_ref().clone();
                put(&mut record.auth, &token, expiry);
                edit.save(&self.0.store, ApiRecord::Collection(record))
                    .await?;
                self.commit(edit).await?;
                Ok(self.collection(id).await?.auth)
            }
            Source::Folder(folder) => {
                let mut edit = self.edit(id).await?;
                let mut record = edit.shelf.folder(&folder)?.as_ref().clone();
                put(&mut record.auth, &token, expiry);
                edit.save(&self.0.store, ApiRecord::Folder(record)).await?;
                self.commit(edit).await?;
                self.read(|index| Ok(index.shelf(id)?.folder(&folder)?.auth.clone()))
                    .await
            }
            Source::Request => {
                let mut request = call.request.clone();
                let saved = self.request(id, &request.id).await;
                let same = match &saved {
                    Ok(doc) => doc.request == request,
                    Err(e) if e.code == ErrorCode::NotFound => false,
                    Err(e) => return Err(e.clone()),
                };
                put(&mut request.auth, &token, expiry);
                let request_id = request.id.clone();
                if same {
                    let revision = saved.ok().map(|doc| doc.revision);
                    let doc = self.request_save(request, revision.as_deref()).await?;
                    return Ok(doc.request.auth);
                }
                // With other edits that were not saved, it stays with them.
                self.draft_set(id, &request_id, Some(request)).await?;
                self.read(|index| {
                    let draft = index.local(id).drafts.remove(&request_id);
                    Ok(draft.ok_or_else(|| Error::not_found("draft"))?.auth)
                })
                .await
            }
        }
    }
}
