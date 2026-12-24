//! Fluxo OAuth e APIs de nuvem contra um servidor HTTP local que imita o que usamos de cada
//! serviço. Não substitui a validação com contas reais.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hostdeck_core::ssh::SshChannels;
use hostdeck_core::sync::{OAuthService, SyncProviderConfig};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_store::Store;
use hostdeck_sync::oauth::{Endpoints, OAuthClient, OAuthClients, authorize};
use hostdeck_sync::{ProviderFactory, Providers, SshConnector, SyncProvider, detail};
use hostdeck_vault::KdfParams;
use reqwest::Url;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Cloud {
    challenge: Option<String>,
    refresh: String,
    access: String,
    issued: u32,
    /// Quantas renovações gravaram um refresh token novo.
    files: BTreeMap<String, (String, Vec<u8>)>,
    folders: BTreeMap<String, String>,
    deny: bool,
    /// Próximas respostas da API são 429.
    throttle: u32,
    log: Vec<String>,
}

struct Request {
    method: String,
    url: Url,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl Request {
    fn query(&self, key: &str) -> Option<String> {
        self.url
            .query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
    }
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

type Answer = (u16, Vec<(String, String)>, Vec<u8>);

fn ok(v: &Value) -> Answer {
    (200, vec![], v.to_string().into_bytes())
}
fn status(code: u16) -> Answer {
    (code, vec![], b"{}".to_vec())
}

async fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut data = Vec::new();
    let end = loop {
        if let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        let mut chunk = [0; 4096];
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8(data[..end].to_vec()).unwrap();
    let mut lines = head.lines();
    let mut first = lines.next()?.split(' ');
    let headers: HashMap<String, String> = lines
        .filter_map(|l| l.split_once(": "))
        .map(|(k, v)| (k.to_lowercase(), v.to_owned()))
        .collect();
    let mut body = data[end..].to_vec();
    let len = headers
        .get("content-length")
        .map_or(0, |l| l.parse().unwrap());
    while body.len() < len {
        let mut chunk = [0; 4096];
        let n = stream.read(&mut chunk).await.ok()?;
        body.extend_from_slice(&chunk[..n]);
    }
    let method = first.next()?.to_owned();
    let url = Url::parse("http://server")
        .unwrap()
        .join(first.next()?)
        .unwrap();
    Some(Request {
        method,
        url,
        headers,
        body,
    })
}

fn handle(cloud: &mut Cloud, base: &str, r: &Request) -> Answer {
    let path = percent_decode(r.url.path());
    cloud.log.push(format!("{} {path}", r.method));
    if path == "/authorize" {
        assert_eq!(r.query("code_challenge_method").as_deref(), Some("S256"));
        cloud.challenge = r.query("code_challenge");
        let mut back = Url::parse(&r.query("redirect_uri").unwrap()).unwrap();
        let state = r.query("state").unwrap();
        if cloud.deny {
            back.query_pairs_mut()
                .append_pair("error", "access_denied")
                .append_pair("state", &state);
        } else {
            back.query_pairs_mut()
                .append_pair("code", "the-code")
                .append_pair("state", &state);
        }
        return (302, vec![("Location".into(), back.into())], vec![]);
    }
    if path == "/token" {
        let form: HashMap<String, String> = Url::parse(&format!(
            "http://x/?{}",
            String::from_utf8(r.body.clone()).unwrap()
        ))
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect();
        assert_eq!(form["client_id"], "client");
        assert_eq!(form["client_secret"], "not-secret");
        let valid = match form["grant_type"].as_str() {
            "authorization_code" => {
                let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&form["code_verifier"]));
                form["code"] == "the-code" && cloud.challenge.as_ref() == Some(&challenge)
            }
            _ => form["refresh_token"] == cloud.refresh,
        };
        if !valid {
            return (400, vec![], br#"{"error":"invalid_grant"}"#.to_vec());
        }
        cloud.issued += 1;
        cloud.access = format!("access-{}", cloud.issued);
        cloud.refresh = format!("refresh-{}", cloud.issued);
        return ok(&json!({
            "access_token": cloud.access, "refresh_token": cloud.refresh, "expires_in": 3600,
        }));
    }
    if r.headers.get("authorization") != Some(&format!("Bearer {}", cloud.access)) {
        return status(401);
    }
    if cloud.throttle > 0 {
        cloud.throttle -= 1;
        return (429, vec![("Retry-After".into(), "0".into())], vec![]);
    }
    if path.starts_with("/2/files/") {
        dropbox(cloud, &path, r)
    } else if path.contains("/drive/v3/files") {
        drive(cloud, &path, r)
    } else {
        graph(cloud, base, &path, r)
    }
}

fn dropbox(cloud: &mut Cloud, path: &str, r: &Request) -> Answer {
    let arg = || -> Value { serde_json::from_str(&r.headers["dropbox-api-arg"]).unwrap() };
    match path.trim_start_matches("/2/files/") {
        "upload" => {
            let name = arg()["path"].as_str().unwrap().to_owned();
            if cloud.files.contains_key(&name) {
                return status(409);
            }
            cloud.files.insert(name, (String::new(), r.body.clone()));
            ok(&json!({}))
        }
        "download" => match cloud.files.get(arg()["path"].as_str().unwrap()) {
            Some((_, data)) => (200, vec![], data.clone()),
            None => status(409),
        },
        "delete_v2" => match cloud.files.remove(r.json()["path"].as_str().unwrap()) {
            Some(_) => ok(&json!({})),
            None => status(409),
        },
        // Páginas de um item, para exercitar a continuação.
        list => {
            let body = r.json();
            let offset: usize = match list {
                "list_folder" => 0,
                _ => body["cursor"].as_str().unwrap().parse().unwrap(),
            };
            if cloud.files.is_empty() {
                return status(409);
            }
            let entries: Vec<Value> = cloud
                .files
                .keys()
                .skip(offset)
                .take(1)
                .map(|n| json!({".tag": "file", "name": n.rsplit('/').next()}))
                .collect();
            ok(&json!({
                "entries": entries,
                "cursor": (offset + 1).to_string(),
                "has_more": offset + 1 < cloud.files.len(),
            }))
        }
    }
}

fn drive(cloud: &mut Cloud, path: &str, r: &Request) -> Answer {
    let id = path.rsplit('/').next().unwrap().to_owned();
    match (r.method.as_str(), id.as_str()) {
        ("GET", "files") => {
            let q = r.query("q").unwrap();
            let quoted: Vec<&str> = q.split('\'').skip(1).step_by(2).collect();
            let offset: usize = r.query("pageToken").map_or(0, |t| t.parse().unwrap());
            let all: Vec<Value> = if q.contains("mimeType") {
                cloud
                    .folders
                    .iter()
                    .filter(|(_, n)| *n == quoted[0])
                    .map(|(id, n)| json!({"id": id, "name": n}))
                    .collect()
            } else {
                let by_name = q.starts_with("name");
                cloud
                    .files
                    .iter()
                    .filter(|(_, (n, _))| !by_name || n == quoted[0])
                    .map(|(id, (n, _))| json!({"id": id, "name": n}))
                    .collect()
            };
            let mut page = json!({"files": all.iter().skip(offset).take(1).collect::<Vec<_>>()});
            if offset + 1 < all.len() {
                page["nextPageToken"] = (offset + 1).to_string().into();
            }
            ok(&page)
        }
        ("POST", "files") if path.starts_with("/upload") => {
            let content_type = &r.headers["content-type"];
            let boundary = content_type.split("boundary=").nth(1).unwrap();
            let text = r.body.as_slice();
            let marker = format!("--{boundary}");
            let cut = |from: usize, what: &[u8]| {
                from + text[from..]
                    .windows(what.len())
                    .position(|w| w == what)
                    .unwrap()
            };
            let meta_start = cut(0, b"\r\n\r\n") + 4;
            let meta_end = cut(meta_start, format!("\r\n{marker}").as_bytes());
            let data_start = cut(meta_end + 2, b"\r\n\r\n") + 4;
            let data_end = cut(data_start, format!("\r\n{marker}--").as_bytes());
            let meta: Value = serde_json::from_slice(&text[meta_start..meta_end]).unwrap();
            assert!(
                cloud
                    .folders
                    .contains_key(meta["parents"][0].as_str().unwrap())
            );
            let id = format!("file{}", cloud.files.len() + cloud.log.len());
            cloud.files.insert(
                id.clone(),
                (
                    meta["name"].as_str().unwrap().into(),
                    text[data_start..data_end].to_vec(),
                ),
            );
            ok(&json!({"id": id}))
        }
        ("POST", "files") => {
            let id = format!("folder{}", cloud.folders.len());
            let name = r.json()["name"].as_str().unwrap().to_owned();
            cloud.folders.insert(id.clone(), name);
            ok(&json!({"id": id}))
        }
        ("GET", id) => match cloud.files.get(id) {
            Some((_, data)) => (200, vec![], data.clone()),
            None => status(404),
        },
        ("DELETE", id) => match cloud.files.remove(id) {
            Some(_) => status(204),
            None => status(404),
        },
        _ => status(405),
    }
}

fn graph(cloud: &mut Cloud, base: &str, path: &str, r: &Request) -> Answer {
    let rest = path.strip_prefix("/v1.0/me/drive/special/approot").unwrap();
    let file = |rest: &str| {
        rest.trim_start_matches(":/")
            .trim_end_matches(":/content")
            .to_owned()
    };
    match r.method.as_str() {
        "GET" if rest.ends_with("/children") => {
            let offset: usize = r.query("skip").map_or(0, |t| t.parse().unwrap());
            let items: Vec<Value> = cloud
                .files
                .keys()
                .skip(offset)
                .take(1)
                .map(|n| json!({"name": n.rsplit('/').next(), "file": {}}))
                .collect();
            let mut page = json!({"value": items});
            if offset + 1 < cloud.files.len() {
                page["@odata.nextLink"] =
                    format!("{base}{}?skip={}", r.url.path(), offset + 1).into();
            }
            ok(&page)
        }
        "GET" => match cloud.files.get(&file(rest)) {
            Some((_, data)) => (200, vec![], data.clone()),
            None => status(404),
        },
        "PUT" => {
            assert_eq!(
                r.query("@microsoft.graph.conflictBehavior").as_deref(),
                Some("fail")
            );
            let name = file(rest);
            if cloud.files.contains_key(&name) {
                return status(409);
            }
            cloud.files.insert(name, (String::new(), r.body.clone()));
            status(201)
        }
        "DELETE" => match cloud.files.remove(&file(rest)) {
            Some(_) => status(204),
            None => status(404),
        },
        _ => status(405),
    }
}

fn percent_decode(s: &str) -> String {
    let url = Url::parse(&format!("http://x/?p={}", s.replace('+', "%2B"))).unwrap();
    url.query_pairs().next().unwrap().1.into_owned()
}

async fn serve() -> (String, Arc<Mutex<Cloud>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let cloud = Arc::new(Mutex::new(Cloud::default()));
    let (state, url) = (cloud.clone(), base.clone());
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let (state, url) = (state.clone(), url.clone());
            tokio::spawn(async move {
                while let Some(request) = read_request(&mut stream).await {
                    let (code, headers, body) = handle(&mut state.lock().unwrap(), &url, &request);
                    let mut head = format!("HTTP/1.1 {code} X\r\n");
                    if code != 204 {
                        head += &format!("Content-Length: {}\r\n", body.len());
                    }
                    for (k, v) in headers {
                        head += &format!("{k}: {v}\r\n");
                    }
                    head += "\r\n";
                    stream.write_all(head.as_bytes()).await.unwrap();
                    if code != 204 {
                        stream.write_all(&body).await.unwrap();
                    }
                }
            });
        }
    });
    (base, cloud)
}

fn client(base: &str) -> OAuthClient {
    OAuthClient {
        client_id: "client".into(),
        client_secret: Some(Secret::new("not-secret")),
        // Porta livre também no Dropbox: os testes rodam em paralelo.
        redirect_port: Some(0),
        endpoints: Some(Endpoints {
            authorize: format!("{base}/authorize"),
            token: format!("{base}/token"),
            api: base.into(),
            content: base.into(),
        }),
    }
}

/// Faz o papel do navegador: abre o endereço e segue o redirecionamento até o app.
fn browser(url: &str) -> Result<()> {
    let url = Url::parse(url).unwrap();
    tokio::spawn(async move {
        let redirect = url
            .query_pairs()
            .find(|(k, _)| k == "redirect_uri")
            .unwrap()
            .1
            .into_owned();
        // Conexão especulativa muda, favicon e um retorno forjado não podem atrapalhar.
        let address = Url::parse(&redirect).unwrap();
        let _idle = TcpStream::connect(("127.0.0.1", address.port().unwrap()))
            .await
            .unwrap();
        let http = reqwest::Client::new();
        let forged = format!("{redirect}?code=evil&state=wrong");
        for bad in [address.join("/favicon.ico").unwrap().to_string(), forged] {
            assert_eq!(http.get(bad).send().await.unwrap().status(), 404);
        }
        let page = http.get(url).send().await.unwrap();
        assert!(page.text().await.unwrap().contains("Hostdeck"));
    });
    Ok(())
}

struct NoSsh;
#[async_trait]
impl SshConnector for NoSsh {
    async fn connect(&self, _: &str) -> Result<Arc<dyn SshChannels>> {
        Err(Error::not_found("host"))
    }
}

fn install_tls() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

async fn check_provider(p: &dyn SyncProvider) {
    assert!(p.list("").await.unwrap().is_empty());
    let data: Vec<u8> = (0..=255u8).cycle().take(300_000).collect();
    p.put("aa-1", data.clone()).await.unwrap();
    p.put("aa-2", b"two".to_vec()).await.unwrap();
    p.put("bb-1", b"three".to_vec()).await.unwrap();
    assert_eq!(
        p.put("aa-1", b"other".to_vec()).await.unwrap_err().code,
        ErrorCode::AlreadyExists
    );
    assert_eq!(p.get("aa-1").await.unwrap(), data);
    let mut names = p.list("aa-").await.unwrap();
    names.sort();
    assert_eq!(names, ["aa-1", "aa-2"]);
    assert_eq!(p.list("").await.unwrap().len(), 3);
    p.delete("aa-1").await.unwrap();
    p.delete("aa-1").await.unwrap();
    assert_eq!(p.get("aa-1").await.unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(p.list("").await.unwrap().len(), 2);
}

async fn full_flow(service: OAuthService) {
    install_tls();
    let (base, cloud) = serve().await;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("deck.db")).await.unwrap();
    store
        .create_vault_with(Secret::new("m"), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    let mut clients = OAuthClients::default();
    *match service {
        OAuthService::GoogleDrive => &mut clients.google_drive,
        OAuthService::Dropbox => &mut clients.dropbox,
        OAuthService::OneDrive => &mut clients.one_drive,
    } = Some(client(&base));
    let providers = Providers::new(store.clone(), Arc::new(NoSsh), clients);
    assert_eq!(providers.oauth_configured(), [service]);
    let config = SyncProviderConfig::OAuth {
        service,
        root: "Minha Pasta".into(),
    };
    let err = providers.open(&config).await.err().unwrap();
    assert_eq!(err.detail.as_deref(), Some(detail::OAUTH_EXPIRED));

    providers
        .authorize(service, browser, &CancellationToken::new())
        .await
        .unwrap();
    let provider = providers.open(&config).await.unwrap();
    check_provider(&*provider).await;

    // Token de acesso revogado no meio e limite de requisições: ambos são contornados.
    {
        let mut c = cloud.lock().unwrap();
        c.access = "revoked".into();
        c.throttle = 2;
    }
    assert_eq!(provider.get("aa-2").await.unwrap(), b"two");
    // O refresh token trocado a cada uso foi salvo: uma nova sessão funciona.
    let again = providers.open(&config).await.unwrap();
    assert_eq!(again.list("bb").await.unwrap(), ["bb-1"]);
    // Acesso revogado pelo usuário pede nova autorização.
    {
        let mut c = cloud.lock().unwrap();
        c.access = "x".into();
        c.refresh = "y".into();
    }
    let err = again.list("").await.unwrap_err();
    assert_eq!(err.code, ErrorCode::AuthFailed);
    assert_eq!(err.detail.as_deref(), Some(detail::OAUTH_EXPIRED));
    providers.forget(service).await.unwrap();
    assert!(providers.open(&config).await.is_err());
}

#[tokio::test]
async fn google_drive_flow() {
    full_flow(OAuthService::GoogleDrive).await;
}
#[tokio::test]
async fn dropbox_flow() {
    full_flow(OAuthService::Dropbox).await;
}
#[tokio::test]
async fn one_drive_flow() {
    full_flow(OAuthService::OneDrive).await;
}

#[tokio::test]
async fn denial_and_cancellation() {
    install_tls();
    let (base, cloud) = serve().await;
    cloud.lock().unwrap().deny = true;
    let client = client(&base);
    let service = OAuthService::GoogleDrive;
    let err = authorize(service, &client, browser, &CancellationToken::new()).await;
    assert_eq!(err.unwrap_err().code, ErrorCode::AuthFailed);

    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    let open = move |_: &str| {
        tokio::spawn(async move { trigger.cancel() });
        Ok(())
    };
    let err = authorize(service, &client, open, &cancel).await;
    assert_eq!(err.unwrap_err().code, ErrorCode::Cancelled);
}

#[tokio::test]
async fn services_without_client_id_are_unavailable() {
    let clients: OAuthClients =
        serde_json::from_value(json!({"dropbox": {"clientId": ""}, "oneDrive": {"clientId": "x"}}))
            .unwrap();
    assert_eq!(clients.configured(), [OAuthService::OneDrive]);
    assert_eq!(
        clients.get(OAuthService::Dropbox).unwrap_err().code,
        ErrorCode::Unsupported
    );
}
