//! Opens the stream to a server: directly, through a proxy or through an SSH host.
use crate::address::{Target, address};
use crate::tls::Tls;
use crate::{Observer, Options, Proxy, Route};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures::stream::{FuturesUnordered, StreamExt};
use hostdeck_core::api::{ApiFailure, ApiPhase, ApiTimings, ApiTls};
use hostdeck_core::ssh::BoxStream;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hyper_util::client::proxy::matcher::Matcher;
use percent_encoding::percent_decode_str;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

/// Boxed: it has a certificate and is the rare case.
pub(crate) type Step<T> = Result<T, Box<ApiFailure>>;

pub(crate) fn failed(phase: ApiPhase, error: Error) -> Box<ApiFailure> {
    Box::new(ApiFailure {
        phase,
        error: Some(error),
        ..ApiFailure::default()
    })
}

/// Where the request is and how long each step took. Read also when it is interrupted.
pub(crate) struct Progress<'a> {
    observer: &'a dyn Observer,
    state: Mutex<(ApiPhase, ApiTimings)>,
    /// A stream of events arrived: the time limit does not count anymore.
    pub streaming: AtomicBool,
}

impl<'a> Progress<'a> {
    pub fn new(observer: &'a dyn Observer) -> Self {
        Self {
            observer,
            state: Mutex::default(),
            streaming: AtomicBool::new(false),
        }
    }
    pub fn observer(&self) -> &'a dyn Observer {
        self.observer
    }
    pub fn enter(&self, phase: ApiPhase) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).0 = phase;
        self.observer.phase(phase);
    }
    pub fn phase(&self) -> ApiPhase {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).0
    }
    /// Adds up: a redirect goes through the same steps again.
    pub fn took(&self, phase: ApiPhase, since: Instant) {
        let timings = &mut self.state.lock().unwrap_or_else(PoisonError::into_inner).1;
        let slot = match phase {
            ApiPhase::Tunnel => &mut timings.tunnel,
            ApiPhase::Dns => &mut timings.dns,
            ApiPhase::Connect => &mut timings.connect,
            ApiPhase::Tls => &mut timings.tls,
            ApiPhase::Waiting => &mut timings.waiting,
            ApiPhase::Download => &mut timings.download,
            _ => return,
        };
        *slot = Some(slot.unwrap_or(0.0) + millis(since));
    }
    pub fn timings(&self) -> ApiTimings {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .1
            .clone()
    }
}

pub(crate) fn millis(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Peer {
    pub address: Option<String>,
    pub tls: Option<ApiTls>,
    /// Certificate of the server, DER.
    pub leaf: Option<Vec<u8>>,
}

pub(crate) struct Dialed {
    pub stream: BoxStream,
    pub peer: Peer,
    pub h2: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProxyKind {
    Http,
    Https,
    Socks5,
}

#[derive(Debug, Clone)]
pub(crate) struct ProxyServer {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    user: Option<(String, Secret)>,
}

impl ProxyServer {
    /// Value of `Proxy-Authorization`.
    pub fn authorization(&self) -> Option<Secret> {
        let (user, password) = self.user.as_ref()?;
        Some(Secret::new(format!(
            "Basic {}",
            STANDARD.encode(format!("{user}:{}", password.expose()))
        )))
    }

    pub fn password(&self) -> Option<&Secret> {
        self.user.as_ref().map(|(_, password)| password)
    }

    /// A request without TLS goes whole to an HTTP proxy, instead of through a tunnel.
    pub fn forwards(&self) -> bool {
        self.kind != ProxyKind::Socks5
    }

    fn parse(text: &str) -> Result<Self> {
        let invalid = || Error::invalid("invalid proxy address");
        let text = text.trim();
        let text = if text.contains("://") {
            text.to_owned()
        } else {
            format!("http://{text}")
        };
        let (scheme, rest) = text.split_once("://").ok_or_else(invalid)?;
        let (kind, port) = match scheme.to_ascii_lowercase().as_str() {
            "http" => (ProxyKind::Http, 80),
            "https" => (ProxyKind::Https, 443),
            "socks5" | "socks5h" | "socks" => (ProxyKind::Socks5, 1080),
            _ => {
                return Err(Error::new(
                    ErrorCode::Unsupported,
                    "only http, https and socks5 proxies are supported",
                ));
            }
        };
        // With a scheme known to the parser, the rules are the same for the three.
        let url = url::Url::parse(&format!("http://{rest}")).map_err(|_| invalid())?;
        let explicit = rest
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|a| a.ends_with(":80"));
        let host = match url.host().ok_or_else(invalid)? {
            url::Host::Domain(name) => name.to_owned(),
            url::Host::Ipv4(ip) => ip.to_string(),
            url::Host::Ipv6(ip) => ip.to_string(),
        };
        let decode = |s: &str| percent_decode_str(s).decode_utf8_lossy().into_owned();
        let user = (!url.username().is_empty()).then(|| {
            (
                decode(url.username()),
                Secret::new(decode(url.password().unwrap_or_default())),
            )
        });
        Ok(Self {
            kind,
            host,
            port: url.port().unwrap_or(if explicit { 80 } else { port }),
            user,
        })
    }
}

/// Proxy to use for a target, if any.
pub(crate) fn proxy_for(options: &Options, target: &Target) -> Result<Option<ProxyServer>> {
    match &options.proxy {
        Proxy::None => Ok(None),
        Proxy::Url(url) if url.expose().trim().is_empty() => Ok(None),
        Proxy::Url(url) => ProxyServer::parse(url.expose()).map(Some),
        // The settings of this computer say nothing about the network of the host. And a proxy
        // cannot reach what listens only here.
        Proxy::System if matches!(options.route, Route::Host { .. }) || target.is_loopback() => {
            Ok(None)
        }
        Proxy::System => system_proxy(&Matcher::from_system(), target),
    }
}

fn system_proxy(matcher: &Matcher, target: &Target) -> Result<Option<ProxyServer>> {
    let Ok(uri) = format!("{}/", target.origin()).parse::<http::Uri>() else {
        return Ok(None);
    };
    let Some(found) = matcher.intercept(&uri) else {
        return Ok(None);
    };
    let mut proxy = ProxyServer::parse(&found.uri().to_string())?;
    proxy.user = found
        .raw_auth()
        .map(|(user, password)| (user.to_owned(), Secret::new(password)))
        .or_else(|| {
            let value = found.basic_auth()?.to_str().ok()?.strip_prefix("Basic ")?;
            let text = String::from_utf8(STANDARD.decode(value).ok()?).ok()?;
            let (user, password) = text.split_once(':')?;
            Some((user.to_owned(), Secret::new(password)))
        });
    Ok(Some(proxy))
}

pub(crate) struct Dial<'a> {
    pub tls: &'a Tls,
    pub options: &'a Options,
    pub target: &'a Target,
    pub proxy: Option<&'a ProxyServer>,
    /// Goes through an HTTP proxy with `CONNECT` even without TLS.
    pub tunnel: bool,
    pub alpn: &'a [&'a [u8]],
    pub progress: &'a Progress<'a>,
    pub cancel: &'a CancellationToken,
}

impl Dial<'_> {
    pub async fn open(self) -> Step<Dialed> {
        let Target { host, port, .. } = self.target;
        let mut peer = Peer::default();
        let mut stream = match self.proxy {
            None => {
                let (stream, address) = self.raw(host, *port).await?;
                peer.address = address;
                stream
            }
            Some(proxy) => {
                let (stream, _) = self.raw(&proxy.host, proxy.port).await?;
                let stream = if proxy.kind == ProxyKind::Https {
                    self.secure(stream, &proxy.host, proxy.port, &[])
                        .await?
                        .stream
                } else {
                    stream
                };
                let tunnel = async {
                    match proxy.kind {
                        ProxyKind::Socks5 => socks5(stream, proxy, host, *port).await,
                        _ if self.tunnel || self.target.tls => {
                            http_connect(stream, proxy, &self.target.address()).await
                        }
                        _ => Ok(stream),
                    }
                };
                self.progress.enter(ApiPhase::Connect);
                let start = Instant::now();
                let stream = tunnel.await.map_err(|e| failed(ApiPhase::Connect, e))?;
                self.progress.took(ApiPhase::Connect, start);
                stream
            }
        };
        let mut h2 = false;
        if self.target.tls {
            let secured = self.secure(stream, host, *port, self.alpn).await?;
            stream = secured.stream;
            h2 = secured.h2;
            peer.tls = Some(secured.info);
            peer.leaf = secured.leaf;
        }
        Ok(Dialed { stream, peer, h2 })
    }

    async fn secure(
        &self,
        stream: BoxStream,
        host: &str,
        port: u16,
        alpn: &[&[u8]],
    ) -> Step<crate::tls::Secured> {
        self.progress.enter(ApiPhase::Tls);
        let start = Instant::now();
        let secured = self
            .tls
            .connect(stream, host, port, self.options, alpn)
            .await?;
        self.progress.took(ApiPhase::Tls, start);
        Ok(secured)
    }

    async fn raw(&self, host: &str, port: u16) -> Step<(BoxStream, Option<String>)> {
        let progress = self.progress;
        if let Route::Host { dialer, .. } = &self.options.route {
            progress.enter(ApiPhase::Tunnel);
            let start = Instant::now();
            let channels = dialer
                .channels(self.cancel)
                .await
                .map_err(|e| failed(ApiPhase::Tunnel, e))?;
            progress.took(ApiPhase::Tunnel, start);
            progress.enter(ApiPhase::Connect);
            let start = Instant::now();
            let stream = channels
                .open_tcp(host, port)
                .await
                .map_err(|e| failed(ApiPhase::Connect, e))?;
            progress.took(ApiPhase::Connect, start);
            let known = host.parse::<IpAddr>().is_ok();
            return Ok((stream, known.then(|| address(host, port))));
        }
        let addresses = match host.parse::<IpAddr>() {
            Ok(ip) => vec![SocketAddr::new(ip, port)],
            Err(_) => {
                progress.enter(ApiPhase::Dns);
                let start = Instant::now();
                let found = tokio::net::lookup_host((host, port)).await.map_err(|e| {
                    let error = Error::new(
                        ErrorCode::Network,
                        format!("could not find the address of {host}"),
                    );
                    failed(ApiPhase::Dns, error.with_detail(e.to_string()))
                })?;
                progress.took(ApiPhase::Dns, start);
                interleave(found.collect())
            }
        };
        progress.enter(ApiPhase::Connect);
        let start = Instant::now();
        let stream = race(&addresses).await.map_err(|e| {
            let mut error = Error::from(e);
            if error.code == ErrorCode::Io {
                error.code = ErrorCode::Network;
            }
            error.message = format!(
                "could not connect to {}: {}",
                address(host, port),
                error.message
            );
            failed(ApiPhase::Connect, error)
        })?;
        progress.took(ApiPhase::Connect, start);
        let peer = stream.peer_addr().ok().map(|a| a.to_string());
        Ok((Box::new(stream), peer))
    }
}

/// Alternates the families, starting with the one the system prefers.
fn interleave(addresses: Vec<SocketAddr>) -> Vec<SocketAddr> {
    let first_v6 = addresses.first().is_some_and(SocketAddr::is_ipv6);
    let (mut a, mut b): (Vec<_>, Vec<_>) =
        addresses.into_iter().partition(|x| x.is_ipv6() == first_v6);
    let mut out = Vec::with_capacity(a.len() + b.len());
    a.reverse();
    b.reverse();
    while !a.is_empty() || !b.is_empty() {
        out.extend(a.pop());
        out.extend(b.pop());
    }
    out
}

/// Happy eyeballs (RFC 8305): each address gets a head start before the next one is tried.
async fn race(addresses: &[SocketAddr]) -> std::io::Result<TcpStream> {
    const HEAD_START: Duration = Duration::from_millis(250);
    let mut waiting = addresses.iter();
    let mut running = FuturesUnordered::new();
    let mut last = None;
    loop {
        match waiting.next() {
            Some(address) => running.push(TcpStream::connect(*address)),
            None if running.is_empty() => {
                return Err(last.unwrap_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::NotFound, "the name has no address")
                }));
            }
            None => {}
        }
        let more = waiting.len() > 0;
        tokio::select! {
            Some(result) = running.next() => match result {
                Ok(stream) => {
                    let _ = stream.set_nodelay(true);
                    return Ok(stream);
                }
                Err(e) => last = Some(e),
            },
            () = tokio::time::sleep(HEAD_START), if more => {}
        }
    }
}

async fn http_connect(mut stream: BoxStream, proxy: &ProxyServer, to: &str) -> Result<BoxStream> {
    const MAX_HEAD: usize = 64 << 10;
    let mut request = format!("CONNECT {to} HTTP/1.1\r\nHost: {to}\r\n");
    if let Some(value) = proxy.authorization() {
        request.push_str(&format!("Proxy-Authorization: {}\r\n", value.expose()));
    }
    request.push_str("\r\n");
    let request = zeroize::Zeroizing::new(request);
    stream.write_all(request.as_bytes()).await?;
    stream.flush().await?;
    let mut head = Vec::new();
    let end = loop {
        if let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            break end + 4;
        }
        if head.len() > MAX_HEAD {
            return Err(Error::new(
                ErrorCode::Network,
                "invalid answer from the proxy",
            ));
        }
        if stream.read_buf(&mut head).await? == 0 {
            return Err(Error::new(
                ErrorCode::Network,
                "the proxy closed the connection",
            ));
        }
    };
    let line = String::from_utf8_lossy(&head[..end]);
    let line = line.lines().next().unwrap_or_default();
    let status = line
        .strip_prefix("HTTP/1.")
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|s| s.parse::<u16>().ok());
    match status {
        Some(200..=299) => {}
        Some(407) => {
            return Err(Error::new(
                ErrorCode::AuthFailed,
                "the proxy asks for a user and password, or refused them",
            ));
        }
        Some(status) => {
            return Err(Error::new(
                ErrorCode::Network,
                format!("the proxy refused the connection: HTTP {status}"),
            ));
        }
        None => {
            return Err(Error::new(
                ErrorCode::Network,
                "invalid answer from the proxy",
            ));
        }
    }
    Ok(with_prefix(head.split_off(end), stream))
}

/// Gives back what was read past the end of a message.
fn with_prefix(prefix: Vec<u8>, stream: BoxStream) -> BoxStream {
    if prefix.is_empty() {
        return stream;
    }
    let (read, write) = tokio::io::split(stream);
    Box::new(tokio::io::join(
        std::io::Cursor::new(prefix).chain(read),
        write,
    ))
}

/// The name goes to the proxy, which may be the only one able to resolve it.
async fn socks5(
    mut stream: BoxStream,
    proxy: &ProxyServer,
    host: &str,
    port: u16,
) -> Result<BoxStream> {
    let network = |message: &str| Error::new(ErrorCode::Network, message);
    let methods: &[u8] = if proxy.user.is_some() {
        &[5, 2, 0, 2]
    } else {
        &[5, 1, 0]
    };
    stream.write_all(methods).await?;
    let mut answer = [0u8; 2];
    stream.read_exact(&mut answer).await?;
    match (answer, &proxy.user) {
        ([5, 0], _) => {}
        ([5, 2], Some((user, password))) => {
            let password = password.expose();
            let size = |text: &str| {
                u8::try_from(text.len())
                    .map_err(|_| Error::invalid("the user or password of the proxy is too long"))
            };
            let mut message = zeroize::Zeroizing::new(vec![1, size(user)?]);
            message.extend(user.as_bytes());
            message.push(size(password)?);
            message.extend(password.as_bytes());
            stream.write_all(&message).await?;
            stream.read_exact(&mut answer).await?;
            if answer[1] != 0 {
                return Err(Error::new(
                    ErrorCode::AuthFailed,
                    "the proxy refused the user and password",
                ));
            }
        }
        ([5, _], _) => {
            return Err(Error::new(
                ErrorCode::AuthFailed,
                "the proxy asks for a user and password",
            ));
        }
        _ => return Err(network("invalid answer from the proxy")),
    }
    let mut message = vec![5, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            message.push(1);
            message.extend(ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            message.push(4);
            message.extend(ip.octets());
        }
        Err(_) => {
            let size =
                u8::try_from(host.len()).map_err(|_| Error::invalid("host name too long"))?;
            message.extend([3, size]);
            message.extend(host.as_bytes());
        }
    }
    message.extend(port.to_be_bytes());
    stream.write_all(&message).await?;
    let mut head = [0u8; 4];
    stream.read_exact(&mut head).await?;
    if head[0] != 5 {
        return Err(network("invalid answer from the proxy"));
    }
    if head[1] != 0 {
        let reason = match head[1] {
            2 => "not allowed by its rules",
            3 => "network unreachable",
            4 => "host unreachable",
            5 => "connection refused",
            6 => "timed out",
            _ => "general failure",
        };
        return Err(network(&format!(
            "the proxy could not reach {}: {reason}",
            address(host, port)
        )));
    }
    let bound = match head[3] {
        1 => 4,
        4 => 16,
        3 => stream.read_u8().await?.into(),
        _ => return Err(network("invalid answer from the proxy")),
    };
    let mut rest = vec![0u8; bound + 2];
    stream.read_exact(&mut rest).await?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_proxy_addresses() {
        let proxy = ProxyServer::parse("socks5://me:p%40ss@10.0.0.1").unwrap();
        assert_eq!((proxy.kind, proxy.port), (ProxyKind::Socks5, 1080));
        assert_eq!(proxy.password().unwrap().expose(), "p@ss");
        assert!(!format!("{proxy:?}").contains("p@ss"));
        let proxy = ProxyServer::parse("proxy.local:3128").unwrap();
        assert_eq!((proxy.kind, proxy.port), (ProxyKind::Http, 3128));
        assert_eq!(ProxyServer::parse("https://p:80").unwrap().port, 80);
        assert_eq!(ProxyServer::parse("https://p").unwrap().port, 443);
        let error = ProxyServer::parse("ftp://me:secret@p").unwrap_err();
        assert!(!format!("{error:?}").contains("secret"));
    }

    #[test]
    fn system_proxy_respects_exceptions() {
        let matcher = Matcher::builder()
            .all("http://me:pw@proxy:3128")
            .no("internal.example")
            .build();
        let target = |url| Target::parse(url, true, None).unwrap();
        let found = system_proxy(&matcher, &target("https://api.example"))
            .unwrap()
            .unwrap();
        assert_eq!((found.host.as_str(), found.port), ("proxy", 3128));
        assert_eq!(found.password().unwrap().expose(), "pw");
        assert!(
            system_proxy(&matcher, &target("wss://a.internal.example"))
                .unwrap()
                .is_none()
        );
        let local = proxy_for(&Options::default(), &target("http://localhost:1/")).unwrap();
        assert!(local.is_none());
    }

    #[test]
    fn families_alternate() {
        let list = ["[::1]:1", "[::2]:1", "1.1.1.1:1", "[::3]:1"].map(|a| a.parse().unwrap());
        let order: Vec<String> = interleave(list.to_vec())
            .iter()
            .map(|a| a.to_string())
            .collect();
        assert_eq!(order, ["[::1]:1", "1.1.1.1:1", "[::2]:1", "[::3]:1"]);
    }
}
