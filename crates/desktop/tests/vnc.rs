//! Against the TigerVNC of docker/compose.yml.
// The helper functions stay outside `#[test]`, where clippy does not apply the exception for tests.
#![allow(clippy::unwrap_used, clippy::panic)]
use async_trait::async_trait;
use hostdeck_core::desktop::{DesktopEvent, DesktopInput};
use hostdeck_core::model::DesktopProtocol;
use hostdeck_core::ssh::{AuthPrompt, HostKeyDecision, HostKeyInfo, SshDelegate};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_desktop::{DesktopOutput, DesktopReceiver, DesktopSession, DesktopTarget, open};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

/// All the tests share one screen.
static SCREEN: Mutex<()> = Mutex::const_new(());
const BLUE: [u8; 4] = [0x20, 0x60, 0xc0, 255];

/// Types `deck-test` when asked.
struct User;

#[async_trait]
impl SshDelegate for User {
    async fn known_keys(&self, _: &str, _: u16) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
    async fn confirm_new_key(&self, _: HostKeyInfo) -> Result<HostKeyDecision> {
        Err(Error::cancelled())
    }
    async fn remember_key(&self, _: HostKeyInfo) -> Result<()> {
        Ok(())
    }
    async fn answer_prompts(&self, prompt: AuthPrompt) -> Result<Vec<Secret>> {
        assert_eq!(prompt.prompts.len(), 1);
        Ok(vec![Secret::new("deck-test")])
    }
}

async fn connect(password: Option<&str>) -> Result<(DesktopSession, DesktopReceiver)> {
    let stream = TcpStream::connect(("127.0.0.1", 45900)).await.unwrap();
    let target = DesktopTarget {
        protocol: DesktopProtocol::Vnc,
        address: "127.0.0.1".into(),
        port: 45900,
        known_as: "127.0.0.1".into(),
        tunnelled: false,
        username: String::new(),
        domain: String::new(),
        password: password.map(Secret::new),
        view_only: false,
        clipboard: true,
        audio: false,
        width: 800,
        height: 600,
    };
    let cancel = CancellationToken::new();
    open(Box::new(stream), target, Arc::new(User), &cancel).await
}

/// What the UI would be showing.
struct View {
    session: DesktopSession,
    rx: DesktopReceiver,
    size: (usize, usize),
    pixels: Vec<u8>,
    copied: Vec<String>,
    cursor: bool,
}

impl View {
    async fn new() -> Self {
        let (session, mut rx) = connect(Some("deck-test")).await.unwrap();
        let first = rx.recv().await;
        let Some(DesktopOutput::Event(DesktopEvent::Connected {
            width,
            height,
            name,
            insecure,
            can_resize,
        })) = first
        else {
            panic!("began with {first:?}");
        };
        assert!(name.contains("hostdeck"), "{name}");
        assert!(insecure && can_resize);
        let mut view = Self {
            session,
            rx,
            size: (0, 0),
            pixels: Vec::new(),
            copied: Vec::new(),
            cursor: false,
        };
        let size = (usize::from(width), usize::from(height));
        view.until("the first picture", |v| {
            v.size == size && v.pixel(5, 5) == BLUE
        })
        .await;
        view
    }

    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let at = (y * self.size.0 + x) * 4;
        self.pixels[at..at + 4].try_into().unwrap()
    }

    fn message(&mut self, b: &[u8]) {
        if b[0] == 3 {
            self.cursor = true;
            return;
        }
        assert_eq!(b[0], 1);
        let plain;
        let b = if b[1] == 1 {
            let size = u32::from_le_bytes(b[8..12].try_into().unwrap());
            let rects = lz4_flex::block::decompress(&b[12..], size as usize).unwrap();
            plain = [&b[..8], &rects].concat();
            &plain[..]
        } else {
            b
        };
        let n = |at: usize| usize::from(u16::from_le_bytes([b[at], b[at + 1]]));
        if self.size != (n(4), n(6)) {
            self.size = (n(4), n(6));
            self.pixels = vec![0; self.size.0 * self.size.1 * 4];
        }
        let mut at = 8;
        for _ in 0..n(2) {
            let (x, y, width, height) = (n(at), n(at + 2), n(at + 4), n(at + 6));
            at += 8;
            for row in y..y + height {
                let start = (row * self.size.0 + x) * 4;
                let line = b[at..at + width * 3].as_chunks::<3>().0;
                let target = self.pixels[start..].as_chunks_mut::<4>().0;
                for (to, p) in target.iter_mut().zip(line) {
                    *to = [p[0], p[1], p[2], 255];
                }
                at += width * 3;
            }
        }
        assert_eq!(at, b.len());
        self.session.ack();
    }

    async fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let work = async {
            while !done(self) {
                match self.rx.recv().await {
                    Some(DesktopOutput::Bytes(b)) => self.message(&b),
                    Some(DesktopOutput::Event(DesktopEvent::Clipboard { text })) => {
                        self.copied.push(text);
                    }
                    other => panic!("waiting for {what}: {other:?}"),
                }
            }
        };
        let limit = Duration::from_secs(10);
        if tokio::time::timeout(limit, work).await.is_err() {
            panic!("no sign of {what}; copied: {:?}", self.copied);
        }
    }

    async fn input(&self, events: Vec<DesktopInput>) {
        self.session.input(events).await.unwrap();
    }

    async fn typed(&self, text: &str) {
        for c in text.chars() {
            let name = match c {
                '\n' => "Enter".to_owned(),
                c => c.to_string(),
            };
            self.input(vec![key(&name, true), key(&name, false)]).await;
        }
    }

    /// On a letter of the first line of the terminal.
    async fn click(&self, column: u16, button: u8, times: usize) {
        let (x, y) = (53 + column * 6 + 3, 59);
        for _ in 0..times {
            for buttons in [0, button, 0] {
                self.input(vec![DesktopInput::Pointer { x, y, buttons }])
                    .await;
            }
        }
    }

    /// Leaves only the prompt, on the first line.
    async fn clear(&mut self) {
        self.click(0, 0, 1).await;
        self.input(vec![
            key("Control", true),
            key("c", true),
            key("c", false),
            key("Control", false),
        ])
        .await;
        self.typed("clear\n").await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    /// Selects the word after the prompt, which copies it.
    async fn copy(&mut self, word: &str) {
        self.click(3, 1, 2).await;
        self.until(word, |v| v.copied.iter().any(|c| c == word))
            .await;
    }
}

fn key(name: &str, down: bool) -> DesktopInput {
    DesktopInput::Key {
        code: String::new(),
        key: name.into(),
        down,
    }
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn a_wrong_password_is_refused_and_a_missing_one_is_asked() {
    let e = connect(Some("wrong")).await.err().unwrap();
    assert_eq!(e.code, ErrorCode::AuthFailed, "{e}");
    connect(None).await.unwrap();
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn shows_the_screen_and_what_is_typed() {
    let _one = SCREEN.lock().await;
    let mut v = View::new().await;
    v.clear().await;
    v.until("the terminal", |v| v.pixel(300, 200) == [255; 4])
        .await;
    v.until("the cursor", |v| v.cursor).await;
    // After the prompt and the block that marks the position.
    let ink = |v: &View| {
        (53..66)
            .flat_map(|y| (77..200).map(move |x| (x, y)))
            .filter(|(x, y)| v.pixel(*x, *y) != [255; 4])
            .count()
    };
    v.until("an empty line", |v| ink(v) == 0).await;
    v.typed("Olá_mundo").await;
    v.until("the text", |v| ink(v) > 50).await;
    v.copy("Olá_mundo").await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn the_clipboard_goes_both_ways() {
    let _one = SCREEN.lock().await;
    let mut v = View::new().await;
    v.clear().await;
    v.session.set_clipboard("ação".into()).await.unwrap();
    v.click(3, 4, 1).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    v.copy("ação").await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn changes_the_size() {
    let _one = SCREEN.lock().await;
    let mut v = View::new().await;
    for (width, height) in [(1024, 700), (800, 600)] {
        v.session.resize(width, height).await.unwrap();
        let (width, height) = (usize::from(width), usize::from(height));
        v.until("the new size", |v| {
            v.size == (width, height) && v.pixel(width - 1, height - 1) == BLUE
        })
        .await;
    }
}
