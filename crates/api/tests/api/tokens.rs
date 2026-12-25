use crate::server::{Answer, Server};
use crate::*;
use std::sync::atomic::{AtomicU32, Ordering};

/// Gives "access-1", "access-2"... that live `life` seconds.
async fn server(life: u32) -> Server {
    let count = AtomicU32::new(0);
    Server::start(move |got| match got.path.as_str() {
        "/token" => {
            let n = count.fetch_add(1, Ordering::SeqCst) + 1;
            Answer::json(&format!(
                r#"{{"access_token":"access-{n}","refresh_token":"refresh-{n}","token_type":"Bearer","expires_in":{life}}}"#
            ))
        }
        _ => Answer::of("text/plain", got.header("authorization").unwrap_or("none")),
    })
    .await
}

fn no_browser(_: &str) -> Result<()> {
    panic!("this flow has no browser");
}

fn oauth(server: &Server) -> ApiAuth {
    auth(
        ApiAuthKind::Oauth2,
        &[
            ("grant_type", "client_credentials"),
            ("accessTokenUrl", &server.at("/token")),
            ("clientId", "me"),
            ("clientSecret", "client-secret"),
        ],
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_is_kept_and_renewed() {
    let d = deck().await;
    let server = server(3600).await;
    let mut collection = d.collection().await;
    collection.auth = oauth(&server);
    d.api.collection_save(collection).await.unwrap();
    let request = d.add("R", &server.at("/x")).await;
    let cancel = CancellationToken::new();
    let got = d
        .api
        .oauth2_token(call(&request, None), &no_browser, &|_| {}, &cancel)
        .await
        .unwrap();
    // It goes to the collection, which is where the authentication comes from.
    let saved = d.collection().await.auth;
    assert_eq!(got, saved);
    let access = d.kept(&saved.params["accessToken"]).await;
    let refresh = d.kept(&saved.params["refreshToken"]).await;
    assert_eq!(d.secret(&access).await.unwrap(), "access-1");
    assert_eq!(body(&d.send(&request).await), "Bearer access-1");
    assert_eq!(
        server.got().iter().filter(|g| g.path == "/token").count(),
        1
    );

    // One that is about to expire is renewed before sending, and the new one is kept.
    let mut collection = d.collection().await;
    collection
        .auth
        .params
        .insert("expiresAt".into(), ApiValue::plain("1000"));
    collection
        .auth
        .params
        .insert("accessToken".into(), ApiValue::plain("older"));
    d.api.collection_save(collection).await.unwrap();
    assert_eq!(body(&d.send(&request).await), "Bearer access-2");
    let renewal = server
        .got()
        .into_iter()
        .rfind(|g| g.path == "/token")
        .unwrap();
    assert!(
        renewal.body.contains("refresh-1") && renewal.body.contains("grant_type=refresh_token"),
        "{}",
        renewal.body
    );
    assert_eq!(d.secret(&access).await.unwrap(), "access-2");
    assert_eq!(d.secret(&refresh).await.unwrap(), "refresh-2");
    assert_eq!(body(&d.send(&request).await), "Bearer access-2");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_of_an_unsaved_edit_goes_to_the_draft() {
    let d = deck().await;
    let server = server(3600).await;
    let saved = d.add("R", &server.at("/x")).await;
    let mut edited = saved.clone();
    edited.auth = oauth(&server);
    let cancel = CancellationToken::new();
    let got = d
        .api
        .oauth2_token(call(&edited, None), &no_browser, &|_| {}, &cancel)
        .await
        .unwrap();
    let doc = d.api.request(&d.id, &saved.id).await.unwrap();
    assert_eq!(doc.request.auth.kind, ApiAuthKind::Inherit);
    assert_eq!(doc.draft.unwrap().auth, got);
    edited.auth = got;
    assert_eq!(body(&d.send(&edited).await), "Bearer access-1");
}
