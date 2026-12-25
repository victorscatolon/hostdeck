//! Environments and the values of this computer.
use super::Api;
use super::records::drop_values;
use crate::secrets::{self, Owner, Settler};
use crate::vars::{COLLECTION_VALUES, Variables};
use hostdeck_core::api::*;
use hostdeck_core::model::EntityKind;
use hostdeck_core::{Error, Result};
use hostdeck_store::{ApiRecord, ApiWrite};
use std::collections::{HashMap, HashSet};

fn no_globals() -> ApiEnvironment {
    ApiEnvironment {
        id: GLOBALS_ID.into(),
        name: "Globals".into(),
        global: true,
        ..ApiEnvironment::default()
    }
}

impl Api {
    /// Those of a collection and the ones available to all, with the globals first. `None` lists
    /// every one.
    pub async fn environments(&self, collection_id: Option<&str>) -> Result<Vec<ApiEnvironment>> {
        self.read(|index| {
            let mut out: Vec<ApiEnvironment> = index
                .environments
                .values()
                .filter(|e| {
                    collection_id.is_none()
                        || e.collection_id.is_none()
                        || e.collection_id.as_deref() == collection_id
                })
                .map(|e| e.as_ref().clone())
                .collect();
            if !out.iter().any(|e| e.global) {
                out.push(no_globals());
            }
            out.sort_by(|a, b| {
                (b.global.cmp(&a.global))
                    .then_with(|| a.sort.total_cmp(&b.sort))
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    .then_with(|| a.id.cmp(&b.id))
            });
            Ok(out)
        })
        .await
    }

    pub async fn environment_save(&self, mut value: ApiEnvironment) -> Result<ApiEnvironment> {
        if value.global || value.id == GLOBALS_ID {
            value.id = GLOBALS_ID.into();
            value.global = true;
            value.collection_id = None;
        } else if value.name.trim().is_empty() {
            return Err(Error::invalid("the name is empty").with_detail("nameEmpty"));
        }
        self.ready().await?;
        let _guard = self.0.write.lock().await;
        let (old, locals, last) = self
            .read(|index| {
                if let Some(id) = &value.collection_id {
                    index.shelf(id)?;
                }
                let sorts = index.environments.values().map(|e| e.sort);
                Ok((
                    index.environments.get(&value.id).cloned(),
                    index.locals.values().cloned().collect::<Vec<_>>(),
                    sorts.fold(0.0, f64::max),
                ))
            })
            .await?;
        if value.id.is_empty() {
            value.id = hostdeck_core::new_id();
            if value.sort == 0.0 {
                value.sort = last.floor() + 1.0;
            }
        } else if old.is_none() && !value.global {
            return Err(Error::not_found("environment"));
        }
        let id = value.id.clone();
        let mut write = ApiWrite::default();
        let mut dropped = HashSet::new();
        if let Some(old) = &old {
            for local in locals {
                let mut copy = local.as_ref().clone();
                drop_values(&mut copy, &id, &old.variables, &value.variables);
                if copy != *local {
                    dropped.extend(secrets::used(&ApiRecord::Local(local.as_ref().clone())));
                    write.save.push(ApiRecord::Local(copy));
                }
            }
        }
        let old = old.map(|e| ApiRecord::Environment(e.as_ref().clone()));
        let mut record = ApiRecord::Environment(value);
        let mut settler = Settler::new(&self.0.store);
        settler
            .record(&mut record, old.as_ref(), HashSet::new(), Owner::Shared)
            .await?;
        write.secrets = settler.secrets;
        dropped.extend(old.iter().flat_map(secrets::used));
        write.save.push(record);
        let kept: HashSet<String> = write.save.iter().flat_map(secrets::used).collect();
        write.forget = dropped.difference(&kept).cloned().collect();
        self.write(write).await?;
        self.read(|index| {
            let saved = index.environments.get(&id);
            Ok(saved
                .ok_or_else(|| Error::not_found("environment"))?
                .as_ref()
                .clone())
        })
        .await
    }

    pub async fn environment_delete(&self, id: &str) -> Result<()> {
        self.ready().await?;
        let _guard = self.0.write.lock().await;
        let (old, locals) = self
            .read(|index| {
                let old = index.environments.get(id).cloned();
                let old = old.ok_or_else(|| Error::not_found("environment"))?;
                Ok((old, index.locals.values().cloned().collect::<Vec<_>>()))
            })
            .await?;
        let mut write = ApiWrite {
            delete: vec![(EntityKind::ApiEnvironment, id.to_owned())],
            ..ApiWrite::default()
        };
        let mut dropped = secrets::used(&ApiRecord::Environment(old.as_ref().clone()));
        let mut kept = HashSet::new();
        for local in locals {
            let mut copy = local.as_ref().clone();
            copy.values.remove(id);
            if copy.environment_id.as_deref() == Some(id) {
                copy.environment_id = None;
            }
            if copy != *local {
                dropped.extend(secrets::used(&ApiRecord::Local(local.as_ref().clone())));
                let copy = ApiRecord::Local(copy);
                kept.extend(secrets::used(&copy));
                write.save.push(copy);
            }
        }
        write.forget = dropped.difference(&kept).cloned().collect();
        self.write(write).await
    }

    /// Without what only the core uses.
    pub async fn local(&self, collection_id: &str) -> Result<ApiLocal> {
        self.read(|index| {
            index.shelf(collection_id)?;
            let mut local = index.local(collection_id);
            local.link = None;
            // An environment deleted on another device.
            if local
                .environment_id
                .as_ref()
                .is_some_and(|e| !index.environments.contains_key(e))
            {
                local.environment_id = None;
            }
            Ok(local)
        })
        .await
    }

    pub async fn environment_select(&self, collection_id: &str, id: Option<&str>) -> Result<()> {
        let mut edit = self.edit(collection_id).await?;
        if let Some(id) = id {
            self.environment(id).await?;
        }
        edit.local.environment_id = id.map(str::to_owned);
        self.commit(edit).await
    }

    pub(crate) async fn environment(&self, id: &str) -> Result<ApiEnvironment> {
        self.read(|index| {
            let found = index.environments.get(id);
            let found = found.ok_or_else(|| Error::not_found("environment"))?;
            Ok(found.as_ref().clone())
        })
        .await
    }

    /// `None` goes back to the shared value.
    pub async fn local_value_set(
        &self,
        collection_id: &str,
        scope: &str,
        key: &str,
        value: Option<ApiValue>,
        secret: bool,
    ) -> Result<()> {
        if key.is_empty() {
            return Err(Error::invalid("the variable has no name"));
        }
        let mut edit = self.edit(collection_id).await?;
        if scope != COLLECTION_VALUES && scope != GLOBALS_ID {
            self.environment(scope).await?;
        }
        let values = edit.local.values.entry(scope.to_owned()).or_default();
        match value {
            None => {
                values.remove(key);
            }
            Some(mut value) => {
                let old = values.get(key).and_then(|v| v.secret_id.clone());
                let owned = old.iter().cloned().collect();
                let mut settler = Settler::new(&self.0.store);
                let mut taken = HashSet::new();
                settler
                    .value(&mut value, secret, old, &owned, &mut taken, Owner::Local)
                    .await?;
                edit.write.secrets.append(&mut settler.secrets);
                values.insert(key.to_owned(), value);
            }
        }
        edit.local.values.retain(|_, v| !v.is_empty());
        self.commit(edit).await
    }

    /// Those a request sees, in order of precedence and without repeated names.
    pub async fn variables(
        &self,
        collection_id: &str,
        folder_id: Option<&str>,
        environment_id: Option<&str>,
    ) -> Result<Vec<ApiVisibleVariable>> {
        self.read(|index| {
            let shelf = index.shelf(collection_id)?;
            let environment = environment_id.and_then(|e| index.environments.get(e));
            let globals = index.environments.get(GLOBALS_ID);
            Ok(Variables::new(
                shelf.collection()?,
                &shelf.path(folder_id),
                environment.map(AsRef::as_ref),
                globals.map(AsRef::as_ref),
                &index.local(collection_id),
            )
            .visible())
        })
        .await
    }

    /// Changes scripts made to variables go to the values of this computer, as the current values of
    /// Postman do.
    pub(crate) async fn keep_changes(
        &self,
        collection_id: &str,
        environment_id: Option<&str>,
        changes: &HashMap<(ApiScope, String), Option<(hostdeck_core::Secret, bool)>>,
    ) -> Result<()> {
        let kept = |scope: &ApiScope| {
            Some(match scope {
                ApiScope::Environment => environment_id?.to_owned(),
                ApiScope::Collection => COLLECTION_VALUES.to_owned(),
                ApiScope::Global => GLOBALS_ID.to_owned(),
                _ => return None,
            })
        };
        if !changes.keys().any(|(scope, _)| kept(scope).is_some()) {
            return Ok(());
        }
        let mut edit = self.edit(collection_id).await?;
        let mut settler = Settler::new(&self.0.store);
        for ((scope, key), change) in changes {
            let Some(scope) = kept(scope) else { continue };
            let values = edit.local.values.entry(scope).or_default();
            let Some((text, secret)) = change else {
                values.remove(key);
                continue;
            };
            let old = values.get(key).and_then(|v| v.secret_id.clone());
            let owned = old.iter().cloned().collect();
            let mut value = ApiValue::plain(text.expose());
            let mut taken = HashSet::new();
            settler
                .value(&mut value, *secret, old, &owned, &mut taken, Owner::Local)
                .await?;
            values.insert(key.clone(), value);
        }
        edit.write.secrets.append(&mut settler.secrets);
        edit.local.values.retain(|_, v| !v.is_empty());
        self.commit(edit).await
    }
}
