use portopus_core::ssh::HostKeyInfo;
use portopus_core::{ErrorCode, Result};
use portopus_vault::Vault;
use serde_json::{Map, Value, json};

use crate::Store;
use crate::change::Change;

pub(crate) const KIND: &str = "knownHost";

/// The address must not appear in the database, not even as a plain hash (IPs are few and can be
/// tried).
pub(crate) fn record_id(vault: &Vault, address: &str, port: u16) -> Result<String> {
    vault.blind_id(KIND, &format!("{}:{port}", address.to_lowercase()))
}

fn keys(fields: Option<&Map<String, Value>>) -> Vec<String> {
    fields
        .and_then(|f| f.get("keys")?.as_array())
        .into_iter()
        .flatten()
        .filter_map(|k| Some(k.as_str()?.to_owned()))
        .collect()
}

impl Store {
    /// Public keys accepted for the address; empty if never seen.
    pub async fn known_host_keys(&self, address: &str, port: u16) -> Result<Vec<String>> {
        let id = record_id(&*self.unlocked()?, address, port)?;
        let record = self.read(KIND, &id).await?;
        Ok(keys(record.as_ref().and_then(Change::view).as_ref()))
    }

    pub async fn remember_host_key(&self, info: &HostKeyInfo) -> Result<()> {
        let mut w = self.writer().await?;
        let id = record_id(&w.vault, &info.address, info.port)?;
        w.edit(KIND, &id, |raw| {
            let mut keys = keys(raw);
            if keys.contains(&info.public_key) {
                return Ok(Map::new());
            }
            keys.push(info.public_key.clone());
            Ok(Map::from_iter([
                ("address".to_owned(), json!(info.address)),
                ("port".to_owned(), json!(info.port)),
                ("keys".to_owned(), json!(keys)),
            ]))
        })
        .await?;
        w.commit().await
    }

    /// Does not fail if the address was already unknown.
    pub async fn forget_host_keys(&self, address: &str, port: u16) -> Result<()> {
        let mut w = self.writer().await?;
        let id = record_id(&w.vault, address, port)?;
        match w.delete(KIND, &id).await {
            Ok(()) => w.commit().await,
            Err(e) if e.code == ErrorCode::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }
}
