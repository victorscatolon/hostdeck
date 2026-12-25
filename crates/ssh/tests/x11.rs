//! X11 forwarding against the real OpenSSH and X clients of `docker/compose.yml`, with a fake X server.
// The helper functions stay outside `#[test]`, where clippy does not apply the exception for tests.
#![allow(clippy::unwrap_used, clippy::panic)]
mod common;
use common::*;
use hostdeck_ssh::*;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const REAL: [u8; 16] = *b"the real cookie!";

/// A display on this computer, with the authority file that has its cookie.
struct FakeDisplay {
    listener: TcpListener,
    server: X11Server,
    _dir: tempfile::TempDir,
}

impl FakeDisplay {
    async fn new() -> Self {
        let (listener, number) = loop {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            if let Some(n) = listener.local_addr().unwrap().port().checked_sub(6000) {
                break (listener, n);
            }
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("authority");
        let mut entry = 256u16.to_be_bytes().to_vec();
        for part in [
            &b"computer"[..],
            number.to_string().as_bytes(),
            b"MIT-MAGIC-COOKIE-1",
            &REAL,
        ] {
            entry.extend((part.len() as u16).to_be_bytes());
            entry.extend(part);
        }
        std::fs::write(&path, entry).unwrap();
        Self {
            listener,
            server: X11Server::new(&format!("localhost:{number}"), Some(path)),
            _dir: dir,
        }
    }

    async fn terminal(&self, c: &SshConnection) -> (TerminalSession, TerminalReceiver) {
        let options = TerminalOptions {
            x11: Some(self.server.clone()),
            ..Default::default()
        };
        c.open_terminal(options).await.unwrap()
    }

    /// Accepts a client, checks its cookie and answers that it may go on.
    async fn accept(&self) -> TcpStream {
        let (mut client, _) = within(20, "X client", self.listener.accept())
            .await
            .unwrap();
        let mut setup = [0; 48];
        client.read_exact(&mut setup).await.unwrap();
        assert_eq!(setup[..4], [b'l', 0, 11, 0]);
        assert_eq!(&setup[12..30], b"MIT-MAGIC-COOKIE-1");
        assert_eq!(setup[32..], REAL);
        client.write_all(&accepted()).await.unwrap();
        client
    }
}

/// Successful setup: one screen of 800x600 with one visual of 24 bits.
fn accepted() -> Vec<u8> {
    let mut body = Vec::new();
    let u16s = |out: &mut Vec<u8>, values: &[u16]| {
        values.iter().for_each(|v| out.extend(v.to_le_bytes()));
    };
    let u32s = |out: &mut Vec<u8>, values: &[u32]| {
        values.iter().for_each(|v| out.extend(v.to_le_bytes()));
    };
    u32s(&mut body, &[1, 0x20_0000, 0x1f_ffff, 0]);
    u16s(&mut body, &[4, 0xffff]);
    body.extend([1, 1, 0, 0, 32, 32, 8, 255, 0, 0, 0, 0]);
    body.extend(b"fake");
    body.extend([24, 32, 32, 0, 0, 0, 0, 0]);
    u32s(&mut body, &[0x100, 0x101, 0xff_ffff, 0, 0]);
    u16s(&mut body, &[800, 600, 200, 150, 1, 1]);
    u32s(&mut body, &[0x21]);
    body.extend([0, 0, 24, 1]);
    body.extend([24, 0]);
    u16s(&mut body, &[1]);
    u32s(&mut body, &[0]);
    u32s(&mut body, &[0x21]);
    body.extend([4, 8]);
    u16s(&mut body, &[256]);
    u32s(&mut body, &[0xff_0000, 0xff00, 0xff, 0]);

    let mut out = vec![1, 0];
    u16s(&mut out, &[11, 0, (body.len() / 4) as u16]);
    out.extend(body);
    out
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn real_client_gets_the_real_cookie_and_goes_on() {
    let display = FakeDisplay::new().await;
    let (m, _) = manager();
    let c = connect(&m, target(PORT, password())).await.unwrap();
    let (s, mut rx) = display.terminal(&c).await;
    s.write(b"xauth list | sed 's/^/have /'; xeyes; echo do''ne\r")
        .await
        .unwrap();
    let mut client = display.accept().await;
    // It liked the answer: the first request is QueryExtension.
    let mut request = [0; 4];
    within(10, "X request", client.read_exact(&mut request))
        .await
        .unwrap();
    assert_eq!(request[0], 98);
    // The server only ever saw another cookie.
    drop(client);
    let output = read_until(&s, &mut rx, "done").await;
    let real: String = REAL.iter().map(|b| format!("{b:02x}")).collect();
    assert!(output.contains("have "), "{output}");
    assert!(output.contains("MIT-MAGIC-COOKIE-1"), "{output}");
    assert!(!output.contains(&real), "{output}");
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn wrong_cookie_is_refused() {
    let display = FakeDisplay::new().await;
    let (m, _) = manager();
    let c = connect(&m, target(PORT, password())).await.unwrap();
    let (s, mut rx) = display.terminal(&c).await;
    s.write(b"xauth add $DISPLAY . 00112233445566778899aabbccddeeff; xdpyinfo; echo code=$?\r")
        .await
        .unwrap();
    read_until(&s, &mut rx, "code=1").await;
    s.write(b"xauth remove $DISPLAY; xdpyinfo; echo again=$?\r")
        .await
        .unwrap();
    read_until(&s, &mut rx, "again=1").await;
    let reached = tokio::time::timeout(Duration::from_millis(300), display.listener.accept()).await;
    assert!(reached.is_err(), "it reached the display");
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn works_after_reconnecting_and_ends_with_the_terminal() {
    let display = FakeDisplay::new().await;
    let proxy = Proxy::new(PORT).await;
    let (m, _) = manager();
    let c = connect(&m, target(proxy.port, password())).await.unwrap();
    let (s, mut rx) = display.terminal(&c).await;
    s.write(b"echo fir''st\r").await.unwrap();
    read_until(&s, &mut rx, "first").await;
    proxy.cut();
    // The terminal refuses typing until the new shell is there.
    within(20, "terminal reopened", async {
        loop {
            tokio::select! {
                Some(TerminalOutput::Data(d)) = rx.recv() => s.ack(d.len()),
                () = tokio::time::sleep(Duration::from_millis(50)) => {}
            }
            if c.info().state == hostdeck_core::ssh::ConnectionState::Connected
                && s.write(b"xeyes\r").await.is_ok()
            {
                break;
            }
        }
    })
    .await;
    let mut client = display.accept().await;
    s.close();
    let mut rest = Vec::new();
    within(10, "window closed", client.read_to_end(&mut rest))
        .await
        .ok();
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn refusal_is_a_notice() {
    let (m, _) = manager();
    let c = connect(&m, target(PORT, password())).await.unwrap();
    // A display that cannot be read stands for a computer without an X server.
    let options = TerminalOptions {
        x11: Some(X11Server::new("nowhere", None)),
        ..Default::default()
    };
    let (s, mut rx) = c.open_terminal(options).await.unwrap();
    read_until(&s, &mut rx, "no X server found").await;
    s.write(b"echo \"<$DISPLAY>\"\r").await.unwrap();
    read_until(&s, &mut rx, "<>").await;
}
