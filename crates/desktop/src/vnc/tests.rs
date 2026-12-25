use super::*;
use crate::DesktopOutput;
use async_trait::async_trait;
use flate2::{Compress, Compression, FlushCompress};
use hostdeck_core::desktop::DesktopInput;
use hostdeck_core::model::DesktopProtocol;
use hostdeck_core::ssh::{AuthPrompt, HostKeyDecision, HostKeyInfo};
use hostdeck_core::{ErrorCode, Secret};
use tokio::io::DuplexStream;

/// Answers with the texts given and remembers what was asked.
#[derive(Default)]
struct Asked(Vec<&'static str>, Mutex<Vec<String>>);

#[async_trait]
impl SshDelegate for Asked {
    async fn known_keys(&self, _: &str, _: u16) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
    async fn confirm_new_key(&self, _: HostKeyInfo) -> Result<HostKeyDecision> {
        Ok(HostKeyDecision::Reject)
    }
    async fn remember_key(&self, _: HostKeyInfo) -> Result<()> {
        Ok(())
    }
    async fn answer_prompts(&self, prompt: AuthPrompt) -> Result<Vec<Secret>> {
        // Longer than a step of the login: the user may take their time.
        tokio::time::sleep(STEP * 3).await;
        let labels = prompt.prompts.into_iter().map(|p| p.label);
        self.1.lock().unwrap().extend(labels);
        Ok(self.0.iter().map(|a| Secret::new(*a)).collect())
    }
}

fn target() -> DesktopTarget {
    DesktopTarget {
        protocol: DesktopProtocol::Vnc,
        address: "test".into(),
        port: 5900,
        known_as: "test".into(),
        tunnelled: false,
        username: String::new(),
        domain: String::new(),
        password: None,
        view_only: false,
        clipboard: true,
        audio: false,
        width: 800,
        height: 600,
    }
}

type Opened = Result<(DesktopSession, DesktopReceiver)>;

/// Opens a session against a server that sends `bytes` and then does what `after` says.
async fn against<F: Future<Output = ()> + Send + 'static>(
    bytes: Vec<u8>,
    target: DesktopTarget,
    asked: Arc<Asked>,
    after: impl FnOnce(DuplexStream) -> F,
) -> Opened {
    let (client, mut server) = tokio::io::duplex(1 << 20);
    server.write_all(&bytes).await.unwrap();
    tokio::spawn(after(server));
    open(Box::new(client), target, asked).await
}

/// Everything up to the first picture, of a server of 3.8 without a password.
fn hello(width: u16, height: u16) -> Vec<u8> {
    let mut b = b"RFB 003.008\n\x01\x01\0\0\0\0".to_vec();
    b.extend(width.to_be_bytes());
    b.extend(height.to_be_bytes());
    b.extend([0; 16]);
    b.extend(5u32.to_be_bytes());
    b.extend(b"te\nst");
    b
}
fn update(rects: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0, 0];
    b.extend((rects.len() as u16).to_be_bytes());
    b.extend(rects.concat());
    b
}
fn rect(r: [u16; 4], encoding: i32, data: &[u8]) -> Vec<u8> {
    let mut b: Vec<u8> = r.iter().flat_map(|n| n.to_be_bytes()).collect();
    b.extend(encoding.to_be_bytes());
    b.extend(data);
    b
}
fn deflate(z: &mut Compress, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 1024);
    z.compress_vec(data, &mut out, FlushCompress::Sync).unwrap();
    out
}
fn with_length(data: &[u8]) -> Vec<u8> {
    [&(data.len() as u32).to_be_bytes(), data].concat()
}
fn zrle(tiles: &[u8]) -> Vec<u8> {
    with_length(&deflate(
        &mut Compress::new(Compression::default(), true),
        tiles,
    ))
}

/// Pixels of a screen after one update, or the error it caused.
async fn drawn(size: (u16, u16), rects: &[Vec<u8>]) -> Result<Vec<[u8; 3]>> {
    let mut canvas = Canvas::Early(Screen::new(size.0, size.1)?, Vec::new());
    let bytes = update(rects);
    let mut reader = Reader {
        input: &bytes[..],
        decoder: Decoder::default(),
        link: Arc::new(Link::new(size)),
        clipboard: true,
    };
    assert_eq!(reader.message(&mut canvas).await?, Message::Picture);
    assert_eq!(reader.message(&mut canvas).await?, Message::End);
    let frame = canvas.draw(|s| {
        let (width, height) = s.size();
        // The whole screen, whatever changed.
        s.copy(Rect::new(0, 0, width, height), 0, 0)?;
        Ok::<_, Error>(s.take_frame().unwrap_or_default())
    })?;
    Ok(frame[16..].chunks(4).map(|p| [p[0], p[1], p[2]]).collect())
}

const R: [u8; 3] = [200, 0, 1];
const G: [u8; 3] = [0, 201, 2];
const B: [u8; 3] = [3, 4, 202];

#[tokio::test]
async fn raw_copy_and_last_rect() {
    let raw = [1, 2, 3, 0, 4, 5, 6, 0];
    let rects = [
        rect([0, 0, 2, 1], RAW, &raw),
        rect([2, 0, 2, 1], COPY_RECT, &[0, 0, 0, 0]),
        rect([0, 0, 0, 0], LAST_RECT, &[]),
    ];
    let mut bytes = rects.to_vec();
    bytes.push(Vec::new());
    let screen = drawn((4, 1), &bytes).await.unwrap();
    assert_eq!(screen, [[1, 2, 3], [4, 5, 6], [1, 2, 3], [4, 5, 6]]);
}

#[tokio::test]
async fn tight_in_all_its_forms() {
    let fill = rect([0, 0, 2, 1], TIGHT, &[&[0x80][..], &R].concat());
    assert_eq!(drawn((2, 1), &[fill]).await.unwrap(), [R, R]);
    let small = rect([0, 0, 2, 1], TIGHT, &[&[0][..], &R, &G].concat());
    assert_eq!(drawn((2, 1), &[small]).await.unwrap(), [R, G]);
    let mono = [&[0x40, 1, 1][..], &R, &G, &[0b0100_0000]].concat();
    let mono = rect([0, 0, 3, 1], TIGHT, &mono);
    assert_eq!(drawn((3, 1), &[mono]).await.unwrap(), [R, G, R]);
    let indexed = [&[0x40, 1, 2][..], &R, &G, &B, &[2, 0]].concat();
    let indexed = rect([0, 0, 2, 1], TIGHT, &indexed);
    assert_eq!(drawn((2, 1), &[indexed]).await.unwrap(), [B, R]);
    let gradient = rect([0, 0, 1, 2], TIGHT, &[0x40, 2, 10, 20, 30, 1, 2, 255]);
    let expected = [[10, 20, 30], [11, 22, 29]];
    assert_eq!(drawn((1, 2), &[gradient]).await.unwrap(), expected);

    // Compressed, taller than a band, twice over the same stream, and then with a new one.
    let line = [R, G, B, R].concat();
    let data = line.repeat(100);
    let mut z = Compress::new(Compression::default(), true);
    let mut rects = Vec::new();
    for control in [0x10, 0x10, 0x12] {
        if control == 0x12 {
            z = Compress::new(Compression::default(), true);
        }
        let packed = deflate(&mut z, &data);
        assert!(packed.len() < 128);
        let body = [&[control, packed.len() as u8][..], &packed].concat();
        rects.push(rect([0, 0, 4, 100], TIGHT, &body));
    }
    let screen = drawn((4, 100), &rects).await.unwrap();
    assert_eq!(screen, [R, G, B, R].repeat(100));
}

#[tokio::test]
async fn zrle_in_all_its_forms() {
    let tiles = [
        [&[0][..], &R, &G, &B].concat(),
        [&[1][..], &G].concat(),
        [&[3][..], &R, &G, &B, &[0b0001_1000]].concat(),
        [&[128][..], &R, &[1], &B, &[0]].concat(),
        [&[130][..], &R, &G, &[1, 128, 1]].concat(),
    ];
    let expected = [[R, G, B], [G, G, G], [R, G, B], [R, R, B], [G, R, R]];
    for (tile, expected) in tiles.iter().zip(expected) {
        let r = rect([0, 0, 3, 1], ZRLE, &zrle(tile));
        assert_eq!(drawn((3, 1), &[r]).await.unwrap(), expected, "{tile:?}");
    }
    // Four tiles, with a run longer than a byte.
    let tiles = [
        [&[128][..], &R, &[255, 255, 255, 255, 255, 255, 255, 255]].concat(),
        [&[255, 255, 255, 255, 255, 255, 255, 255, 15][..], &[1], &G].concat(),
        [&[1][..], &B, &[1], &R].concat(),
    ]
    .concat();
    let r = rect([0, 0, 65, 65], ZRLE, &zrle(&tiles));
    // 16 bytes of 255 and one of 15 make 4095, plus one: the 64x64 tile.
    let screen = drawn((65, 65), &[r]).await.unwrap();
    assert_eq!([screen[0], screen[64], screen[64 * 65]], [R, G, B]);
    assert_eq!(screen[63 * 65 + 63], R);
}

#[tokio::test]
async fn hostile_pictures_end_in_an_error() {
    let bomb = deflate(
        &mut Compress::new(Compression::best(), true),
        &vec![0; 1 << 20],
    );
    for (name, r) in [
        ("raw outside", rect([1, 0, 4, 4], RAW, &[0; 64])),
        ("raw of 65535", rect([0, 0, 65535, 65535], RAW, &[])),
        ("copy outside", rect([0, 0, 4, 4], COPY_RECT, &[0, 1, 0, 0])),
        ("unknown", rect([0, 0, 1, 1], 5, &[])),
        ("tight kind", rect([0, 0, 1, 1], TIGHT, &[0xf0])),
        ("tight jpeg", rect([0, 0, 1, 1], TIGHT, &[0x90, 1, 0])),
        ("tight filter", rect([0, 0, 1, 1], TIGHT, &[0x40, 3, 0, 0])),
        (
            "tight palette",
            rect(
                [0, 0, 1, 1],
                TIGHT,
                &[0x40, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3],
            ),
        ),
        (
            "tight without data",
            rect([0, 0, 4, 4], TIGHT, &[0, 0xff, 0xff, 0xff]),
        ),
        ("tight empty", rect([0, 0, 4, 4], TIGHT, &[0, 0])),
        ("not zlib", rect([0, 0, 4, 4], TIGHT, &[0, 4, 1, 2, 3, 4])),
        ("zrle kind", rect([0, 0, 4, 4], ZRLE, &zrle(&[17]))),
        ("zrle kind 129", rect([0, 0, 4, 4], ZRLE, &zrle(&[129]))),
        ("zrle short", rect([0, 0, 4, 4], ZRLE, &zrle(&[0, 1]))),
        (
            "zrle run",
            rect([0, 0, 4, 4], ZRLE, &zrle(&[128, 1, 1, 1, 255, 255])),
        ),
        (
            "zrle index",
            rect([0, 0, 4, 4], ZRLE, &zrle(&[130, 1, 1, 1, 2, 2, 2, 5])),
        ),
        (
            "zrle length",
            rect([0, 0, 4, 4], ZRLE, &[255, 255, 255, 255]),
        ),
        ("cursor", rect([0, 0, 65535, 65535], CURSOR, &[])),
        ("screen", rect([0, 0, 65535, 65535], DESKTOP_SIZE, &[])),
        ("no screen", rect([0, 0, 0, 0], DESKTOP_SIZE, &[])),
        (
            "layout",
            rect([0, 0, 4, 4], EXTENDED_DESKTOP_SIZE, &[255, 0, 0, 0]),
        ),
    ] {
        assert!(drawn((4, 4), &[r]).await.is_err(), "{name}");
    }
    // Left over data is harmless: it is thrown away without being kept.
    let r = rect([0, 0, 4, 4], ZRLE, &with_length(&bomb));
    assert_eq!(drawn((4, 4), &[r]).await.unwrap().len(), 16);
}

#[tokio::test]
async fn random_bytes_never_panic() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut byte = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 32) as u8
    };
    for i in 0..4000 {
        let noise: Vec<u8> = (0..200).map(|_| byte()).collect();
        let size = u16::from(byte() % 70) + 1;
        let r = match i % 4 {
            0 => rect([0, 0, size, size], TIGHT, &noise),
            1 => rect([0, 0, size, size], ZRLE, &zrle(&noise)),
            2 => rect([0, 0, size % 20, size % 20], CURSOR, &noise),
            _ => rect([0, 0, size, size], EXTENDED_DESKTOP_SIZE, &noise),
        };
        let _ = drawn((70, 70), &[r]).await;
    }
}

async fn next(rx: &mut DesktopReceiver) -> DesktopOutput {
    timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("nothing came")
        .expect("the session ended")
}

/// Next thing that is not a picture.
async fn event(s: &DesktopSession, rx: &mut DesktopReceiver) -> DesktopEvent {
    loop {
        match next(rx).await {
            DesktopOutput::Event(e) => return e,
            DesktopOutput::Bytes(_) => s.ack(),
        }
    }
}

#[tokio::test]
async fn a_whole_session() {
    let monitor = [&[1, 0, 0, 0, 0, 0, 0, 7][..], &[0; 8], &[0, 0, 0, 9]].concat();
    let mut bytes = hello(4, 4);
    bytes.push(2);
    bytes.extend(update(&[rect(
        [0, 0, 4, 4],
        EXTENDED_DESKTOP_SIZE,
        &monitor,
    )]));
    let (client, mut server) = tokio::io::duplex(1 << 16);
    server.write_all(&bytes).await.unwrap();
    let opened = open(Box::new(client), target(), Arc::new(Asked::default())).await;
    let (session, mut rx) = opened.unwrap();
    let connected = DesktopEvent::Connected {
        width: 4,
        height: 4,
        name: "test".into(),
        insecure: true,
        can_resize: true,
    };
    assert_eq!(event(&session, &mut rx).await, connected);
    assert_eq!(event(&session, &mut rx).await, DesktopEvent::Bell);

    // Version, security, ClientInit, pixel format, encodings, the whole screen and then the changes.
    let start = 12 + 1 + 1 + 20 + 4 + 4 * ENCODINGS.len();
    let mut sent = vec![0; start + 20];
    server.read_exact(&mut sent).await.unwrap();
    assert_eq!(&sent[..14], b"RFB 003.008\n\x01\x01");
    assert_eq!(sent[start..start + 10], [3, 0, 0, 0, 0, 0, 0, 4, 0, 4]);
    assert_eq!(sent[start + 10..], [3, 1, 0, 0, 0, 0, 0, 4, 0, 4]);

    session.resize(6, 5).await.unwrap();
    let mut sent = [0; 24];
    server.read_exact(&mut sent).await.unwrap();
    let expected = [
        251, 0, 0, 6, 0, 5, 1, 0, 0, 0, 0, 7, 0, 0, 0, 0, 0, 6, 0, 5, 0, 0, 0, 9,
    ];
    assert_eq!(sent, expected);
    // Refused, and then accepted: only then the whole screen is asked for again.
    for (status, size, asked) in [(1, [9, 9], [1, 0, 4, 0, 4]), (0, [6, 5], [0, 0, 6, 0, 5])] {
        let r = [1, status, size[0], size[1]];
        let answer = update(&[rect(r, EXTENDED_DESKTOP_SIZE, &monitor)]);
        server.write_all(&answer).await.unwrap();
        let mut sent = [0; 10];
        server.read_exact(&mut sent).await.unwrap();
        assert_eq!([sent[1], sent[6], sent[7], sent[8], sent[9]], asked);
    }

    session.set_clipboard("é\r\n漢".into()).await.unwrap();
    let mut sent = [0; 11];
    server.read_exact(&mut sent).await.unwrap();
    assert_eq!(sent, [6, 0, 0, 0, 0, 0, 0, 3, 0xe9, b'\n', b'?']);
    let long = [
        &[3, 0, 0, 0][..],
        &with_length(&vec![b'x'; MAX_CLIPBOARD + 1]),
        &[3, 0, 0, 0],
        &with_length(&[b'a', 0xe7]),
        // A palette that nobody asked for.
        &[1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0],
    ]
    .concat();
    server.write_all(&long).await.unwrap();
    let text = "aç".into();
    let expected = DesktopEvent::Clipboard { text };
    assert_eq!(event(&session, &mut rx).await, expected);

    let input = DesktopInput::Key {
        code: "KeyA".into(),
        key: "a".into(),
        down: true,
    };
    session.input(vec![input]).await.unwrap();
    let mut sent = [0; 8];
    server.read_exact(&mut sent).await.unwrap();
    assert_eq!(sent, [4, 1, 0, 0, 0, 0, 0, 0x61]);

    drop(server);
    let end = event(&session, &mut rx).await;
    assert_eq!(end, DesktopEvent::Disconnected { error: None });
}

#[tokio::test]
async fn a_bad_message_ends_the_session_with_the_reason() {
    let mut bytes = hello(4, 4);
    bytes.extend(update(&[rect([0, 0, 1, 1], RAW, &[1, 2, 3, 4])]));
    bytes.push(77);
    let (session, mut rx) = against(bytes, target(), Arc::default(), |s| async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        drop(s);
    })
    .await
    .unwrap();
    assert!(matches!(
        event(&session, &mut rx).await,
        DesktopEvent::Connected {
            can_resize: false,
            ..
        }
    ));
    let DesktopEvent::Disconnected { error: Some(e) } = event(&session, &mut rx).await else {
        panic!("no error");
    };
    assert!(e.message.contains("77"), "{e}");
}

async fn fails(bytes: &[u8], password: Option<&str>) -> Error {
    let target = DesktopTarget {
        password: password.map(Secret::new),
        ..target()
    };
    let opened = against(bytes.to_vec(), target, Arc::default(), |mut s| async move {
        // Only our side of the conversation ends.
        s.shutdown().await.unwrap();
        let _ = tokio::io::copy(&mut s, &mut tokio::io::sink()).await;
    });
    opened.await.err().expect("it connected")
}

#[tokio::test(start_paused = true)]
async fn a_login_that_fails_says_why() {
    let vnc = |result: &[u8]| {
        let mut b = b"RFB 003.008\n\x01\x02".to_vec();
        b.extend([5; 16]);
        b.extend(result);
        b
    };
    let wrong = fails(&vnc(b"\0\0\0\x01\0\0\0\x04no\n!"), Some("x")).await;
    assert_eq!(
        (wrong.code, &*wrong.message),
        (ErrorCode::AuthFailed, "no!")
    );
    let wrong = fails(&vnc(b"\0\0\0\x01"), Some("x")).await;
    assert_eq!(wrong.code, ErrorCode::AuthFailed);

    for (bytes, code, text) in [
        (
            &b"RFB 003.008\n\x01\x13"[..],
            ErrorCode::Unsupported,
            "VeNCrypt",
        ),
        (b"RFB 003.008\n\0\0\0\0\x03bye", ErrorCode::Network, "bye"),
        (
            b"RFB 003.003\n\0\0\0\0\0\0\0\x03bye",
            ErrorCode::Network,
            "bye",
        ),
        (
            b"RFB 003.008\n\0\xff\xff\xff\xffbye",
            ErrorCode::Network,
            "closed",
        ),
        (
            b"SSH-2.0-OpenSSH_9.9\r\n",
            ErrorCode::InvalidInput,
            "not a VNC",
        ),
        (b"RFB ", ErrorCode::Network, "closed"),
    ] {
        let e = fails(bytes, None).await;
        assert_eq!(e.code, code, "{e}");
        assert!(e.message.contains(text), "{e}");
    }
    let mut bytes = hello(4, 4);
    let name = bytes.len() - 9;
    bytes[name..name + 4].fill(255);
    assert_eq!(fails(&bytes, None).await.code, ErrorCode::InvalidInput);
    assert_eq!(
        fails(&hello(65535, 65535), None).await.code,
        ErrorCode::InvalidInput
    );
}

#[tokio::test(start_paused = true)]
async fn a_silent_server_does_not_hold_the_user() {
    let opened = against(Vec::new(), target(), Arc::default(), |s| async move {
        std::future::pending::<()>().await;
        drop(s);
    });
    assert_eq!(opened.await.err().unwrap().code, ErrorCode::Timeout);
}

#[tokio::test(start_paused = true)]
async fn asks_for_what_is_missing_without_hurry() {
    // The password, on a server of 3.3, which chooses alone.
    let mut bytes = b"RFB 003.003\n\0\0\0\x02".to_vec();
    bytes.extend((0..16).collect::<Vec<u8>>());
    bytes.extend([0; 4]);
    bytes.extend(&hello(4, 4)[18..]);
    let asked = Arc::new(Asked(vec!["deck-test"], Mutex::default()));
    let (tx, answer) = tokio::sync::oneshot::channel();
    let opened = against(bytes, target(), asked.clone(), |mut s| async move {
        let mut sent = [0; 28];
        s.read_exact(&mut sent).await.unwrap();
        let _ = tx.send(sent);
        // Without a picture for a while, the session starts anyway.
        std::future::pending::<()>().await;
    });
    opened.await.unwrap();
    assert_eq!(*asked.1.lock().unwrap(), ["password"]);
    let sent = answer.await.unwrap();
    assert_eq!(&sent[..12], b"RFB 003.003\n");
    // Made with `openssl enc -des-ecb`, with the bits of each byte of the key reversed.
    let expected = [
        0x62, 0xfc, 0x5b, 0x0d, 0xd0, 0xad, 0xb9, 0x45, 0xfb, 0x45, 0x5b, 0xea, 0x39, 0x6f, 0x2c,
        0x91,
    ];
    assert_eq!(sent[12..], expected);

    // The user too, on a Mac.
    let mut bytes = b"RFB 003.889\n\x02\x1e\x21\0\x02\0\x10".to_vec();
    bytes.extend([0xff; 16]);
    bytes.extend([0x55; 16]);
    bytes.extend([0; 4]);
    bytes.extend(&hello(4, 4)[18..]);
    let asked = Arc::new(Asked(vec!["ana", "secret"], Mutex::default()));
    let opened = against(bytes, target(), asked.clone(), |s| async move {
        std::future::pending::<()>().await;
        drop(s);
    });
    opened.await.unwrap();
    assert_eq!(*asked.1.lock().unwrap(), ["user name", "password"]);
}
