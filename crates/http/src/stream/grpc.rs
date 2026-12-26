//! gRPC over HTTP/2, with messages described only at run time.
use super::reflection::{self, Ask, Content, Question};
use super::{Events, MAX_MESSAGE, Outgoing, failure, message, schema};
use crate::address::Target;
use crate::auth::has;
use crate::conn::{Answer, Connection, Head, SendBody, header_list};
use crate::decode::{Decoded, Decoder};
use crate::dial::{Progress, Step, failed, millis};
use crate::engine::{Path, Ready, response, values};
use crate::mask::Masks;
use crate::{Engine, Quiet, Request, auth};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::{Buf, BufMut, Bytes, BytesMut};
use futures::future::BoxFuture;
use futures::stream;
use http_body_util::{BodyExt, StreamBody};
use hyper::body::Frame;
use percent_encoding::percent_decode_str;
use portopus_core::api::{
    ApiDirection, ApiFailure, ApiGrpc, ApiGrpcService, ApiHeader, ApiHttpVersion, ApiPhase,
    ApiStreamEvent,
};
use portopus_core::{Error, ErrorCode, Result};
use prost::Message as _;
use prost_reflect::prost_types::FileDescriptorProto;
use prost_reflect::{DescriptorPool, DynamicMessage, MessageDescriptor, SerializeOptions};
use std::collections::BTreeSet;
use std::time::Instant;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const MAX_FILES: usize = 10_000;
const CANCELLED: u32 = 1;
const UNKNOWN: u32 = 2;
const UNIMPLEMENTED: u32 = 12;

/// Already resolved, as [`Request`]. The method and the body of `request` are not used, its headers
/// are the metadata, and what its address has after the host comes before the name of the service.
#[derive(Clone, Default)]
pub struct GrpcCall {
    pub grpc: ApiGrpc,
    pub request: Request,
}

/// Sends `grpc.message` when it opens, and then what comes in `outgoing` if the client can stream.
pub async fn grpc(
    engine: &Engine,
    call: GrpcCall,
    mut outgoing: mpsc::Receiver<Outgoing>,
    events: Events<'_>,
    cancel: &CancellationToken,
) {
    let client = Client::new(engine, call, cancel);
    let end = tokio::select! {
        biased;
        () = cancel.cancelled() => cancelled(),
        end = client.talk(&mut outgoing, events) => {
            end.unwrap_or_else(|failure| ApiStreamEvent::Failed { failure: client.masked(*failure) })
        }
    };
    events(end);
}

/// Services of the server or of the files, with a template for each message.
pub async fn grpc_services(
    engine: &Engine,
    call: GrpcCall,
    cancel: &CancellationToken,
) -> Result<Vec<ApiGrpcService>> {
    let client = Client::new(engine, call, cancel);
    let work = async {
        if client.call.grpc.reflection {
            let names = client.list().await?;
            let pool = client.describe(&names, true).await?;
            Ok(schema::services(&pool, Some(&names)))
        } else {
            let pool = client.compile().await?;
            Ok(schema::services(&pool, None))
        }
    };
    let limit = client.call.request.options.timeout;
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Error::cancelled()),
        () = wait(limit) => Err(late()),
        result = work => result.map_err(|e: Error| client.masks.error(e)),
    }
}

async fn wait(limit: Option<std::time::Duration>) {
    match limit {
        Some(limit) => tokio::time::sleep(limit).await,
        None => std::future::pending().await,
    }
}

fn late() -> Error {
    Error::new(
        ErrorCode::Timeout,
        "the time limit of the request was reached",
    )
}

fn cancelled() -> ApiStreamEvent {
    super::closed(CANCELLED, "cancelled")
}

struct Client<'a> {
    engine: &'a Engine,
    call: GrpcCall,
    cancel: &'a CancellationToken,
    masks: Masks,
}

/// One call in progress. The answer only comes after the server decides to start it.
struct Open {
    send: mpsc::Sender<Bytes>,
    answer: BoxFuture<'static, Step<(Answer, Connection)>>,
}

impl<'a> Client<'a> {
    fn new(engine: &'a Engine, mut call: GrpcCall, cancel: &'a CancellationToken) -> Self {
        let mut masks = Masks::default();
        masks.add_all(&call.request.mask);
        auth::mask(&call.request.auth, &mut masks);
        let request = &mut call.request;
        request.method = "POST".into();
        request.body = crate::Body::None;
        request.options.http_version = ApiHttpVersion::Http2;
        request.options.cookies = None;
        request.headers.retain(|(name, _)| {
            ![
                "te",
                "content-type",
                "content-length",
                "transfer-encoding",
                "grpc-encoding",
            ]
            .iter()
            .any(|h| name.trim().eq_ignore_ascii_case(h))
        });
        for (name, value) in [
            ("Content-Type", "application/grpc"),
            ("TE", "trailers"),
            ("grpc-accept-encoding", "gzip, deflate"),
            ("Accept", ""),
            ("Accept-Encoding", ""),
        ] {
            if !has(&request.headers, name) {
                request.headers.push((name.into(), value.into()));
            }
        }
        Self {
            engine,
            call,
            cancel,
            masks,
        }
    }

    fn masked(&self, mut failure: ApiFailure) -> ApiFailure {
        failure.error = failure.error.map(|e| self.masks.error(e));
        failure
    }

    async fn compile(&self) -> Result<DescriptorPool> {
        let grpc = self.call.grpc.clone();
        tokio::task::spawn_blocking(move || schema::compile(&grpc))
            .await
            .map_err(|_| Error::internal("reading the .proto failed"))?
    }

    fn target(&self, method: &str) -> Result<Target> {
        let request = &self.call.request;
        let mut target = Target::parse(
            &request.url,
            request.options.encode_url,
            Some(self.call.grpc.tls),
        )?;
        let base = target.path_only().trim_end_matches('/').to_owned();
        target.path = format!("{base}{method}");
        Ok(target)
    }

    /// `method`: "/package.Service/Method".
    async fn open(&self, method: &str, progress: &Progress<'_>) -> Step<Open> {
        let preparing = |e| failed(ApiPhase::Preparing, e);
        let request = &self.call.request;
        let target = self.target(method).map_err(preparing)?;
        let path = Path::new(request, &target, progress, self.cancel).map_err(preparing)?;
        let mut masks = Masks::default();
        let mut ready = self
            .engine
            .prepare(request, target, &path, &mut masks)
            .await
            .map_err(preparing)?;
        ready
            .headers
            .retain(|(n, _)| !n.eq_ignore_ascii_case("Content-Length"));
        let connection = match self.engine.idle(&path) {
            Some(connection) => connection,
            None => self.engine.connect(&path, &ready.target).await?,
        };
        progress.enter(ApiPhase::Waiting);
        let (send, receive) = mpsc::channel::<Bytes>(16);
        let answer = Box::pin(start(connection, ready, receive));
        Ok(Open { send, answer })
    }

    async fn talk(
        &self,
        outgoing: &mut mpsc::Receiver<Outgoing>,
        events: Events<'_>,
    ) -> Step<ApiStreamEvent> {
        let preparing = |e| failed(ApiPhase::Preparing, e);
        let started = Instant::now();
        let progress = Progress::new(&Quiet);
        let grpc = &self.call.grpc;
        let limit = self.call.request.options.timeout;
        let limited = async {
            let pool = if grpc.reflection {
                let names = [grpc.service.trim().to_owned()];
                self.describe(&names, false).await.map_err(preparing)?
            } else {
                self.compile().await.map_err(preparing)?
            };
            let method = schema::method(&pool, grpc).map_err(preparing)?;
            let streams = method.is_client_streaming();
            let text = match grpc.message.trim() {
                "" if !streams => "{}",
                text => text,
            };
            let first = read_messages(&method.input(), text).map_err(preparing)?;
            if !streams && first.len() != 1 {
                return Err(preparing(Error::invalid("this method takes one message")));
            }
            let path = format!("/{}/{}", method.parent_service().full_name(), method.name());
            let open = self.open(&path, &progress).await?;
            Ok((method, first, open))
        };
        let (method, first, open) = tokio::select! {
            result = limited => result?,
            () = wait(limit) => return Err(failed(progress.phase(), late())),
        };
        let streams = method.is_client_streaming();
        let Open { send, mut answer } = open;
        let mut send = Some(send);
        // The server may answer before receiving everything.
        let mut queue = std::collections::VecDeque::from(first);
        let mut finished = !streams;
        let mut waiting = std::pin::pin!(async {
            if streams {
                // It may answer only after what the user has not written yet.
                std::future::pending::<()>().await;
            }
            wait(limit).await;
        });
        let mut reader: Option<Reader> = None;
        let mut keep = None;
        loop {
            if finished && queue.is_empty() {
                send = None;
            }
            let ready = send.clone().filter(|_| !queue.is_empty());
            tokio::select! {
                permit = async {
                    match &ready {
                        Some(ready) => ready.reserve().await,
                        None => std::future::pending().await,
                    }
                } => {
                    let Some((json, data)) = queue.pop_front() else { continue };
                    match permit {
                        Ok(permit) => {
                            let size = data.len();
                            permit.send(frame(&data));
                            events(message(ApiDirection::Sent, json, false, size));
                        }
                        // The server does not want more: its status is on the way.
                        Err(_) => {
                            queue.clear();
                            finished = true;
                        }
                    }
                }
                out = outgoing.recv() => match out {
                    Some(Outgoing::Text(text)) if !finished => {
                        match read_messages(&method.input(), &text) {
                            Ok(messages) => queue.extend(messages),
                            Err(e) => return Err(failed(ApiPhase::Waiting, e)),
                        }
                    }
                    Some(Outgoing::Binary(data)) if !finished => {
                        let input = DynamicMessage::decode(method.input(), &data[..]).map_err(|_| {
                            failed(ApiPhase::Waiting, Error::invalid("the data is not a message of this method"))
                        })?;
                        queue.push_back((show(&input).unwrap_or_default(), data));
                    }
                    Some(Outgoing::Finish) => finished = true,
                    Some(Outgoing::Text(_) | Outgoing::Binary(_)) => {}
                    Some(Outgoing::Close) | None => return Ok(cancelled()),
                },
                () = &mut waiting, if reader.is_none() || !method.is_server_streaming() => {
                    return Err(failed(ApiPhase::Waiting, late()));
                }
                result = &mut answer, if reader.is_none() => {
                    let (answer, connection) = result?;
                    let url = self.target(&format!("/{}/{}", grpc.service, grpc.method)).map_err(preparing)?.url();
                    let mut opened = response(&answer, &connection, &self.masks.text(&url));
                    opened.timings = progress.timings();
                    opened.timings.total = millis(started);
                    events(ApiStreamEvent::Open { response: opened });
                    let mut next = Reader::new(answer);
                    if let Some(end) = next.early_end() {
                        return Ok(end.event());
                    }
                    reader = Some(next);
                    // The call ends with the connection.
                    keep = Some(connection);
                }
                item = async {
                    match &mut reader {
                        Some(reader) => reader.next().await,
                        None => std::future::pending().await,
                    }
                } => match item? {
                    Item::Message(data) => {
                        let size = data.len();
                        let shown = DynamicMessage::decode(method.output(), &data[..])
                            .ok()
                            .and_then(|m| show(&m));
                        events(match shown {
                            Some(json) => message(ApiDirection::Received, json, false, size),
                            // The server has another version of the description.
                            None => message(ApiDirection::Received, STANDARD.encode(&data), true, size),
                        });
                    }
                    Item::End(end) => {
                        drop(keep);
                        return Ok(end.event());
                    }
                },
            }
        }
    }

    /// Sends every message, closes its side and reads all the answers.
    async fn ask(&self, method: &str, asks: &[Ask]) -> Result<Vec<reflection::Reply>, Refused> {
        let plain = |failure: Box<ApiFailure>| {
            Refused::Failed(
                failure
                    .error
                    .unwrap_or_else(|| Error::internal("the call failed")),
            )
        };
        let progress = Progress::new(&Quiet);
        let Open { send, answer } = self.open(method, &progress).await.map_err(plain)?;
        let feed = async move {
            for ask in asks {
                if send.send(frame(&ask.encode_to_vec())).await.is_err() {
                    break;
                }
            }
        };
        let read = async {
            let (answer, _connection) = answer.await.map_err(plain)?;
            let mut reader = Reader::new(answer);
            if let Some(end) = reader.early_end() {
                return Err(Refused::Status(end));
            }
            let mut out = Vec::new();
            let mut size = 0;
            loop {
                match reader.next().await.map_err(plain)? {
                    Item::Message(data) => {
                        size += data.len();
                        if size > MAX_MESSAGE || out.len() > asks.len() {
                            return Err(Refused::Failed(Error::invalid(
                                "the server describes too much",
                            )));
                        }
                        out.push(reflection::Reply::decode(&data[..]).map_err(|_| {
                            Refused::Failed(Error::new(
                                ErrorCode::Network,
                                "invalid answer from the reflection of the server",
                            ))
                        })?);
                    }
                    Item::End(end) if end.code == 0 => return Ok(out),
                    Item::End(end) => return Err(Refused::Status(end)),
                }
            }
        };
        let (_, result) = tokio::join!(feed, read);
        result
    }

    /// Tries the current version, then the one before it.
    async fn reflect(&self, asks: &[Ask]) -> Result<Vec<reflection::Reply>> {
        let mut last = None;
        for method in reflection::SERVICES {
            match self.ask(method, asks).await {
                Ok(replies) => return Ok(replies),
                Err(Refused::Failed(error)) => return Err(error),
                Err(Refused::Status(end)) => {
                    let next = end.code == UNIMPLEMENTED;
                    last = Some(end);
                    if !next {
                        break;
                    }
                }
            }
        }
        let end = last.unwrap_or_default();
        Err(match end.code {
            UNIMPLEMENTED => Error::new(
                ErrorCode::Unsupported,
                "the server does not have reflection: choose its .proto files",
            ),
            code => Error::new(
                if matches!(code, 7 | 16) {
                    ErrorCode::AuthFailed
                } else {
                    ErrorCode::Network
                },
                format!("the reflection of the server failed: status {code}"),
            )
            .with_detail(end.message),
        })
    }

    async fn list(&self) -> Result<Vec<String>> {
        let replies = self.reflect(&[ask(Question::List("*".into()))]).await?;
        let mut names = Vec::new();
        for reply in replies {
            match reply.content {
                Some(Content::Services(found)) => {
                    names.extend(found.service.into_iter().map(|s| s.name));
                }
                Some(Content::Failed(f)) => return Err(refused(&f)),
                _ => {}
            }
        }
        names.truncate(MAX_FILES);
        Ok(names)
    }

    /// `partial`: a service without a description does not hide the others.
    async fn describe(&self, names: &[String], partial: bool) -> Result<DescriptorPool> {
        let mut files: Vec<FileDescriptorProto> = Vec::new();
        let mut have = BTreeSet::new();
        let mut asked = BTreeSet::new();
        let mut asks: Vec<Ask> = names
            .iter()
            .map(|n| ask(Question::Symbol(n.clone())))
            .collect();
        while !asks.is_empty() {
            for reply in self.reflect(&asks).await? {
                match reply.content {
                    Some(Content::Files(found)) => {
                        for data in found.descriptors {
                            let file = FileDescriptorProto::decode(&data[..]).map_err(|_| {
                                Error::new(
                                    ErrorCode::Network,
                                    "invalid answer from the reflection of the server",
                                )
                            })?;
                            if have.insert(file.name().to_owned()) {
                                files.push(file);
                            }
                        }
                    }
                    Some(Content::Failed(f)) if !partial => return Err(refused(&f)),
                    _ => {}
                }
            }
            if files.len() > MAX_FILES {
                return Err(Error::invalid("the server describes too much"));
            }
            // Some servers send only the file itself, without the ones it imports.
            asks = files
                .iter()
                .flat_map(|f| &f.dependency)
                .filter(|name| {
                    !have.contains(*name)
                        && DescriptorPool::global().get_file_by_name(name).is_none()
                        && asked.insert((*name).clone())
                })
                .map(|name| ask(Question::File(name.clone())))
                .collect();
        }
        schema::assemble(files)
    }
}

enum Refused {
    Failed(Error),
    Status(End),
}

fn ask(question: Question) -> Ask {
    Ask {
        host: String::new(),
        question: Some(question),
    }
}

fn refused(failed: &reflection::Failed) -> Error {
    Error::new(
        if failed.code == 5 {
            ErrorCode::NotFound
        } else {
            ErrorCode::Network
        },
        "the server does not describe this service",
    )
    .with_detail(failed.message.clone())
}

async fn start(
    mut connection: Connection,
    ready: Ready,
    receive: mpsc::Receiver<Bytes>,
) -> Step<(Answer, Connection)> {
    let body: SendBody = StreamBody::new(stream::unfold(receive, |mut receive| async {
        let data = receive.recv().await?;
        Some((Ok::<_, std::io::Error>(Frame::data(data)), receive))
    }))
    .boxed_unsync();
    let head = Head {
        method: &ready.method,
        target: &ready.target,
        headers: &ready.headers,
        absolute: false,
    };
    let answer = connection
        .send(&head, body, |_| {})
        .await
        .map_err(|e| failed(ApiPhase::Waiting, e.error))?;
    Ok((answer, connection))
}

/// A message with its prefix: not compressed, and the size.
fn frame(data: &[u8]) -> Bytes {
    let mut out = BytesMut::with_capacity(data.len() + 5);
    out.put_u8(0);
    out.put_u32(data.len() as u32);
    out.put_slice(data);
    out.freeze()
}

/// Consecutive JSON values, each with its encoded form.
fn read_messages(kind: &MessageDescriptor, text: &str) -> Result<Vec<(String, Vec<u8>)>> {
    let invalid = |e: serde_json::Error| {
        Error::invalid(format!("the message does not fit {}", kind.full_name()))
            .with_detail(e.to_string())
    };
    let mut source = serde_json::Deserializer::from_str(text);
    let mut out = Vec::new();
    while source.end().is_err() {
        let message = DynamicMessage::deserialize(kind.clone(), &mut source).map_err(invalid)?;
        let data = message.encode_to_vec();
        if data.len() > MAX_MESSAGE {
            return Err(Error::invalid("the message is too large"));
        }
        out.push((show(&message).unwrap_or_default(), data));
    }
    Ok(out)
}

fn show(message: &DynamicMessage) -> Option<String> {
    let mut out = Vec::new();
    let mut writer = serde_json::Serializer::pretty(&mut out);
    let options = SerializeOptions::new().skip_default_fields(false);
    message.serialize_with_options(&mut writer, &options).ok()?;
    String::from_utf8(out).ok()
}

#[derive(Debug, Default)]
struct End {
    code: u32,
    message: String,
    headers: Vec<ApiHeader>,
}

impl End {
    fn event(self) -> ApiStreamEvent {
        ApiStreamEvent::Closed {
            code: self.code,
            reason: self.message,
            headers: self.headers,
        }
    }

    fn read(headers: Vec<ApiHeader>) -> Option<Self> {
        let find = |name: &str| {
            headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case(name))
                .map(|h| h.value.trim())
        };
        let code = find("grpc-status")?.parse().unwrap_or(UNKNOWN);
        let message = find("grpc-message").unwrap_or_default();
        Some(Self {
            code,
            message: percent_decode_str(message).decode_utf8_lossy().into_owned(),
            headers,
        })
    }
}

enum Item {
    Message(Vec<u8>),
    End(End),
}

struct Reader {
    answer: Answer,
    buffer: BytesMut,
    encoding: String,
    trailers: Vec<ApiHeader>,
    over: bool,
}

impl Reader {
    fn new(answer: Answer) -> Self {
        Self {
            encoding: values(&answer, "grpc-encoding").join(","),
            answer,
            buffer: BytesMut::new(),
            trailers: Vec::new(),
            over: false,
        }
    }

    /// The status may come in the headers, when there is nothing else to say. And what is not gRPC
    /// has no status: it is guessed from HTTP, as the specification asks.
    fn early_end(&mut self) -> Option<End> {
        if let Some(end) = End::read(self.answer.headers.clone()) {
            return Some(end);
        }
        let status = self.answer.status;
        let grpc = values(&self.answer, "content-type")
            .first()
            .is_some_and(|t| t.to_ascii_lowercase().starts_with("application/grpc"));
        if status == 200 && grpc {
            return None;
        }
        let code = match status {
            400 => 13,
            401 => 16,
            403 => 7,
            404 => UNIMPLEMENTED,
            429 | 502..=504 => 14,
            _ => UNKNOWN,
        };
        Some(End {
            code,
            message: format!("the server does not answer as gRPC: HTTP {status}"),
            headers: Vec::new(),
        })
    }

    /// Can be dropped halfway without losing anything.
    async fn next(&mut self) -> Step<Item> {
        let broken = |text: &str| Box::new(failure(ApiPhase::Download, ErrorCode::Network, text));
        loop {
            if let Some((flag, size)) = self
                .buffer
                .get(..5)
                .map(|h| (h[0], u32::from_be_bytes([h[1], h[2], h[3], h[4]]) as usize))
            {
                if size > MAX_MESSAGE {
                    return Err(Box::new(failure(
                        ApiPhase::Download,
                        ErrorCode::Unsupported,
                        "the message is too large",
                    )));
                }
                if self.buffer.len() >= 5 + size {
                    self.buffer.advance(5);
                    let data = self.buffer.split_to(size).to_vec();
                    if flag == 0 {
                        return Ok(Item::Message(data));
                    }
                    let mut decoder = Decoder::new(&self.encoding);
                    let mut out = Vec::new();
                    let done = decoder
                        .push(&data, &mut out, MAX_MESSAGE)
                        .and_then(|state| match state {
                            Decoded::More => {
                                let room = MAX_MESSAGE - out.len();
                                decoder.finish(&mut out, room)
                            }
                            full => Ok(full),
                        });
                    return match done {
                        Ok(Decoded::More) => Ok(Item::Message(out)),
                        _ => Err(broken("a compressed message is invalid or too large")),
                    };
                }
            }
            if self.over {
                if !self.buffer.is_empty() {
                    return Err(broken("the last message is incomplete"));
                }
                let trailers = std::mem::take(&mut self.trailers);
                return Ok(Item::End(End::read(trailers).unwrap_or(End {
                    code: UNKNOWN,
                    message: "the server ended without a status".into(),
                    headers: Vec::new(),
                })));
            }
            match self.answer.body.frame().await {
                None => self.over = true,
                Some(Err(e)) => {
                    return Err(failed(ApiPhase::Download, crate::conn::network(&e)));
                }
                Some(Ok(frame)) => match frame.into_data() {
                    Ok(data) => self.buffer.extend_from_slice(&data),
                    Err(frame) => {
                        if let Ok(trailers) = frame.into_trailers() {
                            self.trailers = header_list(&trailers);
                        }
                    }
                },
            }
        }
    }
}
