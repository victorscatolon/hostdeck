use hostdeck_core::Result;
use hostdeck_core::model::EntityKind;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::Store;
use crate::change::{Change, wipe};
use crate::known_hosts;

/// Plaintext record, without clocks, for backup. Contains secrets: it may only leave here
/// encrypted.
#[derive(Serialize, Deserialize)]
pub struct PlainRecord {
    pub kind: String,
    pub id: String,
    pub fields: Map<String, Value>,
}

impl Drop for PlainRecord {
    fn drop(&mut self) {
        self.fields.values_mut().for_each(wipe);
    }
}

impl Store {
    /// All existing records, including secrets, workspaces and server keys.
    pub async fn export_records(&self) -> Result<Vec<PlainRecord>> {
        let mut w = self.writer().await?;
        Ok(w.load_all()
            .await?
            .iter()
            .filter_map(|c| {
                Some(PlainRecord {
                    kind: c.kind.clone(),
                    id: c.id.clone(),
                    fields: Change::view(c)?,
                })
            })
            .collect())
    }

    /// Restores the records as new edits: the backup's content prevails, even over deletions, and
    /// whatever is not in it is kept. Returns how many changed.
    pub async fn import_records(&self, records: Vec<PlainRecord>) -> Result<usize> {
        let mut w = self.writer().await?;
        let mut changed = 0;
        for mut record in records {
            let fields = std::mem::take(&mut record.fields);
            let kind = EntityKind::parse(&record.kind);
            if kind == Some(EntityKind::SyncConfig) {
                continue;
            }
            let known_host = kind == Some(EntityKind::KnownHost);
            if known_host {
                // The id depends on the key of the source vault.
                let address = fields.get("address").and_then(Value::as_str);
                let port = fields.get("port").and_then(Value::as_u64);
                let (Some(address), Some(Ok(port))) = (address, port.map(u16::try_from)) else {
                    continue;
                };
                record.id = known_hosts::record_id(&w.vault, address, port)?;
            }
            let edited = w
                .edit(&record.kind, &record.id, |raw| {
                    Ok(match raw {
                        // A key already accepted here is not replaced by a file.
                        Some(_) if known_host => Map::new(),
                        Some(raw) => fields
                            .into_iter()
                            .filter(|(k, v)| raw.get(k) != Some(v))
                            .collect(),
                        None => fields,
                    })
                })
                .await?;
            changed += usize::from(edited);
        }
        w.commit().await?;
        Ok(changed)
    }
}
