use portopus_core::model::{Credential, EntityKind};
use portopus_core::{ErrorCode, Result};

use crate::change::Change;
use crate::writer::decode_row;
use crate::{Store, db};

/// Below this a value is too likely to be part of an ordinary command.
const MIN_LEN: usize = 8;

impl Store {
    /// Deletes the credential and its values together.
    pub(crate) async fn delete_credential(&self, id: &str) -> Result<()> {
        let credential: Credential = self.get(id).await?;
        let mut w = self.writer().await?;
        w.delete(EntityKind::Credential.as_str(), id).await?;
        for secret in credential.secret_ids() {
            match w.delete(EntityKind::Secret.as_str(), secret).await {
                // The value may never have been synced to this device.
                Err(e) if e.code == ErrorCode::NotFound => {}
                r => r?,
            }
        }
        w.commit().await
    }

    /// Whether the text contains a saved secret, or one line of it. Values that could be ordinary
    /// words are not looked for.
    pub async fn reveals_secret(&self, text: &str) -> Result<bool> {
        let vault = self.unlocked()?;
        let rows = sqlx::query("SELECT kind, id, data FROM records WHERE kind = ?")
            .bind(EntityKind::Secret.as_str())
            .fetch_all(&self.0.pool)
            .await
            .map_err(db)?;
        for row in &rows {
            let record: Change = decode_row(&vault, row)?;
            let found = record.is_alive()
                && record
                    .fields
                    .get("value")
                    .and_then(|c| c.value.as_str())
                    .is_some_and(|v| {
                        v.lines()
                            .any(|l| distinctive(l.trim()) && text.contains(l.trim()))
                    });
            if found {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn distinctive(value: &str) -> bool {
    value.len() >= MIN_LEN && !value.chars().all(|c| c.is_ascii_lowercase())
}
