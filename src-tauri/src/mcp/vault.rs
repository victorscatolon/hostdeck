//! Credentials of the vault.
use super::call::Call;
use super::{Inner, text};
use crate::state::now_ms;
use hostdeck_core::mcp::McpConfig;
use hostdeck_core::{ErrorCode, Result};
use hostdeck_vault::Totp;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub struct Read {
    credential: String,
}

impl Inner {
    /// `null` when the value was never synced to this device.
    async fn value(&self, id: Option<&str>) -> Result<Value> {
        let Some(id) = id else {
            return Ok(Value::Null);
        };
        match self.parts.store.secret_get(id).await {
            Ok(secret) => Ok(secret.expose().into()),
            Err(e) if e.code == ErrorCode::NotFound => Ok(Value::Null),
            Err(e) => Err(e),
        }
    }

    pub async fn read_credential(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Read,
    ) -> Result<String> {
        let c = self.credential(call, config, &a.credential).await?;
        call.detail("");
        let mut fields = Vec::new();
        for field in &c.fields {
            let value = self.value(field.secret_id.as_deref()).await?;
            fields.push(json!({ "label": field.label, "value": value }));
        }
        let code = match &c.totp_secret_id {
            Some(id) => {
                let key = self.parts.store.secret_get(id).await?;
                Some(Totp::parse(&key)?.at(now_ms() / 1000)?)
            }
            None => None,
        };
        text(&json!({
            "name": c.name, "kind": c.kind, "username": c.username, "url": c.url, "notes": c.notes,
            "expiresAt": c.expires_at, "value": self.value(c.secret_id.as_deref()).await?,
            "fields": fields, "oneTimeCode": code,
        }))
    }
}
