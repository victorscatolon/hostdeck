use hostdeck_core::model::EntityKind;
use hostdeck_core::observe::{Dashboard, ObserveSource, ServiceLink, Widget};
use hostdeck_core::{ErrorCode, Result};

use crate::Store;

impl Store {
    /// Deletes the source with its token and its favourite applications. The widgets stay, without
    /// a source that answers, so that another one can be picked.
    pub(crate) async fn delete_source(&self, id: &str) -> Result<()> {
        let source: ObserveSource = self.get(id).await?;
        let links = self.list::<ServiceLink>().await?;
        let mut related: Vec<(EntityKind, String)> = links
            .into_iter()
            .filter(|l| l.source_id == id)
            .map(|l| (EntityKind::ServiceLink, l.id))
            .collect();
        related.extend(source.secret_id.map(|s| (EntityKind::Secret, s)));
        self.delete_with(EntityKind::ObserveSource, id, related)
            .await
    }

    pub(crate) async fn delete_dashboard(&self, id: &str) -> Result<()> {
        let widgets = self.list::<Widget>().await?;
        let related = widgets
            .into_iter()
            .filter(|w| w.dashboard_id == id)
            .map(|w| (EntityKind::Widget, w.id))
            .collect();
        self.delete_with(EntityKind::Dashboard, id, related).await
    }

    pub(crate) async fn delete_with(
        &self,
        kind: EntityKind,
        id: &str,
        related: Vec<(EntityKind, String)>,
    ) -> Result<()> {
        let mut w = self.writer().await?;
        w.delete(kind.as_str(), id).await?;
        for (kind, id) in related {
            match w.delete(kind.as_str(), &id).await {
                // It may never have been synced to this device.
                Err(e) if e.code == ErrorCode::NotFound => {}
                r => r?,
            }
        }
        w.commit().await
    }

    /// Writes an imported dashboard at once. Ids are new.
    pub async fn add_dashboard(
        &self,
        dashboard: &Dashboard,
        widgets: &[Widget],
    ) -> Result<Dashboard> {
        let saved = self.save(dashboard).await?;
        for widget in widgets {
            let widget = Widget {
                id: String::new(),
                dashboard_id: saved.id.clone(),
                ..widget.clone()
            };
            if let Err(e) = self.save(&widget).await {
                // Half a dashboard is worse than none.
                self.delete_dashboard(&saved.id).await?;
                return Err(e);
            }
        }
        Ok(saved)
    }
}
