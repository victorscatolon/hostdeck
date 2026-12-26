#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use portopus_core::boards::{BoardAccount, BoardLink};
use portopus_core::model::EntityKind;
use portopus_core::{ErrorCode, Secret};
use portopus_store::Store;
use portopus_vault::KdfParams;

#[tokio::test]
async fn deleting_an_account_takes_its_token_and_its_boards() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("deck.db")).await.unwrap();
    store
        .create_vault_with(Secret::new("master"), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    let secret_id = store.secret_set(None, &Secret::new("tok")).await.unwrap();
    let account = BoardAccount {
        secret_id: Some(secret_id.clone()),
        ..BoardAccount::default()
    };
    let account = store.save(&account).await.unwrap();
    let other = store.save(&BoardAccount::default()).await.unwrap();
    for account_id in [&account.id, &other.id] {
        let link = BoardLink {
            account_id: account_id.clone(),
            ..BoardLink::default()
        };
        store.save(&link).await.unwrap();
    }

    store
        .delete_json(EntityKind::BoardAccount, &account.id)
        .await
        .unwrap();
    let gone = store.secret_get(&secret_id).await.unwrap_err();
    assert_eq!(gone.code, ErrorCode::NotFound);
    let links = store.list::<BoardLink>().await.unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].account_id, other.id);
}
