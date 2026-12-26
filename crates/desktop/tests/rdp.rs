//! Against a server of IronRDP in this process, which has NLA, clipboard and sound, and against the
//! xrdp of docker/compose.yml.
// The helper functions stay outside `#[test]`, where clippy does not apply the exception for tests.
#![allow(clippy::unwrap_used, clippy::panic)]
use async_trait::async_trait;
use portopus_core::desktop::{DesktopEvent, DesktopInput};
use portopus_core::model::DesktopProtocol;
use portopus_core::ssh::{AuthPrompt, BoxStream, HostKeyDecision, HostKeyInfo, SshDelegate};
use portopus_core::{Error, ErrorCode, Result, Secret};
use portopus_desktop::{DesktopOutput, DesktopReceiver, DesktopSession, DesktopTarget, open};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

mod server;

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const PASSWORD: &str = "deck-test";

/// Answers about certificates and remembers them.
#[derive(Default)]
struct User {
    known: Mutex<Vec<String>>,
    asked: Mutex<Vec<HostKeyInfo>>,
    refuses: bool,
}

#[async_trait]
impl SshDelegate for User {
    async fn known_keys(&self, _: &str, _: u16) -> Result<Vec<String>> {
        Ok(self.known.lock().unwrap().clone())
    }
    async fn confirm_new_key(&self, info: HostKeyInfo) -> Result<HostKeyDecision> {
        self.asked.lock().unwrap().push(info);
        Ok(if self.refuses {
            HostKeyDecision::Reject
        } else {
            HostKeyDecision::Accept
        })
    }
    async fn remember_key(&self, info: HostKeyInfo) -> Result<()> {
        self.known.lock().unwrap().push(info.public_key);
        Ok(())
    }
    async fn answer_prompts(&self, _: AuthPrompt) -> Result<Vec<Secret>> {
        Err(Error::cancelled())
    }
}

fn target() -> DesktopTarget {
    DesktopTarget {
        protocol: DesktopProtocol::Rdp,
        address: "127.0.0.1".into(),
        port: 43389,
        known_as: "servidor/127.0.0.1".into(),
        tunnelled: true,
        username: "deck".into(),
        domain: String::new(),
        password: Some(Secret::new(PASSWORD)),
        view_only: false,
        clipboard: true,
        audio: true,
        width: 800,
        height: 600,
    }
}

async fn connect(
    stream: BoxStream,
    target: DesktopTarget,
    user: &Arc<User>,
) -> Result<(DesktopSession, DesktopReceiver)> {
    let user = user.clone();
    // As the app does, which requires a future that may change threads.
    tokio::spawn(async move { open(stream, target, user, &CancellationToken::new()).await })
        .await
        .unwrap()
}

/// What the UI would be showing.
struct View {
    session: DesktopSession,
    rx: DesktopReceiver,
    size: (usize, usize),
    pixels: Vec<u8>,
    copied: Vec<String>,
    sound: Vec<u8>,
    cursors: usize,
    can_resize: bool,
    end: Option<Option<Error>>,
}

impl View {
    async fn new((session, mut rx): (DesktopSession, DesktopReceiver)) -> Self {
        let first = rx.recv().await;
        let Some(DesktopOutput::Event(DesktopEvent::Connected {
            insecure,
            can_resize,
            ..
        })) = first
        else {
            panic!("began with {first:?}");
        };
        assert!(!insecure);
        Self {
            session,
            rx,
            size: (0, 0),
            pixels: Vec::new(),
            copied: Vec::new(),
            sound: Vec::new(),
            cursors: 0,
            can_resize,
            end: None,
        }
    }

    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let at = (y * self.size.0 + x) * 4;
        match self.pixels.get(at..at + 4) {
            Some(p) => p.try_into().unwrap(),
            None => [0; 4],
        }
    }

    /// xrdp compresses the pictures with some loss.
    fn is(&self, x: usize, y: usize, color: [u8; 4]) -> bool {
        let pixel = self.pixel(x, y);
        pixel.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 8)
    }

    fn message(&mut self, b: &[u8]) {
        match b[0] {
            2 => return self.sound.extend(b),
            3 => {
                self.cursors += 1;
                return;
            }
            _ => assert_eq!(b[0], 1),
        }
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
                    Some(DesktopOutput::Event(DesktopEvent::Disconnected { error })) => {
                        self.end = Some(error);
                    }
                    other => panic!("waiting for {what}: {other:?} after {:?}", self.end),
                }
            }
        };
        let limit = Duration::from_secs(20);
        if tokio::time::timeout(limit, work).await.is_err() {
            panic!(
                "no sign of {what}; size {:?}, corner {:?}, copied {:?}, end {:?}",
                self.size,
                self.pixel(5, 5),
                self.copied,
                self.end
            );
        }
    }

    async fn input(&self, events: Vec<DesktopInput>) {
        self.session.input(events).await.unwrap();
    }

    /// Letters, spaces, dashes and Enter.
    async fn typed(&self, text: &str) {
        for c in text.chars() {
            let code = match c {
                '\n' => "Enter".to_owned(),
                ' ' => "Space".to_owned(),
                '-' => "Minus".to_owned(),
                c => format!("Key{}", c.to_ascii_uppercase()),
            };
            let events = [true, false].map(|down| key(&code, &c.to_string(), down));
            self.input(events.into()).await;
        }
    }
}

fn key(code: &str, key: &str, down: bool) -> DesktopInput {
    DesktopInput::Key {
        code: code.into(),
        key: key.into(),
        down,
    }
}

fn code<T>(result: Result<T>) -> ErrorCode {
    match result {
        Ok(_) => panic!("it connected"),
        Err(e) => e.code,
    }
}

#[tokio::test]
async fn nla_logs_in_and_shows_the_screen() {
    let server = server::start(server::Security::Nla);
    let user = Arc::new(User::default());
    let opened = connect(server.stream, target(), &user).await.unwrap();
    let asked = user.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].address, "servidor/127.0.0.1");
    assert_eq!(asked[0].fingerprint, server.fingerprint);
    let mut view = View::new(opened).await;
    view.until("the picture", |v| {
        v.size == (800, 600) && v.pixel(5, 5) == RED && v.pixel(799, 599) == RED
    })
    .await;
    assert!(view.can_resize);
}

#[tokio::test]
async fn nla_refuses_a_wrong_password() {
    for (username, password) in [("deck", "wrong"), ("nobody", PASSWORD)] {
        let server = server::start(server::Security::Nla);
        let wrong = DesktopTarget {
            username: username.into(),
            password: Some(Secret::new(password)),
            ..target()
        };
        let error = connect(server.stream, wrong, &Arc::default())
            .await
            .err()
            .unwrap();
        assert_eq!(error.code, ErrorCode::AuthFailed);
        println!("{error:?}");
    }
}

#[tokio::test]
async fn nla_without_a_user_name_says_what_is_missing() {
    let server = server::start(server::Security::Nla);
    let anonymous = DesktopTarget {
        username: String::new(),
        ..target()
    };
    let error = connect(server.stream, anonymous, &Arc::default())
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, ErrorCode::AuthFailed);
    assert!(error.message.contains("user name"), "{}", error.message);
}

#[tokio::test]
async fn nothing_goes_to_a_server_whose_certificate_is_not_accepted() {
    let changed = User {
        known: Mutex::new(vec!["ssh-ed25519 AAAA".into(), "x509 00:11".into()]),
        ..Default::default()
    };
    let refused = User {
        refuses: true,
        ..Default::default()
    };
    for (user, expected) in [
        (changed, ErrorCode::HostKeyChanged),
        (refused, ErrorCode::HostKeyUnknown),
    ] {
        let mut server = server::start(server::Security::Nla);
        let user = Arc::new(user);
        let before = user.known.lock().unwrap().clone();
        assert_eq!(
            code(connect(server.stream, target(), &user).await),
            expected
        );
        assert_eq!(*user.known.lock().unwrap(), before, "nothing is remembered");
        let end = tokio::time::timeout(Duration::from_secs(5), server.log.recv()).await;
        assert_eq!(end.unwrap(), Some("closed".to_owned()));
    }
}

#[tokio::test]
async fn unencrypted_rdp_is_refused() {
    let server = server::start(server::Security::None);
    let user = Arc::new(User::default());
    let error = connect(server.stream, target(), &user).await.err().unwrap();
    assert_ne!(error.code, ErrorCode::AuthFailed, "{error:?}");
    assert!(user.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn keyboard_and_mouse_arrive() {
    let mut server = server::start(server::Security::Tls);
    let view = View::new(
        connect(server.stream, target(), &Arc::default())
            .await
            .unwrap(),
    )
    .await;
    view.input(vec![
        key("IntlRo", "/", true),
        key("IntlRo", "/", false),
        DesktopInput::Pointer {
            x: 10,
            y: 20,
            buttons: 0,
        },
        DesktopInput::Pointer {
            x: 10,
            y: 20,
            buttons: 1,
        },
        DesktopInput::Pointer {
            x: 10,
            y: 20,
            buttons: 16,
        },
        DesktopInput::Wheel {
            x: 10,
            y: 20,
            dx: 0,
            dy: 1,
        },
        DesktopInput::ReleaseAll,
    ])
    .await;
    for expected in [
        "Pressed { code: 115, extended: false, extended1: false }",
        "Released { code: 115, extended: false, extended1: false }",
        "Move { x: 10, y: 20 }",
        "Button { x: 10, y: 20, button: Left, pressed: true }",
        "Button { x: 10, y: 20, button: Left, pressed: false }",
        "Button { x: 10, y: 20, button: X2, pressed: true }",
        "VerticalScroll { value: -120 }",
        "Button { x: 10, y: 20, button: X2, pressed: false }",
    ] {
        let seen = tokio::time::timeout(Duration::from_secs(5), server.log.recv()).await;
        assert_eq!(seen.unwrap().as_deref(), Some(expected));
    }
}

#[tokio::test]
async fn the_resolution_changes_and_the_session_goes_on() {
    let server = server::start(server::Security::Tls);
    let mut view = View::new(
        connect(server.stream, target(), &Arc::default())
            .await
            .unwrap(),
    )
    .await;
    view.until("the picture", |v| v.pixel(5, 5) == RED).await;
    for (asked, expected) in [((1025, 701), (1024, 701)), ((640, 480), (640, 480))] {
        view.session.resize(asked.0, asked.1).await.unwrap();
        view.until("the new size", |v| {
            v.size == expected && v.pixel(expected.0 - 1, expected.1 - 1) == RED
        })
        .await;
    }
}

#[tokio::test]
async fn text_goes_both_ways_and_sound_comes() {
    let mut server = server::start(server::Security::Tls);
    let mut view = View::new(
        connect(server.stream, target(), &Arc::default())
            .await
            .unwrap(),
    )
    .await;
    view.until("the sound", |v| v.sound.len() >= 16).await;
    // Two channels, 44100 Hz and the samples.
    assert_eq!(
        view.sound[..16],
        [2, 2, 0, 0, 0x44, 0xAC, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]
    );
    view.session
        .set_clipboard("olá\nmundo 🙂".into())
        .await
        .unwrap();
    let seen = tokio::time::timeout(Duration::from_secs(5), server.log.recv()).await;
    assert_eq!(seen.unwrap().as_deref(), Some("clipboard olá\r\nmundo 🙂"));
    // The server copies something after it receives a text.
    view.until("the remote text", |v| !v.copied.is_empty())
        .await;
    assert_eq!(view.copied, ["do servidor\nção"]);
}

#[tokio::test]
async fn the_shared_things_can_be_turned_off() {
    let mut server = server::start(server::Security::Tls);
    let quiet = DesktopTarget {
        clipboard: false,
        audio: false,
        ..target()
    };
    let mut view = View::new(
        connect(server.stream, quiet, &Arc::default())
            .await
            .unwrap(),
    )
    .await;
    view.until("the picture", |v| v.pixel(5, 5) == RED).await;
    view.session.set_clipboard("x".into()).await.unwrap();
    let more = tokio::time::timeout(Duration::from_millis(500), view.rx.recv()).await;
    assert!(
        !matches!(more, Ok(Some(DesktopOutput::Event(_)))),
        "{more:?}"
    );
    assert!(view.sound.is_empty());
    assert!(server.log.try_recv().is_err());
}

/// The password goes through several libraries that log with `tracing`.
#[tokio::test]
async fn the_password_never_reaches_the_logs() {
    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Log {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    const SECRET: &str = "Senha-Secreta";
    let log = Log::default();
    let writer = log.clone();
    // Only what this thread logs, so the server, which has another one, stays out.
    let me = std::thread::current().id();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || {
            if std::thread::current().id() == me {
                writer.clone()
            } else {
                Log::default()
            }
        })
        .init();
    for security in [server::Security::Nla, server::Security::Tls] {
        let server = server::start_with(security, SECRET);
        let secret = DesktopTarget {
            password: Some(Secret::new(SECRET)),
            ..target()
        };
        connect(server.stream, secret, &Arc::default())
            .await
            .unwrap();
    }
    let text = String::from_utf8_lossy(&log.0.lock().unwrap()).to_lowercase();
    assert!(text.contains("clientinfo"), "nothing was logged");
    let bytes = SECRET.as_bytes();
    let utf16: Vec<u8> = SECRET.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
    for form in [
        SECRET.to_lowercase(),
        format!("{bytes:?}"),
        format!("{utf16:?}"),
        hex(bytes),
        hex(&utf16),
    ] {
        let form = form.trim_matches(['[', ']']);
        let line = text.lines().find(|l| l.contains(form));
        assert_eq!(line, None);
    }
}

/// All the tests of xrdp share one session.
static XRDP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn xrdp(user: &Arc<User>) -> Result<View> {
    let stream = TcpStream::connect(("127.0.0.1", 43389)).await.unwrap();
    let mut view = View::new(connect(Box::new(stream), target(), user).await?).await;
    // A run that failed may have left the session in another colour.
    view.until("the session", |v| {
        v.size == (800, 600) && [RED, GREEN, BLUE].iter().any(|c| v.is(790, 590, *c))
    })
    .await;
    Ok(view)
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn xrdp_session_with_keyboard_mouse_clipboard_and_resize() {
    let _one = XRDP.lock().await;
    let user = Arc::new(User::default());
    let mut view = xrdp(&user).await.unwrap();
    assert_eq!(user.asked.lock().unwrap().len(), 1);
    // The keyboard goes to the window under the pointer.
    view.input(vec![DesktopInput::Pointer {
        x: 100,
        y: 100,
        buttons: 0,
    }])
    .await;
    view.typed("\ncolor\n").await;
    view.until("red", |v| v.is(790, 590, RED)).await;
    // In the first moments of a new session of xrdp, what is copied may not be announced: its clipboard
    // program starts together with the desktop.
    for _ in 0..5 {
        let copied = view.until("the text", |v| {
            v.copied.iter().any(|t| t == "from the server")
        });
        if tokio::time::timeout(Duration::from_secs(2), copied)
            .await
            .is_ok()
        {
            break;
        }
        view.typed("color\n").await;
    }
    assert!(!view.copied.is_empty(), "the copied text never arrived");
    assert!(view.copied.iter().all(|t| t == "from the server"));

    view.session.set_clipboard("abc-def".into()).await.unwrap();
    // The X server only learns about it when the message arrives.
    tokio::time::sleep(Duration::from_secs(1)).await;
    view.typed("color abc-def\n").await;
    view.until("green", |v| v.is(790, 590, GREEN)).await;

    assert!(view.can_resize);
    view.session.resize(1000, 700).await.unwrap();
    view.until("the new size", |v| {
        v.size == (1000, 700) && v.is(990, 690, GREEN)
    })
    .await;
    view.typed("xsetroot -solid blue\n").await;
    view.until("blue", |v| v.is(990, 690, BLUE)).await;
    assert!(view.cursors > 0);

    // Leaving the shell ends the session, and that is not a failure.
    view.typed("exit\n").await;
    view.until("the end", |v| v.end.is_some()).await;
    assert_eq!(view.end, Some(None));
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn xrdp_certificate_is_remembered_and_a_change_is_blocked() {
    let _one = XRDP.lock().await;
    let user = Arc::new(User::default());
    drop(xrdp(&user).await);
    drop(xrdp(&user).await);
    assert_eq!(user.asked.lock().unwrap().len(), 1);
    *user.known.lock().unwrap() = vec!["x509 00:11".into()];
    let result = xrdp(&user).await;
    assert_eq!(code(result), ErrorCode::HostKeyChanged);
}

/// xrdp has no NLA: it opens the session and shows its own window with the error.
#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn xrdp_shows_its_own_window_for_a_wrong_password() {
    let _one = XRDP.lock().await;
    let stream = TcpStream::connect(("127.0.0.1", 43389)).await.unwrap();
    let wrong = DesktopTarget {
        password: Some(Secret::new("wrong")),
        ..target()
    };
    let mut view = View::new(
        connect(Box::new(stream), wrong, &Arc::default())
            .await
            .unwrap(),
    )
    .await;
    view.until("a picture", |v| {
        v.pixels.as_chunks::<4>().0.iter().any(|p| p[..3] != [0; 3])
    })
    .await;
    assert!(!view.is(790, 590, BLUE));
}
