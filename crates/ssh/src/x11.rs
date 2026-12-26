//! X11 forwarding: windows of programs of the server on the X server of this computer.
//!
//! The server never learns the cookie of the local display. It gets a random one per terminal, checked
//! and swapped on each connection.
use crate::session::{dial, lock};
use crate::stream::Guarded;
use portopus_core::ssh::{BoxStream, X11Status};
use portopus_core::{Error, ErrorCode, Result};
use russh::Channel;
use russh::client::{ChannelOpenHandle, Msg};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use subtle::{Choice, ConstantTimeEq};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, copy_bidirectional};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

pub(crate) const PROTOCOL: &str = "MIT-MAGIC-COOKIE-1";
const COOKIE_LEN: usize = 16;
type Cookie = [u8; COOKIE_LEN];

/// The setup message with our protocol: header, name padded to 4 bytes and cookie.
const HEADER_LEN: usize = 12;
const NAME_LEN: usize = 20;

const SETUP_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const STATUS_TIMEOUT: Duration = Duration::from_secs(1);
/// Windows open at the same time per SSH connection. X servers stop at 256 clients, and a hostile
/// server must not take them all.
const MAX_CLIENTS: usize = 128;
const MAX_AUTHORITY: u64 = 1024 * 1024;

fn refused(why: &str) -> Error {
    Error::new(ErrorCode::PermissionDenied, format!("X11: {why}"))
}

// ---------------------------------------------------------------- local display

#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    Socket(PathBuf),
    Tcp { host: String, port: u16 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Display {
    place: Place,
    /// As written in the authority file.
    number: String,
    screen: u32,
}

impl Display {
    /// Reads `[host]:number[.screen]` or the path of the socket of XQuartz.
    fn parse(text: &str, sockets: bool) -> Option<Self> {
        let (host, rest) = text.rsplit_once(':')?;
        let (number, screen) = rest.split_once('.').unwrap_or((rest, "0"));
        let index: u16 = number.parse().ok()?;
        let screen = screen.parse().ok()?;
        let place = if host.starts_with('/') {
            Place::Socket(format!("{host}:{number}").into())
        } else if sockets && (host.is_empty() || host == "unix" || host.starts_with("unix/")) {
            Place::Socket(format!("/tmp/.X11-unix/X{index}").into())
        } else {
            let host = host.strip_prefix("tcp/").unwrap_or(host);
            Place::Tcp {
                host: match host {
                    "" | "unix" | "localhost" => "127.0.0.1".into(),
                    host => host.into(),
                },
                port: index.checked_add(6000)?,
            }
        };
        Some(Self {
            place,
            number: index.to_string(),
            screen,
        })
    }

    /// Connects and tells the address, when it is not on this computer.
    async fn connect(&self) -> Result<(BoxStream, Option<IpAddr>)> {
        match &self.place {
            Place::Tcp { host, port } => {
                let stream = dial(host, *port, CONNECT_TIMEOUT).await?;
                let peer = stream.peer_addr()?.ip();
                Ok((Box::new(stream), (!peer.is_loopback()).then_some(peer)))
            }
            #[cfg(unix)]
            Place::Socket(path) => {
                let stream = tokio::net::UnixStream::connect(path).await?;
                Ok((Box::new(stream), None))
            }
            #[cfg(not(unix))]
            Place::Socket(_) => Err(Error::new(
                ErrorCode::Unsupported,
                "this system has no local sockets for X11",
            )),
        }
    }
}

/// X server of this computer, where the windows open.
#[derive(Debug, Clone)]
pub struct X11Server {
    label: Option<String>,
    display: Option<Display>,
    authority: Option<PathBuf>,
}

impl X11Server {
    /// `display` in the format of `DISPLAY`; `authority` is the file with its cookies.
    pub fn new(display: &str, authority: Option<PathBuf>) -> Self {
        Self {
            label: Some(display.to_owned()),
            display: Display::parse(display, cfg!(unix)),
            authority,
        }
    }

    /// The one of this session, from `DISPLAY`. On Windows, where nothing sets it, the address where
    /// VcXsrv and X410 listen.
    pub fn local() -> Self {
        let env = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
        let authority = env("XAUTHORITY")
            .map(PathBuf::from)
            .or_else(|| Some(std::env::home_dir()?.join(".Xauthority")));
        match env("DISPLAY").or_else(|| cfg!(windows).then(|| "localhost:0".into())) {
            Some(display) => Self::new(&display, authority),
            None => Self {
                label: None,
                display: None,
                authority,
            },
        }
    }

    /// Screen to announce to the server; `None` when there is no usable display.
    pub(crate) fn screen(&self) -> Option<u32> {
        self.display.as_ref().map(|d| d.screen)
    }

    async fn cookie(&self, display: &Display, peer: Option<IpAddr>) -> Option<Cookie> {
        let file = tokio::fs::File::open(self.authority.as_ref()?).await.ok()?;
        let mut bytes = Vec::new();
        file.take(MAX_AUTHORITY)
            .read_to_end(&mut bytes)
            .await
            .ok()?;
        let name = tokio::fs::read("/proc/sys/kernel/hostname").await;
        find_cookie(
            &bytes,
            name.unwrap_or_default().trim_ascii(),
            peer,
            &display.number,
        )
    }

    /// Connects and introduces the client with the real cookie, if there is one.
    async fn open(&self, setup: &Setup) -> Result<BoxStream> {
        let display = self
            .display
            .as_ref()
            .ok_or_else(|| Error::not_found("X display"))?;
        let (mut stream, peer) = display.connect().await?;
        let cookie = self.cookie(display, peer).await;
        stream.write_all(&setup.encode(cookie.as_ref())).await?;
        stream.flush().await?;
        Ok(stream)
    }

    /// Whether the server accepts connections from this app.
    pub async fn status(&self) -> X11Status {
        let on_demand = match self.display.as_ref().map(|d| &d.place) {
            // launchd starts XQuartz on the first connection: asking would open it.
            Some(Place::Socket(path)) if is_launchd(path) => Some(path.exists()),
            _ => None,
        };
        let available = match on_demand {
            Some(exists) => exists,
            None => {
                let probe = async {
                    let mut stream = self.open(&Setup::probe()).await?;
                    Ok::<_, Error>(stream.read_u8().await? == 1)
                };
                matches!(
                    tokio::time::timeout(STATUS_TIMEOUT, probe).await,
                    Ok(Ok(true))
                )
            }
        };
        X11Status {
            available,
            display: self.label.clone(),
        }
    }
}

fn is_launchd(path: &Path) -> bool {
    path.to_string_lossy().contains("com.apple.launchd")
}

/// Looks in an Xauthority file for the cookie of display `number`, on this computer or at `peer`.
fn find_cookie(
    mut file: &[u8],
    hostname: &[u8],
    peer: Option<IpAddr>,
    number: &str,
) -> Option<Cookie> {
    const LOCAL: u16 = 256;
    const WILD: u16 = 65535;
    fn field<'a>(file: &mut &'a [u8]) -> Option<&'a [u8]> {
        let len = u16::from_be_bytes(*file.split_off(..2)?.as_array()?);
        file.split_off(..len.into())
    }
    let mut best: Option<(u8, Cookie)> = None;
    while let Some(family) = file.split_off(..2).and_then(|f| f.as_array()) {
        // A truncated entry ends the file, without losing the previous ones.
        let (Some(address), Some(display), Some(name), Some(data)) = (
            field(&mut file),
            field(&mut file),
            field(&mut file),
            field(&mut file),
        ) else {
            break;
        };
        if name != PROTOCOL.as_bytes() || !(display.is_empty() || display == number.as_bytes()) {
            continue;
        }
        let rank = match (u16::from_be_bytes(*family), peer) {
            (LOCAL, None) if address == hostname => 3,
            (0, Some(IpAddr::V4(ip))) if address == ip.octets() => 3,
            (6, Some(IpAddr::V6(ip))) if address == ip.octets() => 3,
            (WILD, _) => 2,
            // The name of the computer may have changed since the login. Never for another computer,
            // which would receive a cookie that is not its own.
            (LOCAL, None) => 1,
            _ => continue,
        };
        if let Ok(cookie) = data.try_into()
            && best.is_none_or(|(r, _)| rank > r)
        {
            best = Some((rank, cookie));
        }
    }
    best.map(|(_, cookie)| cookie)
}

// ---------------------------------------------------------------- setup message

/// First message of an X11 client.
struct Setup {
    big_endian: bool,
    /// Major and minor, in the byte order of the client.
    version: [u8; 4],
    cookie: Cookie,
}

impl Setup {
    fn probe() -> Self {
        Self {
            big_endian: false,
            version: [11, 0, 0, 0],
            cookie: Cookie::default(),
        }
    }

    /// Reads exactly the message. Anything but the expected protocol is refused by the header, so
    /// the sizes sent by the server never decide how much is read.
    async fn read(stream: &mut (impl AsyncRead + Unpin)) -> Result<Self> {
        let mut head = [0; HEADER_LEN];
        stream.read_exact(&mut head).await?;
        let [order, _, v0, v1, v2, v3, n0, n1, d0, d1, _, _] = head;
        let big_endian = match order {
            b'B' => true,
            b'l' => false,
            _ => return Err(refused("invalid setup message")),
        };
        let len = |bytes| {
            usize::from(if big_endian {
                u16::from_be_bytes(bytes)
            } else {
                u16::from_le_bytes(bytes)
            })
        };
        if len([n0, n1]) != PROTOCOL.len() || len([d0, d1]) != COOKIE_LEN {
            return Err(refused("the program did not send the cookie"));
        }
        let mut name = [0; NAME_LEN];
        stream.read_exact(&mut name).await?;
        let mut cookie = Cookie::default();
        stream.read_exact(&mut cookie).await?;
        if !name.starts_with(PROTOCOL.as_bytes()) {
            return Err(refused("unknown authentication protocol"));
        }
        Ok(Self {
            big_endian,
            version: [v0, v1, v2, v3],
            cookie,
        })
    }

    fn encode(&self, cookie: Option<&Cookie>) -> Vec<u8> {
        let len = |n: usize| {
            // Both lengths are small constants.
            let n = n as u16;
            if self.big_endian {
                n.to_be_bytes()
            } else {
                n.to_le_bytes()
            }
        };
        let (name, data) = match cookie {
            Some(cookie) => (PROTOCOL.as_bytes(), &cookie[..]),
            None => (&[][..], &[][..]),
        };
        let mut out = vec![if self.big_endian { b'B' } else { b'l' }, 0];
        out.extend(self.version);
        out.extend(len(name.len()));
        out.extend(len(data.len()));
        out.extend([0, 0]);
        out.extend(name);
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend(data);
        out
    }
}

// ---------------------------------------------------------------- access of a session

struct Grant {
    cookie: Cookie,
    server: X11Server,
    revoked: CancellationToken,
}

/// Terminals of an SSH session that may open windows here. Empty for a session that never asked.
#[derive(Clone)]
pub(crate) struct X11Clients {
    grants: Arc<Mutex<Vec<Arc<Grant>>>>,
    slots: Arc<Semaphore>,
    /// End of the SSH session.
    closed: CancellationToken,
}

/// Permission of one terminal. Dropping it invalidates the cookie and closes its windows.
pub(crate) struct X11Access {
    clients: X11Clients,
    grant: Arc<Grant>,
}

impl X11Access {
    /// The fake cookie, as the SSH request carries it.
    pub fn cookie(&self) -> String {
        self.grant
            .cookie
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

impl Drop for X11Access {
    fn drop(&mut self) {
        lock(&self.clients.grants).retain(|g| !Arc::ptr_eq(g, &self.grant));
        self.grant.revoked.cancel();
    }
}

impl X11Clients {
    pub fn new(closed: CancellationToken) -> Self {
        Self {
            grants: Arc::default(),
            slots: Arc::new(Semaphore::new(MAX_CLIENTS)),
            closed,
        }
    }

    pub fn allow(&self, server: X11Server) -> Result<X11Access> {
        let mut cookie = Cookie::default();
        getrandom::fill(&mut cookie)
            .map_err(|_| Error::internal("system random source unavailable"))?;
        let grant = Arc::new(Grant {
            cookie,
            server,
            revoked: CancellationToken::new(),
        });
        lock(&self.grants).push(grant.clone());
        Ok(X11Access {
            clients: self.clone(),
            grant,
        })
    }

    /// Place for one more window; `None` refuses the channel.
    pub fn admit(&self) -> Option<OwnedSemaphorePermit> {
        if lock(&self.grants).is_empty() {
            return None;
        }
        self.slots.clone().try_acquire_owned().ok()
    }

    /// Goes through every cookie, so that the time does not tell which one was close.
    fn find(&self, cookie: &Cookie) -> Option<Arc<Grant>> {
        let mut found = None;
        for grant in lock(&self.grants).iter() {
            let equal: Choice = grant.cookie.ct_eq(cookie);
            if equal.into() {
                found = Some(grant.clone());
            }
        }
        found
    }

    /// Serves a channel until either side closes it.
    pub async fn serve(
        self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _slot: OwnedSemaphorePermit,
    ) {
        reply.accept().await;
        let remote = Guarded::channel(channel.into_stream(), self.closed.clone());
        if let Err(e) = self.relay(remote).await {
            tracing::warn!("X11 connection refused: {e}");
        }
    }

    async fn relay(&self, mut remote: impl AsyncRead + AsyncWrite + Unpin) -> Result<()> {
        let setup = tokio::time::timeout(SETUP_TIMEOUT, Setup::read(&mut remote))
            .await
            .map_err(|_| crate::error::timeout("X11 setup"))??;
        let grant = self
            .find(&setup.cookie)
            .ok_or_else(|| refused("wrong cookie"))?;
        let work = async {
            let mut local = grant.server.open(&setup).await?;
            // A side that cuts the connection is the normal end of a window.
            let _ = copy_bidirectional(&mut local, &mut remote).await;
            Ok(())
        };
        tokio::select! {
            r = work => r,
            () = grant.revoked.cancelled() => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    fn tcp(host: &str, port: u16) -> Place {
        Place::Tcp {
            host: host.into(),
            port,
        }
    }

    #[test]
    fn displays() {
        let place = |text, sockets| Display::parse(text, sockets).map(|d| (d.place, d.screen));
        let socket = |path: &str| Place::Socket(path.into());
        assert_eq!(place(":0", true), Some((socket("/tmp/.X11-unix/X0"), 0)));
        assert_eq!(
            place("unix:12.3", true),
            Some((socket("/tmp/.X11-unix/X12"), 3))
        );
        assert_eq!(place(":0.0", false), Some((tcp("127.0.0.1", 6000), 0)));
        assert_eq!(
            place("localhost:10.1", true),
            Some((tcp("127.0.0.1", 6010), 1))
        );
        assert_eq!(place("::1:2", true), Some((tcp("::1", 6002), 0)));
        assert_eq!(place("tcp/box:0", true), Some((tcp("box", 6000), 0)));
        let xquartz = "/private/tmp/com.apple.launchd.x.y/org.xquartz:0";
        assert_eq!(place(xquartz, true), Some((socket(xquartz), 0)));
        for bad in ["", "0", ":", ":x", ":0.x", ":60000", ":-1", ":99999"] {
            assert_eq!(place(bad, false), None, "{bad}");
        }
    }

    fn entry(family: u16, address: &[u8], number: &str, name: &str, data: &[u8]) -> Vec<u8> {
        let mut out = family.to_be_bytes().to_vec();
        for part in [address, number.as_bytes(), name.as_bytes(), data] {
            out.extend((part.len() as u16).to_be_bytes());
            out.extend(part);
        }
        out
    }

    #[test]
    fn authority_file() {
        let peer: IpAddr = [10, 0, 0, 1].into();
        let file = [
            entry(256, b"box", "0", "XDM-AUTHORIZATION-1", &[9; 16]),
            entry(256, b"box", "0", PROTOCOL, &[9; 5]),
            entry(256, b"old", "0", PROTOCOL, &[1; 16]),
            entry(256, b"box", "1", PROTOCOL, &[2; 16]),
            entry(256, b"box", "", PROTOCOL, &[3; 16]),
            entry(0, &[10, 0, 0, 1], "0", PROTOCOL, &[4; 16]),
        ]
        .concat();
        let find = |file: &[u8], host: &[u8], peer, n| find_cookie(file, host, peer, n);
        assert_eq!(find(&file, b"box", None, "0"), Some([3; 16]));
        assert_eq!(find(&file, b"box", None, "1"), Some([2; 16]));
        assert_eq!(find(&file, b"new", None, "0"), Some([1; 16]));
        assert_eq!(find(&file, b"box", Some(peer), "0"), Some([4; 16]));
        // The cookies of this computer never go to another one.
        assert_eq!(find(&file, b"box", Some([10, 0, 0, 2].into()), "0"), None);
        let wild = entry(65535, b"", "0", PROTOCOL, &[5; 16]);
        assert_eq!(
            find(&wild, b"box", Some([10, 0, 0, 2].into()), "0"),
            Some([5; 16])
        );
        // Any cut of the file is only a shorter file.
        for n in 0..file.len() {
            find(&file[..n], b"box", None, "0");
        }
        assert_eq!(find(&[0xff; 64], b"box", None, "0"), None);
    }

    fn message(big: bool, cookie: &Cookie) -> Vec<u8> {
        Setup {
            big_endian: big,
            version: if big { [0, 11, 0, 0] } else { [11, 0, 0, 0] },
            cookie: *cookie,
        }
        .encode(Some(cookie))
    }

    #[tokio::test]
    async fn setup_in_both_byte_orders() {
        for (big, first, lengths) in [
            (true, b'B', [0, 18, 0, 16, 0, 0]),
            (false, b'l', [18, 0, 16, 0, 0, 0]),
        ] {
            let mut bytes = message(big, &[7; 16]);
            assert_eq!(bytes.len(), 48);
            assert_eq!((bytes[0], &bytes[6..12]), (first, &lengths[..]));
            bytes.extend(b"next request");
            let mut rest = &bytes[..];
            let setup = Setup::read(&mut rest).await.unwrap();
            assert_eq!(rest, b"next request");
            assert_eq!(setup.cookie, [7; 16]);
            let anonymous = setup.encode(None);
            assert_eq!(anonymous.len(), 12);
            assert_eq!(anonymous[..6], bytes[..6]);
            assert_eq!(anonymous[6..], [0; 6]);
        }
    }

    #[tokio::test]
    async fn hostile_setup_is_refused_by_the_header() {
        let good = message(true, &[7; 16]);
        let with = |at: usize, value: u8| {
            let mut bytes = good.clone();
            bytes[at] = value;
            // Endless, so that reading by the announced size would not end with an error.
            bytes.resize(200_000, 0);
            bytes
        };
        for bytes in [with(0, b'x'), with(6, 0xff), with(8, 0xff), with(12, b'm')] {
            let mut rest = &bytes[..];
            let e = Setup::read(&mut rest).await.err().unwrap();
            assert_eq!(e.code, ErrorCode::PermissionDenied);
            assert!(bytes.len() - rest.len() <= 48);
        }
        assert!(Setup::read(&mut &good[..40]).await.is_err());
    }

    #[tokio::test]
    async fn only_a_live_cookie_reaches_the_display() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut server = X11Server::new("localhost:7", None);
        server.display.as_mut().unwrap().place = tcp("127.0.0.1", port);
        let dir = tempfile::tempdir().unwrap();
        let authority = dir.path().join("auth");
        std::fs::write(&authority, entry(256, b"x", "7", PROTOCOL, &[42; 16])).unwrap();
        server.authority = Some(authority);

        let clients = X11Clients::new(CancellationToken::new());
        assert!(clients.admit().is_none());
        let access = clients.allow(server.clone()).unwrap();
        let other = clients.allow(server).unwrap();
        assert!(clients.admit().is_some());
        assert_ne!(access.cookie(), other.cookie());
        assert_eq!(access.cookie().len(), 32);
        let cookie = access.grant.cookie;

        let start = |cookie: Cookie| {
            let (mut client, remote) = tokio::io::duplex(1024);
            let clients = clients.clone();
            let task = tokio::spawn(async move { clients.relay(remote).await });
            async move {
                client.write_all(&message(false, &cookie)).await.unwrap();
                (client, task)
            }
        };
        let (mut client, task) = start(cookie).await;
        let (mut display, _) = listener.accept().await.unwrap();
        let mut got = [0; 48];
        display.read_exact(&mut got).await.unwrap();
        assert_eq!(got[..], message(false, &[42; 16])[..]);
        display.write_all(b"hello").await.unwrap();
        let mut hello = [0; 5];
        client.read_exact(&mut hello).await.unwrap();
        assert_eq!(&hello, b"hello");

        let mut wrong = cookie;
        wrong[15] ^= 1;
        let (_client, refused) = start(wrong).await;
        assert!(refused.await.unwrap().is_err());

        // Closing the terminal closes its windows and forgets the cookie.
        drop(access);
        task.await.unwrap().unwrap();
        let (_client, refused) = start(cookie).await;
        assert!(refused.await.unwrap().is_err());
        assert!(clients.find(&other.grant.cookie).is_some());
    }
}
