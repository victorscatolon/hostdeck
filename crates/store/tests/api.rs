#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use hostdeck_core::api::*;
use hostdeck_core::model::EntityKind;
use hostdeck_core::{ErrorCode, Secret};
use hostdeck_store::{ApiRecord, ApiWrite, Change, Store, api_revision, local_secret_id};
use hostdeck_vault::KdfParams;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tempfile::TempDir;

struct Device {
    _dir: TempDir,
    store: Store,
    clock: Arc<AtomicU64>,
}

async fn device() -> Device {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(AtomicU64::new(1_000_000_000));
    let now = clock.clone();
    let store = Store::open_with_time(&dir.path().join("deck.db"), move || {
        now.load(Ordering::SeqCst)
    })
    .await
    .unwrap();
    store
        .create_vault_with(Secret::new("master"), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    store.sync_attach("sync", &1).await.unwrap();
    Device {
        _dir: dir,
        store,
        clock,
    }
}

impl Device {
    async fn save(&self, save: Vec<ApiRecord>) {
        self.clock.fetch_add(1, Ordering::SeqCst);
        let write = ApiWrite {
            save,
            ..ApiWrite::default()
        };
        self.store.api_write(&write).await.unwrap();
    }
    async fn take_outbox(&self) -> Vec<Change> {
        let mut out = Vec::new();
        while let Some(batch) = self.store.outbox_batch(1 << 20).await.unwrap() {
            out.extend(batch.changes);
            self.store.outbox_ack(batch.last, "sync", &1).await.unwrap();
        }
        out
    }
    async fn receive(&self, changes: &[Change]) {
        self.store
            .apply_remote(changes.to_vec(), None)
            .await
            .unwrap();
    }
    async fn request(&self, id: &str) -> ApiRequest {
        self.store.get(id).await.unwrap()
    }
}

fn request(id: &str, url: &str) -> ApiRequest {
    ApiRequest {
        id: id.into(),
        collection_id: "c".into(),
        name: format!("Request {id}"),
        url: url.into(),
        ..ApiRequest::default()
    }
}

async fn pair() -> (Device, Device) {
    let (a, b) = (device().await, device().await);
    a.save(vec![
        ApiRecord::Collection(ApiCollection {
            id: "c".into(),
            name: "Shop".into(),
            ..ApiCollection::default()
        }),
        ApiRecord::Request(request("r1", "https://one")),
        ApiRecord::Request(request("r2", "https://two")),
        ApiRecord::Example(ApiExample {
            id: "e".into(),
            collection_id: "c".into(),
            request_id: "r1".into(),
            name: "OK".into(),
            ..ApiExample::default()
        }),
    ])
    .await;
    b.receive(&a.take_outbox().await).await;
    (a, b)
}

#[tokio::test]
async fn devices_editing_different_requests_keep_both() {
    let (a, b) = pair().await;
    a.save(vec![ApiRecord::Request(request("r1", "https://one/a"))])
        .await;
    b.save(vec![ApiRecord::Request(request("r2", "https://two/b"))])
        .await;
    let (from_a, from_b) = (a.take_outbox().await, b.take_outbox().await);
    a.receive(&from_b).await;
    b.receive(&from_a).await;
    for d in [&a, &b] {
        assert_eq!(d.request("r1").await.url, "https://one/a");
        assert_eq!(d.request("r2").await.url, "https://two/b");
        assert!(d.store.conflicts().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn the_same_request_merges_by_field_and_lists_what_lost() {
    let (a, b) = pair().await;
    let mut on_a = request("r1", "https://one/a");
    on_a.description = "from a".into();
    on_a.sort = 1.0;
    a.save(vec![ApiRecord::Request(on_a)]).await;
    b.clock.fetch_add(10, Ordering::SeqCst);
    let mut on_b = request("r1", "https://one/b");
    on_b.method = "POST".into();
    on_b.sort = 2.0;
    b.save(vec![ApiRecord::Request(on_b)]).await;
    let mut example: ApiExample = a.store.get("e").await.unwrap();
    example.body = "a".into();
    a.save(vec![ApiRecord::Example(example.clone())]).await;
    example.body = "b".into();
    b.save(vec![ApiRecord::Example(example)]).await;
    let (from_a, from_b) = (a.take_outbox().await, b.take_outbox().await);
    a.receive(&from_b).await;
    b.receive(&from_a).await;
    for d in [&a, &b] {
        let merged = d.request("r1").await;
        assert_eq!(merged.url, "https://one/b");
        assert_eq!(merged.method, "POST");
        assert_eq!(merged.description, "from a");
        // The order loses silently.
        let mut conflicts = d.store.conflicts().await.unwrap();
        conflicts.sort_by(|a, b| a.field.cmp(&b.field));
        let found: Vec<_> = conflicts
            .iter()
            .map(|c| (c.kind, c.entity_name.as_str(), c.field.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                (EntityKind::ApiExample, "Request r1 / OK", "body"),
                (EntityKind::ApiRequest, "Request r1", "url"),
            ]
        );
    }
    let conflict = a.store.conflicts().await.unwrap();
    let url = conflict.iter().find(|c| c.field == "url").unwrap();
    a.store.restore_conflict(&url.id).await.unwrap();
    assert_eq!(a.request("r1").await.url, "https://one/a");
}

#[tokio::test]
async fn what_is_local_never_syncs() {
    let (a, b) = pair().await;
    a.store.set_include_secrets(true).await.unwrap();
    let local = local_secret_id();
    a.store
        .api_write(&ApiWrite {
            save: vec![ApiRecord::Local(ApiLocal {
                id: "c".into(),
                ..ApiLocal::default()
            })],
            secrets: vec![
                (local.clone(), Secret::new("only here")),
                ("shared".into(), Secret::new("everywhere")),
            ],
            ..ApiWrite::default()
        })
        .await
        .unwrap();
    let kinds = |changes: &[Change]| -> Vec<String> {
        changes
            .iter()
            .filter(|c| c.kind == "secret" || c.kind == "apiLocal")
            .map(|c| c.id.clone())
            .collect()
    };
    assert_eq!(kinds(&a.take_outbox().await), ["shared"]);
    // Attaching again sends everything that syncs, and only that.
    a.store.sync_attach("sync", &2).await.unwrap();
    assert_eq!(kinds(&a.take_outbox().await), ["shared"]);
    a.store
        .api_write(&ApiWrite {
            forget: vec![local.clone(), "shared".into()],
            ..ApiWrite::default()
        })
        .await
        .unwrap();
    assert!(a.store.secret_get(&local).await.is_err());
    let gone = a.store.tombstones(EntityKind::Secret).await.unwrap();
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0].id, "shared");
    // One that comes from outside is ignored.
    let mut forged = Change::new("secret", &*local);
    forged.fields = a
        .store
        .tombstones(EntityKind::Secret)
        .await
        .unwrap()
        .remove(0)
        .fields;
    b.receive(&[forged]).await;
    assert!(b.store.secret_get(&local).await.is_err());
}

#[tokio::test]
async fn a_write_is_whole_or_nothing() {
    let d = device().await;
    d.save(vec![ApiRecord::Request(request("r1", "https://one"))])
        .await;
    let seen = api_revision(&d.request("r1").await).unwrap();
    d.save(vec![ApiRecord::Request(request("r1", "https://other"))])
        .await;
    let mut write = ApiWrite {
        save: vec![
            ApiRecord::Request(request("r1", "https://mine")),
            ApiRecord::Request(request("r2", "https://two")),
        ],
        secrets: vec![("s".into(), Secret::new("value"))],
        expected: Some(("r1".into(), seen)),
        ..ApiWrite::default()
    };
    let err = d.store.api_write(&write).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::Conflict);
    assert_eq!(d.request("r1").await.url, "https://other");
    assert!(d.store.get::<ApiRequest>("r2").await.is_err());
    assert!(d.store.secret_get("s").await.is_err());
    write.expected = Some(("r1".into(), api_revision(&d.request("r1").await).unwrap()));
    d.store.api_write(&write).await.unwrap();
    assert_eq!(d.request("r1").await.url, "https://mine");
    assert_eq!(d.store.secret_get("s").await.unwrap().expose(), "value");
}

#[tokio::test]
async fn thousands_of_records_are_visited_and_purged() {
    let d = device().await;
    d.save(
        (0..2000)
            .map(|i| ApiRecord::Request(request(&format!("r{i}"), "https://x")))
            .collect(),
    )
    .await;
    let mut ids = Vec::new();
    d.store
        .visit::<ApiRequest>(|r| ids.push(r.id))
        .await
        .unwrap();
    assert_eq!(ids.len(), 2000);
    assert_eq!((ids[0].as_str(), ids[1999].as_str()), ("r0", "r1999"));

    let cookie = ApiCookie {
        name: "sid".into(),
        value: "COOKIEVALUE".into(),
        ..ApiCookie::default()
    };
    d.store.api_cookies_set("c", &[cookie]).await.unwrap();
    d.store.api_cookies_set("other", &[]).await.unwrap();
    assert_eq!(
        d.store.api_cookies("c").await.unwrap()[0].value,
        "COOKIEVALUE"
    );
    d.store
        .api_write(&ApiWrite {
            delete: vec![
                (EntityKind::ApiRequest, "r0".into()),
                (EntityKind::ApiRequest, "missing".into()),
            ],
            purge: vec!["c".into()],
            ..ApiWrite::default()
        })
        .await
        .unwrap();
    assert!(d.store.api_cookies("c").await.unwrap().is_empty());
    assert!(d.store.get::<ApiRequest>("r0").await.is_err());
}
