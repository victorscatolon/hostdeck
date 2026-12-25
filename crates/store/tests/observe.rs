#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use hostdeck_core::model::EntityKind;
use hostdeck_core::observe::{Dashboard, ObserveSource, ServiceLink, SourceRef, Widget};
use hostdeck_core::{ErrorCode, Secret};
use hostdeck_store::Store;
use hostdeck_vault::KdfParams;
use tempfile::TempDir;

async fn new_store() -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("deck.db")).await.unwrap();
    store
        .create_vault_with(Secret::new("master"), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    (dir, store)
}

fn widget(dashboard_id: &str, source_id: &str) -> Widget {
    Widget {
        dashboard_id: dashboard_id.into(),
        source: Some(SourceRef::Source {
            source_id: source_id.into(),
        }),
        ..Widget::default()
    }
}

#[tokio::test]
async fn deleting_a_source_takes_its_token_but_not_the_widgets() {
    let (_dir, store) = new_store().await;
    let secret_id = store.secret_set(None, &Secret::new("tok")).await.unwrap();
    let source = ObserveSource {
        name: "prod".into(),
        secret_id: Some(secret_id.clone()),
        ..ObserveSource::default()
    };
    let source = store.save(&source).await.unwrap();
    let other = store.save(&ObserveSource::default()).await.unwrap();
    for source_id in [&source.id, &other.id] {
        let link = ServiceLink {
            source_id: source_id.clone(),
            ..ServiceLink::default()
        };
        store.save(&link).await.unwrap();
    }
    store.save(&widget("d", &source.id)).await.unwrap();

    store
        .delete_json(EntityKind::ObserveSource, &source.id)
        .await
        .unwrap();
    let gone = store.secret_get(&secret_id).await.unwrap_err();
    assert_eq!(gone.code, ErrorCode::NotFound);
    let links = store.list::<ServiceLink>().await.unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].source_id, other.id);
    assert_eq!(store.list::<Widget>().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_dashboard_and_its_widgets_come_and_go_together() {
    let (_dir, store) = new_store().await;
    let kept = store.save(&widget("another", "s")).await.unwrap();
    let dashboard = Dashboard {
        name: "Shop".into(),
        ..Dashboard::default()
    };
    // The ids of the file are not used: they could belong to a record that exists.
    let imported = Widget {
        id: kept.id.clone(),
        title: "CPU".into(),
        ..Widget::default()
    };
    let saved = store
        .add_dashboard(&dashboard, &[imported.clone(), imported])
        .await
        .unwrap();
    let mine = |all: Vec<Widget>| {
        all.into_iter()
            .filter(|w| w.dashboard_id == saved.id)
            .count()
    };
    assert_eq!(mine(store.list().await.unwrap()), 2);

    store
        .delete_json(EntityKind::Dashboard, &saved.id)
        .await
        .unwrap();
    assert_eq!(store.list::<Widget>().await.unwrap(), vec![kept]);
}
