#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use portopus_core::forge::ForgeAccount;
use portopus_core::model::EntityKind;
use portopus_core::{ErrorCode, Secret};
use portopus_store::Store;
use portopus_vault::KdfParams;

#[tokio::test]
async fn deleting_an_account_takes_its_token() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("deck.db")).await.unwrap();
    store
        .create_vault_with(Secret::new("master"), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    let secret_id = store.secret_set(None, &Secret::new("tok")).await.unwrap();
    let account = store
        .save(&ForgeAccount {
            secret_id: Some(secret_id.clone()),
            ..ForgeAccount::default()
        })
        .await
        .unwrap();
    assert!(account.notify_reviews);
    store
        .delete_json(EntityKind::ForgeAccount, &account.id)
        .await
        .unwrap();
    let gone = store.secret_get(&secret_id).await.unwrap_err();
    assert_eq!(gone.code, ErrorCode::NotFound);
}
