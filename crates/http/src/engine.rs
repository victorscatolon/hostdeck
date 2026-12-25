//! Sends a request: headers, authentication, redirects, cookies, connection and response.
use crate::address::Target;
use crate::auth::digest::Digests;
use crate::auth::{self, Subject, find, has, ntlm};
use crate::body::{decode_text, language, mime};
use crate::conn::{Answer, Connection, Head, Pool, header_name, header_value};
use crate::decode::{Decoded, Decoder};
use crate::dial::{Dial, Progress, ProxyServer, Step, failed, millis, proxy_for};
use crate::mask::Masks;
use crate::payload::{Payload, SentAt, parameter};
use crate::tls::Tls;
use crate::{CookieJar, Observer, Outcome, Request, Route, sse, tls};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hostdeck_core::api::{
    ApiAuthKind, ApiCookie, ApiHop, ApiHttpVersion, ApiPhase, ApiResponse, ApiSent,
};
use hostdeck_core::{Error, ErrorCode, Result};
use http_body_util::BodyExt;
use hyper::body::Incoming;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// Of the text that goes with the response. The rest is asked for later.
const TEXT_LIMIT: usize = 1 << 20;
/// Body of a response that is not shown, read only to use the connection again.
const DRAIN: usize = 256 << 10;
const DRAIN_TIME: Duration = Duration::from_secs(2);
/// Answers to a challenge: the first, and one more if the nonce had expired.
const CHALLENGES: u32 = 3;
/// Room for each piece of a stream of events.
const PIECE: usize = 16 << 20;
const AGENT: &str = concat!("Hostdeck/", env!("CARGO_PKG_VERSION"));

pub(crate) struct Inner {
    pub tls: Tls,
    pool: Pool,
    digests: Digests,
}

/// Cloning shares the connections.
#[derive(Clone)]
pub struct Engine(pub(crate) Arc<Inner>);

/// What is known so far. Survives an interruption.
#[derive(Default)]
struct Run {
    masks: Masks,
    sent: ApiSent,
    response: Option<ApiResponse>,
    body: Vec<u8>,
    transferred: u64,
    truncated: bool,
    hops: Vec<ApiHop>,
    cookies: Vec<ApiCookie>,
}

/// One address of the chain of redirects.
struct Hop {
    method: String,
    target: Target,
    headers: Vec<(String, String)>,
    payload: Payload,
    /// The authentication belongs to the first origin.
    auth: bool,
}

/// Everything that goes on the wire.
#[derive(Clone)]
pub(crate) struct Ready {
    pub method: String,
    pub target: Target,
    pub headers: Vec<(String, String)>,
    pub payload: Payload,
}

impl Ready {
    fn subject<'a>(&'a mut self, masks: &'a mut Masks) -> Subject<'a> {
        Subject {
            method: &self.method,
            target: &mut self.target,
            headers: &mut self.headers,
            payload: &mut self.payload,
            masks,
        }
    }

    pub(crate) fn shown(&self, masks: &Masks) -> ApiSent {
        ApiSent {
            method: self.method.clone(),
            url: masks.text(&self.target.url()),
            headers: self
                .headers
                .iter()
                .map(|(name, value)| masks.header(name, value))
                .collect(),
            body: self.payload.preview.as_deref().map(|b| masks.text(b)),
            body_size: self.payload.size,
        }
    }
}

/// What a conversation needs besides the outcome.
#[derive(Default)]
pub(crate) struct Handshake {
    /// When the server accepts to change the protocol.
    pub open: Option<(Answer, Connection)>,
    pub masks: Masks,
}

/// Where the connections for a request come from.
pub(crate) struct Path<'a> {
    pub request: &'a Request,
    pub progress: &'a Progress<'a>,
    pub cancel: &'a CancellationToken,
    pub proxy: Option<ProxyServer>,
    pub version: ApiHttpVersion,
    /// An HTTP proxy could not forward what is said, even without TLS.
    tunnel: bool,
    key: String,
}

impl<'a> Path<'a> {
    pub fn new(
        request: &'a Request,
        target: &Target,
        progress: &'a Progress<'a>,
        cancel: &'a CancellationToken,
    ) -> Result<Self> {
        let options = &request.options;
        let proxy = proxy_for(options, target)?;
        let ntlm = request.auth.kind == ApiAuthKind::Ntlm;
        let version = match options.http_version {
            // NTLM authenticates a connection, which HTTP/2 shares.
            ApiHttpVersion::Auto if ntlm => ApiHttpVersion::Http1,
            version => version,
        };
        let tunnel =
            version == ApiHttpVersion::Http2 || find(&request.headers, "Upgrade").is_some();
        let mut hash = Sha256::new();
        let mut add = |text: &str| {
            hash.update((text.len() as u64).to_le_bytes());
            hash.update(text);
        };
        add(match &options.route {
            Route::Direct => "",
            Route::Host { id, .. } => id,
        });
        add(&target.origin());
        add(match version {
            ApiHttpVersion::Auto => "auto",
            ApiHttpVersion::Http1 => "1",
            ApiHttpVersion::Http2 => "2",
        });
        if target.tls {
            add(&tls::settings_id(options, &target.host, target.port));
        }
        if let Some(proxy) = &proxy {
            add(&format!("{:?} {}:{}", proxy.kind, proxy.host, proxy.port));
            add(proxy.authorization().as_ref().map_or("", |a| a.expose()));
            add(&tls::settings_id(options, &proxy.host, proxy.port));
        }
        add(if tunnel { "tunnel" } else { "" });
        if ntlm {
            for name in ["username", "password", "domain"] {
                add(auth::param(&request.auth, name));
            }
        }
        Ok(Self {
            request,
            progress,
            cancel,
            proxy,
            version,
            tunnel,
            key: STANDARD.encode(hash.finalize()),
        })
    }

    /// The proxy receives the request itself, not a tunnel.
    fn absolute(&self, target: &Target) -> bool {
        !target.tls && !self.tunnel && self.proxy.as_ref().is_some_and(ProxyServer::forwards)
    }
}

impl Engine {
    pub fn new() -> Result<Self> {
        Ok(Self(Arc::new(Inner {
            tls: Tls::new(),
            pool: Pool::default(),
            digests: Digests::default(),
        })))
    }

    /// Closes the connections kept to be used again.
    pub fn close_idle(&self) {
        self.0.pool.clear();
    }

    /// Never fails outright: what went wrong is in [`Outcome::failure`]. Stopping a stream of
    /// events is not a failure.
    pub async fn send(
        &self,
        request: Request,
        observer: &dyn Observer,
        cancel: &CancellationToken,
    ) -> Outcome {
        self.run(request, observer, cancel, &mut Handshake::default())
            .await
    }

    pub(crate) async fn run(
        &self,
        request: Request,
        observer: &dyn Observer,
        cancel: &CancellationToken,
        upgraded: &mut Handshake,
    ) -> Outcome {
        let started = Instant::now();
        let progress = Progress::new(observer);
        let mut run = Run::default();
        run.masks.add_all(&request.mask);
        auth::mask(&request.auth, &mut run.masks);
        let limit = async {
            match request.options.timeout {
                Some(timeout) => tokio::time::sleep(timeout).await,
                None => std::future::pending().await,
            }
            if progress.streaming.load(Ordering::Relaxed) {
                std::future::pending::<()>().await;
            }
        };
        let result = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                if progress.streaming.load(Ordering::Relaxed) {
                    Ok(())
                } else {
                    Err(failed(progress.phase(), Error::cancelled()))
                }
            }
            result = self.drive(&request, &progress, cancel, &mut run, upgraded) => result,
            () = limit => Err(failed(
                progress.phase(),
                Error::new(ErrorCode::Timeout, "the time limit of the request was reached"),
            )),
        };
        let failure = result.err().map(|failure| {
            let mut failure = *failure;
            failure.error = failure.error.map(|e| run.masks.error(e));
            failure
        });
        let mut response = run.response.take();
        if let Some(response) = &mut response {
            complete(response, &mut run);
            response.timings = progress.timings();
            response.timings.total = millis(started);
        }
        upgraded.masks = run.masks;
        Outcome {
            sent: run.sent,
            response,
            body: run.body,
            failure,
        }
    }

    async fn drive(
        &self,
        request: &Request,
        progress: &Progress<'_>,
        cancel: &CancellationToken,
        run: &mut Run,
        upgraded: &mut Handshake,
    ) -> Step<()> {
        let preparing = |e| failed(ApiPhase::Preparing, e);
        progress.enter(ApiPhase::Preparing);
        let options = &request.options;
        let mut hop = first_hop(request).await.map_err(preparing)?;
        let mut challenges = 0;
        loop {
            let path = Path::new(request, &hop.target, progress, cancel).map_err(preparing)?;
            if let Some(password) = path.proxy.as_ref().and_then(ProxyServer::password) {
                run.masks.add(password.expose());
            }
            let mut ready = self
                .compose(request, &hop, &path, &mut run.masks)
                .await
                .map_err(preparing)?;
            run.sent = ready.shown(&run.masks);
            let (mut answer, mut connection) = self.exchange(&path, &ready, None).await?;
            if answer.status == 401 && hop.auth && challenges < CHALLENGES {
                let answered = has(&ready.headers, "Authorization");
                let offers = values(&answer, "www-authenticate");
                let again = self
                    .0
                    .digests
                    .challenged(
                        &request.auth,
                        &ready.subject(&mut run.masks),
                        offers.iter().map(String::as_str),
                        answered,
                    )
                    .map_err(|e| failed(ApiPhase::Waiting, e))?;
                if again {
                    challenges += 1;
                    self.discard(&path, answer.body, connection).await;
                    continue;
                }
                if request.auth.kind == ApiAuthKind::Ntlm
                    && !answered
                    && !auth::flag(&request.auth, "disableRetryRequest", false)
                {
                    (answer, connection) = self.ntlm(&path, ready, answer, connection, run).await?;
                }
            }
            let set = values(&answer, "set-cookie");
            let store =
                |jar: &CookieJar| jar.store_from(&hop.target, set.iter().map(String::as_str));
            for cookie in match &options.cookies {
                Some(jar) => store(jar),
                None => store(&CookieJar::default()),
            } {
                run.cookies.retain(|c| {
                    (&c.name, &c.domain, &c.path) != (&cookie.name, &cookie.domain, &cookie.path)
                });
                run.cookies.push(cookie);
            }
            if answer.status == 101 {
                let url = run.masks.text(&hop.target.url());
                run.response = Some(ApiResponse {
                    redirects: run.hops.clone(),
                    cookies: run.cookies.clone(),
                    ..response(&answer, &connection, &url)
                });
                upgraded.open = Some((answer, connection));
                return Ok(());
            }
            let next = redirect(options.follow_redirects, &answer, &hop);
            let Some((location, target)) = next else {
                return self.receive(&path, &hop, answer, connection, run).await;
            };
            if run.hops.len() >= options.max_redirects as usize {
                self.receive(&path, &hop, answer, connection, run).await?;
                return Err(failed(
                    ApiPhase::Waiting,
                    Error::new(
                        ErrorCode::Network,
                        format!("more than {} redirects", options.max_redirects),
                    ),
                ));
            }
            run.hops.push(ApiHop {
                method: hop.method.clone(),
                url: run.masks.text(&hop.target.url()),
                status: answer.status,
                location: run.masks.text(&location),
            });
            let status = answer.status;
            self.discard(&path, answer.body, connection).await;
            hop = follow(hop, target, status, options.keep_method, &run.masks);
            challenges = 0;
        }
    }

    /// Headers in the order of the user, then the ones that are missing.
    async fn compose(
        &self,
        request: &Request,
        hop: &Hop,
        path: &Path<'_>,
        masks: &mut Masks,
    ) -> Result<Ready> {
        let mut ready = compose(request, hop)?;
        let user = hop.target.user.as_ref();
        if let Some((_, password)) = user {
            masks.add(password.expose());
        }
        if hop.auth {
            auth::apply(&request.auth, ready.subject(masks)).await?;
            self.0
                .digests
                .prepare(&request.auth, &mut ready.subject(masks))
                .await?;
        }
        if let (Some((user, password)), ApiAuthKind::None | ApiAuthKind::Inherit) =
            (user, request.auth.kind)
            && !has(&ready.headers, "Authorization")
        {
            let pair = STANDARD.encode(format!("{user}:{}", password.expose()));
            ready
                .headers
                .push(("Authorization".into(), format!("Basic {pair}")));
        }
        if path.absolute(&ready.target)
            && let Some(value) = path.proxy.as_ref().and_then(ProxyServer::authorization)
            && !has(&ready.headers, "Proxy-Authorization")
        {
            ready
                .headers
                .push(("Proxy-Authorization".into(), value.expose().to_owned()));
        }
        frame(&mut ready)?;
        for (name, value) in &ready.headers {
            header_name(name)?;
            header_value(name, value)?;
        }
        Ok(ready)
    }

    /// Request of a conversation: without a body of its own, and never redirected.
    pub(crate) async fn prepare(
        &self,
        request: &Request,
        target: Target,
        path: &Path<'_>,
        masks: &mut Masks,
    ) -> Result<Ready> {
        let hop = Hop {
            method: request.method.clone(),
            target,
            headers: request.headers.clone(),
            payload: Payload::default(),
            auth: true,
        };
        self.compose(request, &hop, path, masks).await
    }

    /// Opens a connection.
    pub(crate) async fn connect(&self, path: &Path<'_>, target: &Target) -> Step<Connection> {
        let alpn: &[&[u8]] = match path.version {
            ApiHttpVersion::Auto => &[b"h2", b"http/1.1"],
            ApiHttpVersion::Http1 => &[b"http/1.1"],
            ApiHttpVersion::Http2 => &[b"h2"],
        };
        let only_h2 = path.version == ApiHttpVersion::Http2;
        let mut dialed = Dial {
            tls: &self.0.tls,
            options: &path.request.options,
            target,
            proxy: path.proxy.as_ref(),
            tunnel: path.tunnel,
            alpn,
            progress: path.progress,
            cancel: path.cancel,
        }
        .open()
        .await?;
        if only_h2 && target.tls && !dialed.h2 {
            return Err(failed(
                ApiPhase::Tls,
                Error::new(ErrorCode::Unsupported, "the server does not offer HTTP/2"),
            ));
        }
        dialed.h2 |= only_h2;
        let connection = Connection::new(dialed)
            .await
            .map_err(|e| failed(ApiPhase::Connect, e))?;
        // Others can use it from now on.
        if let Some(mut shared) = connection.share() {
            shared.reused = false;
            self.0.pool.put(&path.key, connection);
            return Ok(shared);
        }
        Ok(connection)
    }

    pub(crate) fn idle(&self, path: &Path<'_>) -> Option<Connection> {
        self.0.pool.take(&path.key)
    }

    /// `lease`: the request has to go through this connection.
    async fn exchange(
        &self,
        path: &Path<'_>,
        ready: &Ready,
        lease: Option<Connection>,
    ) -> Step<(Answer, Connection)> {
        let leased = lease.is_some();
        let mut next = lease.or_else(|| self.idle(path));
        loop {
            let mut connection = match next.take() {
                Some(connection) => connection,
                None => self.connect(path, &ready.target).await?,
            };
            path.progress.enter(ApiPhase::Waiting);
            let sent = SentAt::new();
            let expects = find(&ready.headers, "Expect")
                .is_some_and(|v| v.eq_ignore_ascii_case("100-continue"));
            let (open, gate) = watch::channel(false);
            let body = ready.payload.body(&sent, expects.then_some(gate));
            let head = Head {
                method: &ready.method,
                target: &ready.target,
                headers: &ready.headers,
                absolute: path.absolute(&ready.target),
            };
            let informed = move |status| {
                if status == 100 {
                    let _ = open.send(true);
                }
            };
            match connection.send(&head, body, informed).await {
                Ok(answer) => {
                    path.progress.took(ApiPhase::Waiting, sent.get());
                    return Ok((answer, connection));
                }
                // The server may close an idle connection at the moment it is used again.
                Err(e)
                    if connection.reused
                        && !leased
                        && (e.unsent || is_idempotent(&ready.method)) => {}
                Err(e) => return Err(failed(ApiPhase::Waiting, e.error)),
            }
        }
    }

    /// The server refused the request and offered NTLM: three messages in the same connection.
    async fn ntlm(
        &self,
        path: &Path<'_>,
        mut ready: Ready,
        answer: Answer,
        connection: Connection,
        run: &mut Run,
    ) -> Step<(Answer, Connection)> {
        let offers = values(&answer, "www-authenticate");
        let Some((scheme, _)) = ntlm::offered(offers.iter().map(String::as_str)) else {
            return Ok((answer, connection));
        };
        let hello = ntlm::negotiate();
        let mut first = ready.clone();
        first.payload = Payload::default();
        first
            .headers
            .push(("Authorization".into(), ntlm::header(scheme, &hello)));
        first
            .headers
            .retain(|(n, _)| !n.eq_ignore_ascii_case("Expect"));
        frame(&mut first).map_err(|e| failed(ApiPhase::Preparing, e))?;
        let lease = self.reclaim(answer.body, connection).await;
        let (answer, connection) = self.exchange(path, &first, lease).await?;
        let offers = values(&answer, "www-authenticate");
        let Some((scheme, Some(challenge))) =
            ntlm::offered(offers.iter().map(String::as_str)).filter(|_| answer.status == 401)
        else {
            return Ok((answer, connection));
        };
        let binding = connection.peer.leaf.as_deref().map(tls::channel_binding);
        let message = ntlm::authenticate(&path.request.auth, &hello, &challenge, binding)
            .map_err(|e| failed(ApiPhase::Waiting, e))?;
        let Some(connection) = self.reclaim(answer.body, connection).await else {
            return Err(failed(
                ApiPhase::Waiting,
                Error::new(
                    ErrorCode::Network,
                    "the server closed the connection during the NTLM authentication",
                ),
            ));
        };
        ready
            .headers
            .push(("Authorization".into(), ntlm::header(scheme, &message)));
        run.sent = ready.shown(&run.masks);
        self.exchange(path, &ready, Some(connection)).await
    }

    /// Reads a body nobody will see. `None` if the connection cannot be used again.
    async fn reclaim(&self, mut body: Incoming, mut connection: Connection) -> Option<Connection> {
        let read = async {
            let mut size = 0;
            while let Some(frame) = body.frame().await {
                size += frame.ok()?.data_ref().map_or(0, |d| d.len());
                if size > DRAIN {
                    return None;
                }
            }
            Some(())
        };
        tokio::time::timeout(DRAIN_TIME, read).await.ok()??;
        connection.ready().await.then_some(connection)
    }

    async fn discard(&self, path: &Path<'_>, body: Incoming, connection: Connection) {
        if let Some(connection) = self.reclaim(body, connection).await {
            self.release(path, connection).await;
        }
    }

    async fn release(&self, path: &Path<'_>, mut connection: Connection) {
        // One in HTTP/2 is already in the pool.
        if !connection.is_h2() && connection.ready().await {
            self.0.pool.put(&path.key, connection);
        }
    }

    async fn receive(
        &self,
        path: &Path<'_>,
        hop: &Hop,
        answer: Answer,
        connection: Connection,
        run: &mut Run,
    ) -> Step<()> {
        let progress = path.progress;
        let mut response = response(&answer, &connection, &run.masks.text(&hop.target.url()));
        response.redirects = run.hops.clone();
        response.cookies = run.cookies.clone();
        let mut events =
            (mime(&response.content_type) == "text/event-stream").then(sse::Parser::default);
        run.response = Some(response.clone());
        progress.enter(ApiPhase::Download);
        if events.is_some() {
            progress.streaming.store(true, Ordering::Relaxed);
            progress.observer().streaming(&response);
        }
        let encodings = values(&answer, "content-encoding").join(",");
        let total = values(&answer, "content-length")
            .first()
            .and_then(|v| v.parse().ok());
        let mut decoder = Decoder::new(&encodings);
        let max = usize::try_from(path.request.options.max_body).unwrap_or(usize::MAX);
        let start = Instant::now();
        let mut last = Instant::now();
        let mut body = answer.body;
        let broken = |e: std::io::Error| {
            failed(
                ApiPhase::Download,
                Error::new(
                    ErrorCode::Corrupted,
                    "the compressed body is invalid or incomplete",
                )
                .with_detail(e.to_string()),
            )
        };
        loop {
            let frame = body.frame().await;
            let end = frame.is_none();
            let data = match frame {
                None => bytes::Bytes::new(),
                Some(Ok(frame)) => match frame.into_data() {
                    Ok(data) => data,
                    Err(_) => continue,
                },
                Some(Err(e)) => {
                    progress.took(ApiPhase::Download, start);
                    let error = crate::conn::network(&e);
                    return Err(failed(
                        ApiPhase::Download,
                        Error::new(
                            ErrorCode::Network,
                            "the connection was interrupted before the end of the response",
                        )
                        .with_detail(error.message),
                    ));
                }
            };
            run.transferred += data.len() as u64;
            // In small pieces: each one may grow a thousand times.
            for piece in data.chunks(16 << 10).chain(end.then_some(&[][..])) {
                let mut step = |out: &mut Vec<u8>, room| {
                    if end {
                        decoder.finish(out, room)
                    } else {
                        decoder.push(piece, out, room)
                    }
                };
                let state = if let Some(parser) = &mut events {
                    let mut out = Vec::new();
                    let state = step(&mut out, PIECE);
                    for event in parser.push(&out) {
                        progress.observer().event(event);
                    }
                    let room = max.saturating_sub(run.body.len()).min(out.len());
                    run.truncated |= room < out.len();
                    run.body.extend_from_slice(&out[..room]);
                    state
                } else {
                    let room = max.saturating_sub(run.body.len());
                    step(&mut run.body, room)
                };
                if state.map_err(broken)? == Decoded::Full {
                    run.truncated = true;
                    progress.took(ApiPhase::Download, start);
                    return Ok(());
                }
            }
            if end || last.elapsed() > Duration::from_millis(50) {
                last = Instant::now();
                progress.observer().progress(run.transferred, total);
            }
            if end {
                break;
            }
        }
        progress.took(ApiPhase::Download, start);
        self.release(path, connection).await;
        Ok(())
    }
}

async fn first_hop(request: &Request) -> Result<Hop> {
    let method = request.method.trim();
    let method = if method.is_empty() { "GET" } else { method };
    http::Method::from_bytes(method.as_bytes()).map_err(|_| Error::invalid("invalid method"))?;
    Ok(Hop {
        method: method.to_owned(),
        target: Target::parse(&request.url, request.options.encode_url, None)?,
        headers: request.headers.clone(),
        payload: Payload::new(
            &request.body,
            find(&request.headers, "Content-Type").filter(|v| !v.trim().is_empty()),
        )
        .await?,
        auth: true,
    })
}

/// Everything but the authentication and the size of the body.
fn compose(request: &Request, hop: &Hop) -> Result<Ready> {
    let mut headers: Vec<(String, String)> = Vec::with_capacity(hop.headers.len() + 8);
    // An empty one is not sent, not even with the default value.
    let mut without: Vec<&str> = Vec::new();
    for (name, value) in &hop.headers {
        let (name, value) = (name.trim(), value.trim());
        if value.is_empty() {
            without.push(name);
        } else {
            headers.push((name.into(), value.into()));
        }
    }
    let missing = |headers: &[(String, String)], name: &str| {
        !has(headers, name) && !without.iter().any(|w| w.eq_ignore_ascii_case(name))
    };
    if missing(&headers, "Host") {
        headers.insert(0, ("Host".into(), hop.target.authority()));
    }
    let events = find(&headers, "Accept").is_some_and(|a| a.contains("text/event-stream"));
    for (name, value) in [
        ("User-Agent", AGENT),
        ("Accept", "*/*"),
        (
            "Accept-Encoding",
            // Zstandard holds back the end of what arrived, which delays the events.
            if events {
                "gzip, deflate, br"
            } else {
                "gzip, deflate, br, zstd"
            },
        ),
    ] {
        if missing(&headers, name) {
            headers.push((name.into(), value.into()));
        }
    }
    if let Some(kind) = &hop.payload.content_type {
        let wanted = missing(&headers, "Content-Type") || hop.payload.multipart;
        match headers
            .iter_mut()
            .find(|(n, _)| n.eq_ignore_ascii_case("Content-Type"))
        {
            // The boundary is only known here.
            Some((_, value)) if hop.payload.multipart => {
                if parameter(value, "boundary").is_none() {
                    value.clone_from(kind);
                }
            }
            None if wanted => headers.push(("Content-Type".into(), kind.clone())),
            _ => {}
        }
    }
    if let Some(jar) = &request.options.cookies
        && !without.iter().any(|w| w.eq_ignore_ascii_case("Cookie"))
    {
        add_cookies(&mut headers, &jar.for_target(&hop.target));
    }
    Ok(Ready {
        method: hop.method.clone(),
        target: hop.target.clone(),
        headers,
        payload: hop.payload.clone(),
    })
}

/// Those written by the user win over the ones with the same name in the jar.
pub(crate) fn add_cookies(headers: &mut Vec<(String, String)>, cookies: &[ApiCookie]) {
    let own = headers
        .iter_mut()
        .find(|(n, _)| n.eq_ignore_ascii_case("Cookie"));
    let written: Vec<String> = own
        .iter()
        .flat_map(|(_, value)| value.split(';'))
        .map(|pair| pair.split('=').next().unwrap_or_default().trim().to_owned())
        .collect();
    let text: Vec<String> = cookies
        .iter()
        .filter(|c| !written.contains(&c.name))
        .map(|c| {
            if c.name.is_empty() {
                c.value.clone()
            } else {
                format!("{}={}", c.name, c.value)
            }
        })
        .collect();
    if text.is_empty() {
        return;
    }
    let text = text.join("; ");
    match own {
        Some((_, value)) => *value = format!("{}; {text}", value.trim_end_matches([';', ' '])),
        None => headers.push(("Cookie".into(), text)),
    }
}

/// `Content-Length` and `Transfer-Encoding` always say the truth about the body.
fn frame(ready: &mut Ready) -> Result<()> {
    let is = |name: &str, what: &str| name.eq_ignore_ascii_case(what);
    let codings: Vec<String> = ready
        .headers
        .iter()
        .filter(|(n, _)| is(n, "Transfer-Encoding"))
        .map(|(_, v)| v.trim().to_ascii_lowercase())
        .collect();
    if codings.iter().any(|c| c != "chunked" && c != "identity") {
        return Err(Error::new(
            ErrorCode::Unsupported,
            "only the chunked transfer encoding is supported",
        ));
    }
    let size = ready.payload.size;
    if codings.iter().any(|c| c == "chunked") && size > 0 {
        ready.headers.retain(|(n, _)| !is(n, "Content-Length"));
        return Ok(());
    }
    ready.headers.retain(|(n, _)| !is(n, "Transfer-Encoding"));
    let wanted = ready.payload.present || matches!(ready.method.as_str(), "POST" | "PUT" | "PATCH");
    let mut written = false;
    ready.headers.retain_mut(|(name, value)| {
        if !is(name, "Content-Length") {
            return true;
        }
        *value = size.to_string();
        wanted && !std::mem::replace(&mut written, true)
    });
    if wanted && !written {
        ready
            .headers
            .push(("Content-Length".into(), size.to_string()));
    }
    Ok(())
}

fn is_idempotent(method: &str) -> bool {
    matches!(
        method,
        "GET" | "HEAD" | "PUT" | "DELETE" | "OPTIONS" | "TRACE" | "QUERY"
    )
}

pub(crate) fn values(answer: &Answer, name: &str) -> Vec<String> {
    answer
        .headers
        .iter()
        .filter(|h| h.name.eq_ignore_ascii_case(name))
        .map(|h| h.value.clone())
        .collect()
}

fn redirect(follow: bool, answer: &Answer, hop: &Hop) -> Option<(String, Target)> {
    if !follow || !matches!(answer.status, 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let location = values(answer, "location").into_iter().next()?;
    let target = hop.target.join(&location)?;
    Some((location, target))
}

fn follow(hop: Hop, target: Target, status: u16, keep_method: bool, masks: &Masks) -> Hop {
    let same = hop.target.same_origin(&target);
    let mut next = Hop {
        auth: hop.auth && same,
        target,
        ..hop
    };
    let to_get = match status {
        301 | 302 => next.method == "POST",
        303 => next.method != "GET" && next.method != "HEAD",
        _ => false,
    };
    if to_get && !keep_method {
        next.method = "GET".into();
        next.payload = Payload::default();
        next.headers.retain(|(name, _)| {
            let name = name.to_ascii_lowercase();
            !name.starts_with("content-") && name != "transfer-encoding" && name != "expect"
        });
    }
    if !same {
        next.headers.retain(|(name, value)| {
            !["authorization", "cookie", "proxy-authorization", "host"]
                .iter()
                .any(|h| name.trim().eq_ignore_ascii_case(h))
                && !masks.found_in(value)
        });
    }
    next
}

pub(crate) fn response(answer: &Answer, connection: &Connection, url: &str) -> ApiResponse {
    ApiResponse {
        status: answer.status,
        status_text: answer.status_text.clone(),
        protocol: match answer.version {
            http::Version::HTTP_2 => "HTTP/2".into(),
            version => format!("{version:?}"),
        },
        url: url.to_owned(),
        headers: answer.headers.clone(),
        content_type: values(answer, "content-type")
            .into_iter()
            .next()
            .unwrap_or_default(),
        remote_address: connection.peer.address.clone(),
        reused: connection.reused,
        tls: connection.peer.tls.clone(),
        ..ApiResponse::default()
    }
}

/// What depends on the whole body, or on what came of it.
fn complete(response: &mut ApiResponse, run: &mut Run) {
    let body = &run.body;
    response.size = body.len() as u64;
    response.transferred = run.transferred;
    response.truncated = run.truncated;
    let cut = body.len() > TEXT_LIMIT;
    let start = &body[..body.len().min(TEXT_LIMIT)];
    response.text = decode_text(start, &response.content_type, cut || run.truncated);
    response.text_truncated = response.text.is_some() && (cut || run.truncated);
    response.language = language(
        response.text.as_deref().unwrap_or_default(),
        &response.content_type,
    );
}
