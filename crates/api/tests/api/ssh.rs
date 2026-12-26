//! Requests that go through an SSH host.
use super::*;
use portopus_core::ssh::*;
use portopus_ssh::SshManager;

struct Trusts;
#[async_trait]
impl SshDelegate for Trusts {
    async fn known_keys(&self, _: &str, _: u16) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
    async fn confirm_new_key(&self, _: HostKeyInfo) -> Result<HostKeyDecision> {
        Ok(HostKeyDecision::Accept)
    }
    async fn remember_key(&self, _: HostKeyInfo) -> Result<()> {
        Ok(())
    }
    async fn answer_prompts(&self, _: AuthPrompt) -> Result<Vec<Secret>> {
        Err(Error::cancelled())
    }
}

#[derive(Clone)]
struct Hosts(SshManager);
#[async_trait]
impl HostDialer for Hosts {
    async fn channels(&self, cancel: &CancellationToken) -> Result<Arc<dyn SshChannels>> {
        let server = std::env::var("PORTOPUS_TEST_SSH");
        let server = server.unwrap_or_else(|_| "127.0.0.1:42022".to_owned());
        let (address, port) = server.rsplit_once(':').unwrap();
        let target = SshTarget {
            host_id: "deck".into(),
            label: "test".into(),
            address: address.into(),
            port: port.parse().unwrap(),
            username: "deck".into(),
            auth: vec![SshAuth::Password(Secret::new("deck-test"))],
            jumps: vec![],
            keepalive_secs: 15,
            auto_reconnect: false,
        };
        Ok(Arc::new(self.0.connect(target, cancel).await?))
    }
}
impl ApiHosts for Hosts {
    fn dialer(&self, id: &str) -> Arc<dyn HostDialer> {
        assert_eq!(id, "deck");
        Arc::new(self.clone())
    }
}

/// The name only exists in the network of the containers.
#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn reaches_a_service_behind_a_host() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("deck.db")).await.unwrap();
    let hosts = Arc::new(Hosts(SshManager::new(Arc::new(Trusts))));
    let api = Api::start(store.clone(), ApiOptions { hosts, ..options() }).unwrap();
    store
        .create_vault_with(Secret::new("master"), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    let mut shop = ApiCollection {
        name: "Inside".into(),
        proxy: "direct".into(),
        host_id: Some("deck".into()),
        ..ApiCollection::default()
    };
    shop.auth = auth(
        ApiAuthKind::Basic,
        &[("username", "deck"), ("password", "deck-test")],
    );
    let shop = api.collection_save(shop).await.unwrap();
    let request = ApiRequest {
        collection_id: shop.id.clone(),
        name: "List".into(),
        method: "PROPFIND".into(),
        url: "http://webdav:8080/".into(),
        headers: vec![param("Depth", "0")],
        ..ApiRequest::default()
    };
    let call = ApiCall {
        request,
        environment_id: None,
        host_id: None,
    };
    let cancel = CancellationToken::new();
    let result = api.send(call.clone(), &Quiet, &cancel).await.unwrap();
    assert!(result.failure.is_none(), "{:?}", result.failure);
    let response = result.response.unwrap();
    assert_eq!(response.status, 207);
    let text = api.response_text(&response.id, false, "", 10_000);
    assert!(text.await.unwrap().text.contains("multistatus"));

    // Without the host, the name does not exist.
    let shop = ApiCollection {
        host_id: None,
        ..shop
    };
    api.collection_save(shop).await.unwrap();
    let result = api.send(call, &Quiet, &cancel).await.unwrap();
    assert!(result.failure.is_some());
}
