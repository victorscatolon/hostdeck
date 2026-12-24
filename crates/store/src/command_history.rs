use hostdeck_core::Result;
use hostdeck_core::ssh::CommandHistoryItem;
use sqlx::Row;
use std::collections::HashSet;

use crate::{Store, db};

const AAD: &str = "commandHistory";
/// Commands kept; the oldest are discarded.
pub const COMMAND_HISTORY_LIMIT: u32 = 5000;

impl Store {
    /// Local and encrypted: never goes to the sync or the backup.
    pub async fn command_history_add(&self, item: &CommandHistoryItem) -> Result<()> {
        self.command_history_add_limited(item, COMMAND_HISTORY_LIMIT)
            .await
    }

    async fn command_history_add_limited(
        &self,
        item: &CommandHistoryItem,
        limit: u32,
    ) -> Result<()> {
        let id = hostdeck_core::new_id();
        let data = self.seal_json(AAD, &id, item)?;
        let host = self.command_host(item.host_id.as_deref())?;
        let _guard = self.0.write.lock().await;
        let mut tx = self
            .0
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(db)?;
        sqlx::query("INSERT INTO command_history (id, host, data) VALUES (?, ?, ?)")
            .bind(id)
            .bind(host)
            .bind(data)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        sqlx::query(
            "DELETE FROM command_history WHERE seq <= (
                SELECT seq FROM command_history ORDER BY seq DESC LIMIT 1 OFFSET ?)",
        )
        .bind(limit)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)
    }

    /// The local terminal has a key of its own, so that it can be listed and cleared like a host.
    fn command_host(&self, host_id: Option<&str>) -> Result<String> {
        self.unlocked()?.blind_id(AAD, host_id.unwrap_or(""))
    }

    /// Most recent first, without repeated commands. `None` lists every terminal; `Some(None)` is
    /// the local one. `search` ignores case.
    pub async fn command_history(
        &self,
        host_id: Option<Option<&str>>,
        search: &str,
        limit: u32,
    ) -> Result<Vec<CommandHistoryItem>> {
        let host = host_id.map(|h| self.command_host(h)).transpose()?;
        let search = search.trim().to_lowercase();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut before = i64::MAX;
        loop {
            let rows = sqlx::query(
                "SELECT seq, id, data FROM command_history
                 WHERE seq < ?1 AND (?2 IS NULL OR host = ?2)
                 ORDER BY seq DESC LIMIT 200",
            )
            .bind(before)
            .bind(host.as_deref())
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
                let mut item: CommandHistoryItem = self.open_json(AAD, &id, &data)?;
                if (search.is_empty() || item.command.to_lowercase().contains(&search))
                    && seen.insert(item.command.clone())
                {
                    item.id = id;
                    out.push(item);
                }
            }
        }
    }

    /// Same meaning of `host_id` as in [`Store::command_history`].
    pub async fn command_history_clear(&self, host_id: Option<Option<&str>>) -> Result<()> {
        let host = host_id.map(|h| self.command_host(h)).transpose()?;
        let _guard = self.0.write.lock().await;
        sqlx::query("DELETE FROM command_history WHERE ?1 IS NULL OR host = ?1")
            .bind(host)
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

    fn item(host: Option<&str>, command: &str) -> CommandHistoryItem {
        CommandHistoryItem {
            id: String::new(),
            host_id: host.map(str::to_owned),
            command: command.into(),
            executed_at: 1,
        }
    }

    #[tokio::test]
    async fn lists_by_host_without_repeating_and_drops_the_oldest() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("c.db")).await.unwrap();
        store
            .create_vault_with(Secret::new("m"), KdfParams::INSECURE_FAST)
            .await
            .unwrap();
        for (host, command) in [
            (Some("a"), "ls"),
            (Some("a"), "uptime"),
            (Some("b"), "ls"),
            (None, "dir"),
            (Some("a"), "ls"),
        ] {
            store
                .command_history_add(&item(host, command))
                .await
                .unwrap();
        }
        let list = async |host: Option<Option<&str>>, search: &str| -> Vec<String> {
            let found = store.command_history(host, search, 50).await.unwrap();
            found.into_iter().map(|i| i.command).collect()
        };
        assert_eq!(list(None, "").await, ["ls", "dir", "uptime"]);
        assert_eq!(list(Some(Some("a")), "").await, ["ls", "uptime"]);
        assert_eq!(list(Some(None), "").await, ["dir"]);
        assert_eq!(list(None, "UP").await, ["uptime"]);

        store.command_history_clear(Some(None)).await.unwrap();
        assert_eq!(list(None, "").await, ["ls", "uptime"]);

        store
            .command_history_add_limited(&item(None, "whoami"), 2)
            .await
            .unwrap();
        assert_eq!(list(None, "").await, ["whoami", "ls"]);

        store.lock();
        assert!(store.command_history(None, "", 1).await.is_err());
    }
}
