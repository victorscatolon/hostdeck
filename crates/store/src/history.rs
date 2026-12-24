use hostdeck_core::Result;
use hostdeck_core::db::QueryHistoryItem;
use sqlx::Row;

use crate::{Store, db};

const AAD: &str = "history";
/// Itens mantidos; os mais antigos são descartados.
pub const HISTORY_LIMIT: u32 = 5000;

impl Store {
    /// Local e cifrado: nunca vai para o sync nem para o backup.
    pub async fn history_add(&self, item: &QueryHistoryItem) -> Result<()> {
        self.history_add_limited(item, HISTORY_LIMIT).await
    }

    async fn history_add_limited(&self, item: &QueryHistoryItem, limit: u32) -> Result<()> {
        let id = hostdeck_core::new_id();
        let data = self.seal_json(AAD, &id, item)?;
        let connection = self.unlocked()?.blind_id(AAD, &item.connection_id)?;
        let _guard = self.0.write.lock().await;
        let mut tx = self
            .0
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(db)?;
        let seq = sqlx::query("INSERT INTO history (id, connection, data) VALUES (?, ?, ?)")
            .bind(id)
            .bind(connection)
            .bind(data)
            .execute(&mut *tx)
            .await
            .map_err(db)?
            .last_insert_rowid();
        // `seq` só cresce, mas pode ter lacunas depois de limpar; por isso a contagem.
        sqlx::query(
            "DELETE FROM history WHERE seq <= (
                SELECT seq FROM history WHERE seq <= ? ORDER BY seq DESC LIMIT 1 OFFSET ?)",
        )
        .bind(seq)
        .bind(limit)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)
    }

    /// Mais recentes primeiro. `search` ignora maiúsculas e procura no SQL.
    pub async fn history(
        &self,
        connection_id: Option<&str>,
        search: &str,
        limit: u32,
    ) -> Result<Vec<QueryHistoryItem>> {
        let vault = self.unlocked()?;
        let connection = connection_id.map(|c| vault.blind_id(AAD, c)).transpose()?;
        let search = search.trim().to_lowercase();
        let mut out = Vec::new();
        let mut before = i64::MAX;
        // Decifra em páginas: a busca costuma terminar bem antes do fim.
        loop {
            let rows = sqlx::query(
                "SELECT seq, id, data FROM history
                 WHERE seq < ?1 AND (?2 IS NULL OR connection = ?2)
                 ORDER BY seq DESC LIMIT 200",
            )
            .bind(before)
            .bind(connection.as_deref())
            .fetch_all(&self.0.pool)
            .await
            .map_err(db)?;
            if rows.is_empty() {
                return Ok(out);
            }
            for row in rows {
                if out.len() >= limit as usize {
                    return Ok(out);
                }
                before = row.try_get(0).map_err(db)?;
                let id: String = row.try_get(1).map_err(db)?;
                let data: Vec<u8> = row.try_get(2).map_err(db)?;
                let item: QueryHistoryItem = self.open_json(AAD, &id, &data)?;
                if search.is_empty() || item.sql.to_lowercase().contains(&search) {
                    out.push(item);
                }
            }
        }
    }

    pub async fn history_clear(&self, connection_id: Option<&str>) -> Result<()> {
        let connection = connection_id
            .map(|c| self.unlocked()?.blind_id(AAD, c))
            .transpose()?;
        let _guard = self.0.write.lock().await;
        sqlx::query("DELETE FROM history WHERE ?1 IS NULL OR connection = ?1")
            .bind(connection)
            .execute(&self.0.pool)
            .await
            .map_err(db)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hostdeck_core::Secret;
    use hostdeck_vault::KdfParams;

    #[tokio::test]
    async fn oldest_items_are_dropped_above_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("h.db")).await.unwrap();
        store
            .create_vault_with(Secret::new("m"), KdfParams::INSECURE_FAST)
            .await
            .unwrap();
        for i in 0..25u64 {
            let item = QueryHistoryItem {
                id: i.to_string(),
                connection_id: "c".into(),
                sql: "SELECT 1".into(),
                executed_at: i,
                elapsed_ms: 1,
                rows: 0,
                error: None,
            };
            store.history_add_limited(&item, 10).await.unwrap();
        }
        let all = store.history(None, "", u32::MAX).await.unwrap();
        assert_eq!(all.len(), 10);
        assert_eq!((all[0].id.as_str(), all[9].id.as_str()), ("24", "15"));
    }
}
