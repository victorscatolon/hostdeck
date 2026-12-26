//! WebSocket (RFC 6455) over HTTP/1.1. The handshake is a request like the others, with the same
//! headers, authentication, cookies and redirects. Compression is not negotiated.
use super::{Events, MAX_MESSAGE, Outgoing, closed, failure, message};
use crate::auth::has;
use crate::engine::Handshake;
use crate::payload::random;
use crate::{Body, Engine, Quiet, Request};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures::{SinkExt, StreamExt};
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use portopus_core::ErrorCode;
use portopus_core::api::{
    ApiDirection, ApiFailure, ApiHttpVersion, ApiPhase, ApiResponse, ApiStreamEvent,
};
use sha1::{Digest, Sha1};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::error::ProtocolError;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_util::sync::CancellationToken;

/// For the other side to say goodbye too.
const GOODBYE: Duration = Duration::from_secs(3);
const NO_CODE: u32 = 1005;
const LOST: u32 = 1006;

type Socket = WebSocketStream<TokioIo<Upgraded>>;

pub async fn websocket(
    engine: &Engine,
    request: Request,
    mut outgoing: mpsc::Receiver<Outgoing>,
    events: Events<'_>,
    cancel: &CancellationToken,
) {
    let (mut socket, response) = match open(engine, request, cancel).await {
        Ok(open) => open,
        Err(failure) => return events(ApiStreamEvent::Failed { failure: *failure }),
    };
    events(ApiStreamEvent::Open { response });
    events(talk(&mut socket, &mut outgoing, events, cancel).await);
}

async fn open(
    engine: &Engine,
    mut request: Request,
    cancel: &CancellationToken,
) -> Result<(Socket, ApiResponse), Box<ApiFailure>> {
    let refuse = |code, text: &str| Box::new(failure(ApiPhase::Waiting, code, text));
    let key =
        STANDARD.encode(random::<16>().map_err(|e| crate::dial::failed(ApiPhase::Preparing, e))?);
    request.method = "GET".into();
    request.body = Body::None;
    request.options.http_version = ApiHttpVersion::Http1;
    // Written by the user, they could only contradict what this client does.
    request.headers.retain(|(name, _)| {
        ![
            "sec-websocket-key",
            "sec-websocket-extensions",
            "sec-websocket-version",
            "connection",
            "upgrade",
        ]
        .iter()
        .any(|h| name.trim().eq_ignore_ascii_case(h))
    });
    for (name, value) in [
        ("Connection", "Upgrade"),
        ("Upgrade", "websocket"),
        ("Sec-WebSocket-Version", "13"),
        ("Sec-WebSocket-Key", &key),
        // Without a body, these mean nothing.
        ("Accept", ""),
        ("Accept-Encoding", ""),
    ] {
        if !has(&request.headers, name) {
            request.headers.push((name.into(), value.into()));
        }
    }
    let mut upgraded = Handshake::default();
    let outcome = engine.run(request, &Quiet, cancel, &mut upgraded).await;
    if let Some(failure) = outcome.failure {
        return Err(Box::new(failure));
    }
    let response = outcome.response.unwrap_or_default();
    let Some((answer, _connection)) = upgraded.open else {
        let mut refused = refuse(
            if matches!(response.status, 401 | 403) {
                ErrorCode::AuthFailed
            } else {
                ErrorCode::Network
            },
            &format!(
                "the server did not open a WebSocket: HTTP {} {}",
                response.status, response.status_text
            ),
        );
        if let (Some(error), Some(text)) = (&mut refused.error, response.text) {
            // The page may repeat what was sent.
            let text = upgraded.masks.text(&text);
            error.detail = Some(text.chars().take(2000).collect());
        }
        return Err(refused);
    };
    let expected = STANDARD.encode(Sha1::digest(format!(
        "{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
    )));
    let accepted = crate::engine::values(&answer, "sec-websocket-accept");
    let (Some(upgrade), true) = (answer.upgrade, accepted.first() == Some(&expected)) else {
        return Err(refuse(
            ErrorCode::Network,
            "the answer is not the one of a WebSocket server",
        ));
    };
    let stream = upgrade
        .await
        .map_err(|_| refuse(ErrorCode::Network, "the connection was lost"))?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE));
    let socket =
        WebSocketStream::from_raw_socket(TokioIo::new(stream), Role::Client, Some(config)).await;
    Ok((socket, response))
}

async fn talk(
    socket: &mut Socket,
    outgoing: &mut mpsc::Receiver<Outgoing>,
    events: Events<'_>,
    cancel: &CancellationToken,
) -> ApiStreamEvent {
    loop {
        let out = tokio::select! {
            biased;
            () = cancel.cancelled() => return goodbye(socket, events).await,
            out = outgoing.recv() => out,
            received = socket.next() => {
                if let Some(end) = incoming(received, events) {
                    // Answers the goodbye of the server.
                    let _ = tokio::time::timeout(GOODBYE, socket.close(None)).await;
                    return end;
                }
                continue;
            }
        };
        let (message, event) = match out {
            Some(Outgoing::Text(text)) => {
                let size = text.len();
                let event = message(ApiDirection::Sent, text.clone(), false, size);
                (Message::text(text), event)
            }
            Some(Outgoing::Binary(data)) => {
                let event = message(ApiDirection::Sent, STANDARD.encode(&data), true, data.len());
                (Message::binary(data), event)
            }
            Some(Outgoing::Finish) => continue,
            Some(Outgoing::Close) | None => return goodbye(socket, events).await,
        };
        let sent = tokio::select! {
            sent = socket.send(message) => sent,
            () = cancel.cancelled() => return closed(LOST, ""),
        };
        match sent {
            Ok(()) => events(event),
            Err(e) => return lost(&e),
        }
    }
}

/// The last event, when there is nothing else to come.
fn incoming(
    received: Option<Result<Message, WsError>>,
    events: Events<'_>,
) -> Option<ApiStreamEvent> {
    match received {
        None => return Some(closed(LOST, "")),
        Some(Err(e)) => return Some(lost(&e)),
        Some(Ok(Message::Text(text))) => {
            events(message(
                ApiDirection::Received,
                text.as_str().to_owned(),
                false,
                text.len(),
            ));
        }
        Some(Ok(Message::Binary(data))) => {
            let text = STANDARD.encode(&data);
            events(message(ApiDirection::Received, text, true, data.len()));
        }
        Some(Ok(Message::Close(frame))) => {
            return Some(match frame {
                Some(frame) => closed(u16::from(frame.code).into(), frame.reason.as_str()),
                None => closed(NO_CODE, ""),
            });
        }
        // The pong goes out by itself.
        Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => {}
    }
    None
}

async fn goodbye(socket: &mut Socket, events: Events<'_>) -> ApiStreamEvent {
    let frame = CloseFrame {
        code: CloseCode::Normal,
        reason: "".into(),
    };
    let wait = async {
        if socket.close(Some(frame)).await.is_ok() {
            // What was already on its way still counts.
            while let Some(received) = socket.next().await {
                if let Some(end) = incoming(Some(received), events) {
                    return end;
                }
            }
        }
        closed(1000, "")
    };
    tokio::time::timeout(GOODBYE, wait)
        .await
        .unwrap_or_else(|_| closed(1000, ""))
}

fn lost(error: &WsError) -> ApiStreamEvent {
    match error {
        WsError::ConnectionClosed | WsError::AlreadyClosed => closed(NO_CODE, ""),
        WsError::Protocol(ProtocolError::ResetWithoutClosingHandshake) => {
            closed(LOST, "the connection was lost")
        }
        WsError::Protocol(e) => ApiStreamEvent::Failed {
            failure: failure(
                ApiPhase::Download,
                ErrorCode::Network,
                format!("invalid message from the server: {e}"),
            ),
        },
        WsError::Utf8(_) => ApiStreamEvent::Failed {
            failure: failure(
                ApiPhase::Download,
                ErrorCode::Network,
                "the server sent text that is not UTF-8",
            ),
        },
        WsError::Capacity(_) => ApiStreamEvent::Failed {
            failure: failure(
                ApiPhase::Download,
                ErrorCode::Unsupported,
                "the message is too large",
            ),
        },
        _ => closed(LOST, "the connection was lost"),
    }
}
