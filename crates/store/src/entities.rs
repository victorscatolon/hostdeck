use hostdeck_core::model::{
    DbConnection, Entity, EntityKind, Forward, Group, Host, Identity, Keymap, Preferences,
    SavedQuery, Snippet, Workspace,
};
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

fn to_fields<T: Serialize>(value: &T) -> Result<Fields> {
    match serde_json::to_value(value)? {
        Value::Object(map) => Ok(map),
        _ => Err(Error::internal("entity must serialize to an object")),
    }
}

/// Compara com o que esta versão entende do registro gravado: um campo novo com valor padrão, ou
/// um que ela não sabe ler, não conta como edição.
fn diff<T: Serialize + DeserializeOwned>(raw: &Fields, new: Fields) -> Result<Fields> {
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

fn decode_entity<T: DeserializeOwned>(id: &str, mut fields: Fields) -> Result<T> {
    fields.insert("id".into(), id.into());
    decode_lenient(&fields)
}

/// Despacha um `EntityKind` editável para o tipo correspondente.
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
            EntityKind::Setting
            | EntityKind::Secret
            | EntityKind::KnownHost
            | EntityKind::SyncConfig => Err(Error::invalid("this kind has its own API")),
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

    /// `NotFound` se não existir ou tiver sido excluído.
    pub async fn get<T: Entity>(&self, id: &str) -> Result<T> {
        let fields = self
            .read_fields(T::KIND, id)
            .await?
            .ok_or_else(|| Error::not_found(T::KIND.as_str()))?;
        decode_entity(id, fields)
    }

    /// Todos os registros do tipo, na ordem de criação local.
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

    /// Cria (id vazio recebe um novo) ou atualiza, gravando só os campos alterados. Devolve o
    /// registro como ficou.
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

    /// Versões em JSON para os comandos IPC, só dos tipos editáveis pela interface.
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

    /// Grava só o que difere do valor efetivo. Assim um dispositivo novo não impõe os padrões de
    /// fábrica aos demais.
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

    /// Cada ação é um campo: atalhos diferentes editados em dois dispositivos se somam.
    pub async fn set_keymap(&self, value: &Keymap) -> Result<()> {
        let new = to_fields(value)?;
        let mut w = self.writer().await?;
        w.edit(EntityKind::Setting.as_str(), KEYMAP, |raw| {
            let empty = Fields::new();
            let raw = raw.unwrap_or(&empty);
            // Campo não pode ser removido do registro; `null` marca o atalho retirado.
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

    /// Grava um segredo e devolve o id a referenciar na entidade. `None` cria.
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
        // Lido direto da célula, que se apaga ao sair de escopo.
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
