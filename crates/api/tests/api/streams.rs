use crate::*;
use std::sync::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// WebSocket that sends back what it gets. Only short texts.
async fn echo() -> String {
    use base64::Engine;
    use sha1::{Digest, Sha1};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await.unwrap());
        }
        let head = String::from_utf8(head).unwrap();
        let key = head.lines().find_map(|l| {
            let (name, value) = l.split_once(':')?;
            name.eq_ignore_ascii_case("sec-websocket-key")
                .then(|| value.trim().to_owned())
        });
        let accept = Sha1::digest(format!(
            "{}258EAFA5-E914-47DA-95CA-C5AB0DC85B11",
            key.unwrap()
        ));
        let accept = base64::engine::general_purpose::STANDARD.encode(accept);
        let answer = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        stream.write_all(answer.as_bytes()).await.unwrap();
        loop {
            let Ok(first) = stream.read_u8().await else {
                return;
            };
            let length = usize::from(stream.read_u8().await.unwrap() & 0x7f);
            assert!(length < 126);
            let mut mask = [0; 4];
            stream.read_exact(&mut mask).await.unwrap();
            let mut data = vec![0; length];
            stream.read_exact(&mut data).await.unwrap();
            data.iter_mut()
                .enumerate()
                .for_each(|(i, b)| *b ^= mask[i % 4]);
            stream.write_all(&[first, length as u8]).await.unwrap();
            stream.write_all(&data).await.unwrap();
            if first & 0xf == 8 {
                return;
            }
        }
    });
    url
}

#[tokio::test(flavor = "multi_thread")]
async fn a_websocket_talks_until_it_is_closed() {
    let d = deck().await;
    let mut collection = d.collection().await;
    collection.variables = vec![secret_var("pw", "hidden-value")];
    d.api.collection_save(collection).await.unwrap();
    let mut request = d.new_request("WS", &echo().await);
    request.kind = ApiRequestKind::WebSocket;
    let events = Arc::new(Mutex::new(Vec::new()));
    let seen = events.clone();
    let tell = move |e: ApiStreamEvent| seen.lock().unwrap().push(e);
    let id = d
        .api
        .stream_open(call(&request, None), tell, &CancellationToken::new())
        .await
        .unwrap();
    // It is told by another task.
    until("the opening", || async {
        matches!(
            events.lock().unwrap().first(),
            Some(ApiStreamEvent::Open { .. })
        )
    })
    .await;
    d.api.stream_send(&id, "hello {{pw}}", false).await.unwrap();
    let texts = || {
        let all = events.lock().unwrap();
        let texts = all.iter().filter_map(|e| match e {
            ApiStreamEvent::Message { message } => Some((message.direction, message.data.clone())),
            _ => None,
        });
        texts.collect::<Vec<_>>()
    };
    until("the answer", || async { texts().len() == 2 }).await;
    assert!(
        texts().contains(&(ApiDirection::Sent, "hello ***".into())),
        "{:?}",
        texts()
    );
    assert!(texts().contains(&(ApiDirection::Received, "hello hidden-value".into())));
    d.api.stream_close(&id, false).await.unwrap();
    until("the end", || async {
        matches!(
            events.lock().unwrap().last(),
            Some(ApiStreamEvent::Closed { .. })
        )
    })
    .await;
    until("the conversation forgotten", || async {
        d.api.stream_send(&id, "x", false).await.is_err()
    })
    .await;
    // Closing again is fine.
    d.api.stream_close(&id, false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_does_not_open_says_why() {
    let d = deck().await;
    let mut request = d.new_request("WS", "ws://127.0.0.1:1");
    request.kind = ApiRequestKind::WebSocket;
    let events = Arc::new(Mutex::new(Vec::new()));
    let seen = events.clone();
    let tell = move |e: ApiStreamEvent| seen.lock().unwrap().push(e);
    d.api
        .stream_open(call(&request, None), tell, &CancellationToken::new())
        .await
        .unwrap();
    // It is told by another task.
    until("the failure", || async {
        matches!(
            events.lock().unwrap().first(),
            Some(ApiStreamEvent::Failed { .. })
        )
    })
    .await;
}
