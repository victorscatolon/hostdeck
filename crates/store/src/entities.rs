use hostdeck_core::boards::{BoardAccount, BoardLink};
use hostdeck_core::forge::ForgeAccount;
use hostdeck_core::model::{
    Credential, DbConnection, Entity, EntityKind, Forward, Group, Host, Identity, Keymap,
    Preferences, RemoteDesktop, SavedQuery, Snippet, TerminalConnection, Workspace,
};
use hostdeck_core::observe::{Dashboard, ObserveSource, ServiceLink, Widget};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use crate::change::{Change, decode_lenient, overlay};
use crate::writer::decode_row;
use crate::{Store, db};

const PREFERENCES: &str = "preferences";
const KEYMAP: &str = "keymap";

type Fields = Map<String, Value>;

pub(crate) fn to_fields<T: Serialize>(value: &T) -> Result<Fields> {
    match serde_json::to_value(value)? {
        Value::Object(map) => Ok(map),
        _ => Err(Error::internal("entity must serialize to an object")),
    }
}

/// Compares with what this version understands of the stored record: a new field with the default
/// value, or one it cannot read, does not count as an edit.
pub(crate) fn diff<T: Serialize + DeserializeOwned>(raw: &Fields, new: Fields) -> Result<Fields> {
    let known = to_fields(&decode_lenient::<T>(raw)?)?;
    Ok(new
        .into_iter()
        .filter(|(k, v)| known.get(k) != Some(v))
        .map(|(k, v)| {
            let value = overlay(raw.get(&k), known.get(&k), v);
            (k, value)
        })
        .collect())
}

pub(crate) fn decode_entity<T: DeserializeOwned>(id: &str, mut fields: Fields) -> Result<T> {
    fields.insert("id".into(), id.into());
    decode_lenient(&fields)
}

/// Dispatches an editable `EntityKind` to the corresponding type.
macro_rules! editable {
    ($kind:expr, $t:ident => $body:expr) => {
        match $kind {
            EntityKind::Group => {
                type $t = Group;
                $body
            }
            EntityKind::Host => {
                type $t = Host;
                $body
            }
            EntityKind::Identity => {
                type $t = Identity;
                $body
            }
            EntityKind::DbConnection => {
                type $t = DbConnection;
                $body
            }
            EntityKind::Snippet => {
                type $t = Snippet;
                $body
            }
            EntityKind::SavedQuery => {
                type $t = SavedQuery;
                $body
            }
            EntityKind::Forward => {
                type $t = Forward;
                $body
            }
            EntityKind::Workspace => {
                type $t = Workspace;
                $body
            }
            EntityKind::Credential => {
                type $t = Credential;
                $body
            }
            EntityKind::ObserveSource => {
                type $t = ObserveSource;
                $body
            }
            EntityKind::Dashboard => {
                type $t = Dashboard;
                $body
            }
            EntityKind::Widget => {
                type $t = Widget;
                $body
            }
            EntityKind::ServiceLink => {
                type $t = ServiceLink;
                $body
            }
            EntityKind::RemoteDesktop => {
                type $t = RemoteDesktop;
                $body
            }
            EntityKind::TerminalConnection => {
                type $t = TerminalConnection;
                $body
            }
            EntityKind::ForgeAccount => {
                type $t = ForgeAccount;
                $body
            }
            EntityKind::BoardAccount => {
                type $t = BoardAccount;
                $body
            }
            EntityKind::BoardLink => {
                type $t = BoardLink;
                $body
            }
            EntityKind::Setting
            | EntityKind::Secret
            | EntityKind::KnownHost
            | EntityKind::SyncConfig
            | EntityKind::Notebook
            | EntityKind::NoteFolder
            | EntityKind::Note
            | EntityKind::NoteFile
            | EntityKind::ApiCollection
            | EntityKind::ApiFolder
            | EntityKind::ApiRequest
            | EntityKind::ApiExample
            | EntityKind::ApiEnvironment
            | EntityKind::ApiSpec
            | EntityKind::ApiLocal => Err(Error::invalid("this kind has its own API")),
        }
    };
}

impl Store {
    pub(crate) async fn read(&self, kind: &str, id: &str) -> Result<Option<Change>> {
        let vault = self.unlocked()?;
        sqlx::query("SELECT kind, id, data FROM records WHERE kind = ? AND id = ?")
            .bind(kind)
            .bind(id)
            .fetch_optional(&self.0.pool)
            .await
            .map_err(db)?
            .map(|row| decode_row(&vault, &row))
            .transpose()
    }

    async fn read_fields(&self, kind: EntityKind, id: &str) -> Result<Option<Fields>> {
        Ok(self
            .read(kind.as_str(), id)
            .await?
            .as_ref()
            .and_then(Change::view))
    }

    /// `NotFound` if it does not exist or was deleted.
    pub async fn get<T: Entity>(&self, id: &str) -> Result<T> {
        let fields = self
            .read_fields(T::KIND, id)
            .await?
            .ok_or_else(|| Error::not_found(T::KIND.as_str()))?;
        decode_entity(id, fields)
    }

    /// All records of the type, in local creation order.
    pub async fn list<T: Entity>(&self) -> Result<Vec<T>> {
        let vault = self.unlocked()?;
        let rows = sqlx::query("SELECT kind, id, data FROM records WHERE kind = ? ORDER BY rowid")
            .bind(T::KIND.as_str())
            .fetch_all(&self.0.pool)
            .await
            .map_err(db)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            let record = decode_row(&vault, row)?;
            if let Some(fields) = record.view() {
                out.push(decode_entity(&record.id, fields)?);
            }
        }
        Ok(out)
    }

    /// Creates (an empty id gets a new one) or updates, writing only the changed fields. Returns
    /// the record as it ended up.
    pub async fn save<T: Entity>(&self, entity: &T) -> Result<T> {
        let mut fields = to_fields(entity)?;
        fields.remove("id");
        let id = match entity.id() {
            "" => hostdeck_core::new_id(),
            id => id.to_owned(),
        };
        let mut w = self.writer().await?;
        w.edit(T::KIND.as_str(), &id, |raw| match raw {
            Some(raw) => diff::<T>(raw, fields),
            None => Ok(fields),
        })
        .await?;
        w.commit().await?;
        self.get(&id).await
    }

    pub async fn delete<T: Entity>(&self, id: &str) -> Result<()> {
        self.delete_kind(T::KIND, id).await
    }

    /// JSON versions for the IPC commands, only for the types the UI can edit.
    pub async fn get_json(&self, kind: EntityKind, id: &str) -> Result<Value> {
        editable!(kind, T => Ok(serde_json::to_value(self.get::<T>(id).await?)?))
    }

    pub async fn list_json(&self, kind: EntityKind) -> Result<Vec<Value>> {
        editable!(kind, T => self
            .list::<T>()
            .await?
            .iter()
            .map(|e| Ok(serde_json::to_value(e)?))
            .collect())
    }

    pub async fn save_json(&self, kind: EntityKind, value: Value) -> Result<Value> {
        editable!(kind, T => {
            let entity: T = serde_json::from_value(value)
                .map_err(|_| Error::invalid(format!("invalid {}", kind.as_str())))?;
            Ok(serde_json::to_value(self.save(&entity).await?)?)
        })
    }

    pub async fn delete_json(&self, kind: EntityKind, id: &str) -> Result<()> {
        match kind {
            EntityKind::Credential => return self.delete_credential(id).await,
            EntityKind::ObserveSource => return self.delete_source(id).await,
            EntityKind::ForgeAccount => return self.delete_forge_account(id).await,
            EntityKind::BoardAccount => return self.delete_board_account(id).await,
            EntityKind::Dashboard => return self.delete_dashboard(id).await,
            _ => {}
        }
        editable!(kind, T => self.delete::<T>(id).await)
    }

    async fn delete_kind(&self, kind: EntityKind, id: &str) -> Result<()> {
        let mut w = self.writer().await?;
        w.delete(kind.as_str(), id).await?;
        w.commit().await
    }

    pub async fn preferences(&self) -> Result<Preferences> {
        let raw = self.read_fields(EntityKind::Setting, PREFERENCES).await?;
        decode_lenient(&raw.unwrap_or_default())
    }

    /// Writes only what differs from the effective value. That way a new device does not impose the
    /// factory defaults on the others.
    pub async fn set_preferences(&self, value: &Preferences) -> Result<()> {
        let new = to_fields(value)?;
        let mut w = self.writer().await?;
        w.edit(EntityKind::Setting.as_str(), PREFERENCES, |raw| {
            diff::<Preferences>(raw.unwrap_or(&Fields::new()), new)
        })
        .await?;
        w.commit().await
    }

    pub async fn keymap(&self) -> Result<Keymap> {
        let raw = self.read_fields(EntityKind::Setting, KEYMAP).await?;
        Ok(raw
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(k, v)| Some((k, v.as_str()?.to_owned())))
            .collect())
    }

    /// Each action is a field: different shortcuts edited on two devices add up.
    pub async fn set_keymap(&self, value: &Keymap) -> Result<()> {
        let new = to_fields(value)?;
        let mut w = self.writer().await?;
        w.edit(EntityKind::Setting.as_str(), KEYMAP, |raw| {
            let empty = Fields::new();
            let raw = raw.unwrap_or(&empty);
            // A field cannot be removed from the record; `null` marks a removed shortcut.
            let removed = raw
                .iter()
                .filter(|(k, v)| v.is_string() && !new.contains_key(*k))
                .map(|(k, _)| (k.clone(), Value::Null))
                .collect::<Vec<_>>();
            Ok(new
                .into_iter()
                .filter(|(k, v)| raw.get(k) != Some(v))
                .chain(removed)
                .collect())
        })
        .await?;
        w.commit().await
    }

    /// Writes a secret and returns the id to reference in the entity. `None` creates one.
    pub async fn secret_set(&self, id: Option<&str>, value: &Secret) -> Result<String> {
        let id = id
            .filter(|id| !id.is_empty())
            .map_or_else(hostdeck_core::new_id, str::to_owned);
        let new = Value::from(value.expose());
        let mut w = self.writer().await?;
        w.edit(EntityKind::Secret.as_str(), &id, |raw| {
            let same = raw.and_then(|r| r.get("value")) == Some(&new);
            Ok(if same {
                Fields::new()
            } else {
                Fields::from_iter([("value".to_owned(), new)])
            })
        })
        .await?;
        w.commit().await?;
        Ok(id)
    }

    pub async fn secret_get(&self, id: &str) -> Result<Secret> {
        let missing = || Error::not_found("secret");
        let record = self
            .read(EntityKind::Secret.as_str(), id)
            .await?
            .filter(Change::is_alive)
            .ok_or_else(missing)?;
        // Read straight from the cell, which wipes itself when it goes out of scope.
        record
            .fields
            .get("value")
            .and_then(|c| c.value.as_str())
            .map(Secret::new)
            .ok_or_else(missing)
    }

    pub async fn secret_delete(&self, id: &str) -> Result<()> {
        self.delete_kind(EntityKind::Secret, id).await
    }
}

impl Store {
    pub(crate) fn seal_json<T: Serialize>(&self, kind: &str, id: &str, v: &T) -> Result<Vec<u8>> {
        let plain = Zeroizing::new(serde_json::to_vec(v)?);
        self.unlocked()?.seal(kind, id, &plain)
    }

    pub(crate) fn open_json<T: DeserializeOwned>(
        &self,
        kind: &str,
        id: &str,
        data: &[u8],
    ) -> Result<T> {
        let plain = self.unlocked()?.open(kind, id, data)?;
        serde_json::from_slice(&plain)
            .map_err(|_| Error::new(ErrorCode::Corrupted, "stored value cannot be read"))
    }
}
