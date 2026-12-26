use super::{
    Backend, Finite, FlowOptions, Source, TerminalReceiver, TerminalSession, create, ending,
    run_once,
};
use crate::session::lock;
use bytes::{Bytes, BytesMut};
use portopus_core::ssh::{BoxStream, TerminalEvent, TerminalSize};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::sync::{mpsc, watch};

const SE: u8 = 240;
const SB: u8 = 250;
const WILL: u8 = 251;
const WONT: u8 = 252;
const DO: u8 = 253;
const DONT: u8 = 254;
const IAC: u8 = 255;

const BINARY: u8 = 0;
const ECHO: u8 = 1;
const SGA: u8 = 3;
const TERMINAL_TYPE: u8 = 24;
const NAWS: u8 = 31;

/// What we agree to do, and what we let the server do.
const OURS: [u8; 4] = [BINARY, SGA, TERMINAL_TYPE, NAWS];
const THEIRS: [u8; 3] = [BINARY, ECHO, SGA];

const TERMINAL: &[u8] = b"xterm-256color";
/// The only subnegotiation we read has two bytes. The rest is discarded as it arrives.
const MAX_SUBNEGOTIATION: usize = 16;
const READ_SIZE: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq)]
enum State {
    Data,
    /// After a CR, where a NUL is only padding.
    Cr,
    Command,
    Option(u8),
    Sub,
    SubCommand,
}

/// Protocol of RFC 854 and 855, without any input or output. It only answers: servers start the
/// negotiation, and a plain TCP service would take ours for text.
struct Telnet {
    state: State,
    sub: Vec<u8>,
    ours: Vec<u8>,
    theirs: Vec<u8>,
    size: TerminalSize,
}

impl Telnet {
    fn new(size: TerminalSize) -> Self {
        Self {
            state: State::Data,
            sub: Vec::new(),
            ours: Vec::new(),
            theirs: Vec::new(),
            size,
        }
    }

    /// Separates the text from the commands. A command may be split across calls.
    fn receive(&mut self, input: &[u8], text: &mut BytesMut, reply: &mut Vec<u8>) {
        for &byte in input {
            self.state = match (self.state, byte) {
                (State::Data | State::Cr, IAC) => State::Command,
                (State::Cr, 0) => State::Data,
                (State::Data | State::Cr, _) => {
                    text.extend_from_slice(&[byte]);
                    if byte == b'\r' && !self.theirs.contains(&BINARY) {
                        State::Cr
                    } else {
                        State::Data
                    }
                }
                (State::Command, IAC) => {
                    text.extend_from_slice(&[IAC]);
                    State::Data
                }
                (State::Option(verb), option) => {
                    self.negotiate(verb, option, reply);
                    State::Data
                }
                (State::Sub, IAC) => State::SubCommand,
                (State::SubCommand, SE) => {
                    self.subnegotiation(reply);
                    State::Data
                }
                (State::Sub, _) | (State::SubCommand, IAC) => {
                    if self.sub.len() < MAX_SUBNEGOTIATION {
                        self.sub.push(byte);
                    }
                    State::Sub
                }
                (State::Command | State::SubCommand, WILL | WONT | DO | DONT) => {
                    State::Option(byte)
                }
                (State::Command | State::SubCommand, SB) => {
                    self.sub.clear();
                    State::Sub
                }
                // Go ahead, no operation and the others have no effect on a terminal.
                (State::Command | State::SubCommand, _) => State::Data,
            };
        }
    }

    /// Only a change of state is confirmed, which is what keeps two sides from answering each other
    /// forever.
    fn negotiate(&mut self, verb: u8, option: u8, reply: &mut Vec<u8>) {
        let (enabled, supported, yes, no) = match verb {
            DO | DONT => (&mut self.ours, &OURS[..], WILL, WONT),
            _ => (&mut self.theirs, &THEIRS[..], DO, DONT),
        };
        let on = enabled.contains(&option);
        match verb {
            DO | WILL if on => {}
            DO | WILL if supported.contains(&option) => {
                enabled.push(option);
                reply.extend([IAC, yes, option]);
                if verb == DO && option == NAWS {
                    reply.extend(self.window());
                }
            }
            DO | WILL => reply.extend([IAC, no, option]),
            _ if on => {
                enabled.retain(|o| *o != option);
                reply.extend([IAC, no, option]);
            }
            _ => {}
        }
    }

    fn subnegotiation(&mut self, reply: &mut Vec<u8>) {
        const IS: u8 = 0;
        const SEND: u8 = 1;
        if self.sub == [TERMINAL_TYPE, SEND] && self.ours.contains(&TERMINAL_TYPE) {
            reply.extend([IAC, SB, TERMINAL_TYPE, IS]);
            reply.extend(TERMINAL);
            reply.extend([IAC, SE]);
        }
        self.sub.clear();
    }

    fn window(&self) -> Vec<u8> {
        let mut out = vec![IAC, SB, NAWS];
        for side in [self.size.cols, self.size.rows] {
            for byte in side.to_be_bytes() {
                out.push(byte);
                if byte == IAC {
                    out.push(IAC);
                }
            }
        }
        out.extend([IAC, SE]);
        out
    }

    /// Message for the server, if it wants to know the size.
    fn resize(&mut self, size: TerminalSize) -> Option<Vec<u8>> {
        self.size = size;
        self.ours.contains(&NAWS).then(|| self.window())
    }

    /// Whether the server shows what is typed. Without it, it also reads whole lines.
    fn server_echoes(&self) -> bool {
        self.theirs.contains(&ECHO)
    }

    fn encode(&self, typed: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(typed.len() + 2);
        for (i, &byte) in typed.iter().enumerate() {
            out.push(byte);
            match byte {
                IAC => out.push(IAC),
                b'\r' if !self.ours.contains(&BINARY) && typed.get(i + 1) != Some(&b'\n') => {
                    out.push(if self.server_echoes() { 0 } else { b'\n' });
                }
                _ => {}
            }
        }
        out
    }

    /// What to show of the typing when the server does not. Keys that are sequences have no text.
    fn echo(&self, typed: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        if self.server_echoes() || typed.contains(&0x1b) {
            return out;
        }
        for &byte in typed {
            match byte {
                b'\r' => out.extend(b"\r\n"),
                0x08 | 0x7f => out.extend(b"\x08 \x08"),
                b'\t' | b' '.. => out.push(byte),
                _ => {}
            }
        }
        out
    }
}

type Shared = Arc<Mutex<Telnet>>;

struct Reader {
    stream: ReadHalf<BoxStream>,
    telnet: Shared,
    raw: BytesMut,
    text: BytesMut,
    reply: Vec<u8>,
    replies: mpsc::Sender<Vec<u8>>,
    echo: mpsc::Receiver<Vec<u8>>,
    error: Option<std::io::Error>,
}

impl Source for Reader {
    async fn next(&mut self) -> Option<Bytes> {
        loop {
            // Nothing is taken out before the wait, which may be cancelled. With the queue full, the
            // reading stops: a server that asks without reading the answers does not fill the memory.
            if !self.reply.is_empty() {
                let slot = self.replies.reserve().await.ok()?;
                slot.send(std::mem::take(&mut self.reply));
            }
            if !self.text.is_empty() {
                return Some(self.text.split().freeze());
            }
            tokio::select! {
                biased;
                Some(echo) = self.echo.recv() => return Some(echo.into()),
                read = self.stream.read_buf(&mut self.raw) => match read {
                    Ok(1..) => {
                        lock(&self.telnet).receive(&self.raw, &mut self.text, &mut self.reply);
                        self.raw.clear();
                        self.raw.reserve(READ_SIZE);
                    }
                    Ok(_) => return None,
                    Err(e) => {
                        self.error = Some(e);
                        return None;
                    }
                },
            }
        }
    }
}

impl Finite for Reader {
    fn end(self) -> TerminalEvent {
        ending(self.error)
    }
}

async fn feed(
    mut stream: WriteHalf<BoxStream>,
    telnet: Shared,
    mut input: mpsc::Receiver<Vec<u8>>,
    mut size: watch::Receiver<TerminalSize>,
    mut replies: mpsc::Receiver<Vec<u8>>,
    echo: mpsc::Sender<Vec<u8>>,
) {
    loop {
        let bytes = tokio::select! {
            biased;
            Some(reply) = replies.recv() => reply,
            Ok(()) = size.changed() => {
                let size = *size.borrow_and_update();
                match lock(&telnet).resize(size) {
                    Some(message) => message,
                    None => continue,
                }
            }
            Some(typed) = input.recv() => {
                let (bytes, shown) = {
                    let telnet = lock(&telnet);
                    (telnet.encode(&typed), telnet.echo(&typed))
                };
                if !shown.is_empty() {
                    // With the output paused the echo is lost, but the typing goes through.
                    let _ = echo.try_send(shown);
                }
                bytes
            }
            else => break,
        };
        if stream.write_all(&bytes).await.is_err() || stream.flush().await.is_err() {
            break;
        }
    }
    std::future::pending::<()>().await;
}

/// Opens a Telnet terminal over a connection already made, direct or through an SSH host. Must be
/// used inside a Tokio runtime.
pub fn open_telnet_terminal(
    stream: BoxStream,
    size: TerminalSize,
    flow: FlowOptions,
) -> (TerminalSession, TerminalReceiver) {
    let size = super::clamp(size);
    let (session, receiver, io) = create(size, flow);
    let Backend {
        input,
        size: sizes,
        output,
        connected,
        stop,
    } = io;
    let telnet = Arc::new(Mutex::new(Telnet::new(size)));
    let (stream, writer) = tokio::io::split(stream);
    let (replies_tx, replies) = mpsc::channel(16);
    let (echo_tx, echo) = mpsc::channel(64);
    let reader = Reader {
        stream,
        telnet: telnet.clone(),
        raw: BytesMut::with_capacity(READ_SIZE),
        text: BytesMut::new(),
        reply: Vec::new(),
        replies: replies_tx,
        echo,
        error: None,
    };
    let feed = feed(writer, telnet, input, sizes, replies, echo_tx);
    tokio::spawn(run_once(stop, connected, output, reader, feed));
    (session, receiver)
}

#[cfg(test)]
mod tests {
    use super::super::TerminalOutput;
    use super::*;
    use std::time::Duration;

    const SIZE: TerminalSize = TerminalSize {
        cols: 255,
        rows: 24,
    };

    fn receive(telnet: &mut Telnet, input: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let (mut text, mut reply) = (BytesMut::new(), Vec::new());
        telnet.receive(input, &mut text, &mut reply);
        (text.to_vec(), reply)
    }

    #[test]
    fn negotiates_without_loops() {
        let mut t = Telnet::new(SIZE);
        let ask = [
            IAC,
            WILL,
            ECHO,
            IAC,
            WILL,
            SGA,
            IAC,
            DO,
            TERMINAL_TYPE,
            IAC,
            DO,
            39,
            IAC,
            WILL,
            5,
        ];
        let answer = [
            IAC,
            DO,
            ECHO,
            IAC,
            DO,
            SGA,
            IAC,
            WILL,
            TERMINAL_TYPE,
            IAC,
            WONT,
            39,
            IAC,
            DONT,
            5,
        ];
        assert_eq!(receive(&mut t, &ask), (vec![], answer.to_vec()));
        // Repeating what is agreed, or refusing what is off, has no answer.
        assert_eq!(receive(&mut t, &ask[..9]).1, b"");
        assert_eq!(receive(&mut t, &[IAC, DONT, 39, IAC, WONT, 5]).1, b"");
        assert_eq!(receive(&mut t, &[IAC, WONT, ECHO]).1, [IAC, DONT, ECHO]);
        assert_eq!(receive(&mut t, &[IAC, WONT, ECHO]).1, b"");
        // We never let the server make us echo.
        assert_eq!(receive(&mut t, &[IAC, DO, ECHO]).1, [IAC, WONT, ECHO]);
    }

    #[test]
    fn terminal_type_and_window_size() {
        let mut t = Telnet::new(SIZE);
        let send = [IAC, SB, TERMINAL_TYPE, 1, IAC, SE];
        assert_eq!(receive(&mut t, &send).1, b"", "not agreed yet");
        assert!(t.resize(SIZE).is_none());
        receive(&mut t, &[IAC, DO, TERMINAL_TYPE]);
        let reply = receive(&mut t, &send).1;
        assert_eq!(reply, b"\xff\xfa\x18\x00xterm-256color\xff\xf0");
        let window = [IAC, SB, NAWS, 0, 255, 255, 0, 24, IAC, SE];
        let reply = receive(&mut t, &[IAC, DO, NAWS]).1;
        assert_eq!(reply, [&[IAC, WILL, NAWS], &window[..]].concat());
        let size = TerminalSize { cols: 80, rows: 50 };
        assert_eq!(
            t.resize(size).unwrap(),
            [IAC, SB, NAWS, 0, 80, 0, 50, IAC, SE]
        );
    }

    #[test]
    fn any_split_gives_the_same_text() {
        let input = [
            &b"a\r\0b\r\nc\rd\0"[..],
            &[IAC, IAC, IAC, 241, IAC, WILL, ECHO, IAC, DO, TERMINAL_TYPE],
            &[IAC, SB, TERMINAL_TYPE, 1, IAC, SE],
            &[IAC, SB, 39, IAC, IAC, 1, IAC, SE],
            b"end",
        ]
        .concat();
        let text = b"a\rb\r\nc\rd\0\xffend".to_vec();
        let whole = receive(&mut Telnet::new(SIZE), &input);
        assert_eq!(whole.0, text);
        for at in 0..input.len() {
            let mut t = Telnet::new(SIZE);
            let (mut a, b) = (receive(&mut t, &input[..at]), receive(&mut t, &input[at..]));
            a.0.extend(b.0);
            a.1.extend(b.1);
            assert_eq!(a, whole, "split at {at}");
        }
    }

    #[test]
    fn hostile_subnegotiation_is_bounded() {
        let mut t = Telnet::new(SIZE);
        receive(&mut t, &[IAC, DO, TERMINAL_TYPE, IAC, SB, TERMINAL_TYPE, 1]);
        assert_eq!(receive(&mut t, &vec![b'x'; 1 << 20]), (vec![], vec![]));
        assert!(t.sub.len() <= MAX_SUBNEGOTIATION && t.sub.capacity() < 1024);
        // Too long is not the request it starts with.
        assert_eq!(receive(&mut t, &[IAC, SE, b'o']), (b"o".to_vec(), vec![]));
        // One without an end gives way to the next command.
        let cut = [IAC, SB, 1, IAC, WILL, ECHO, b'k'];
        assert_eq!(receive(&mut t, &cut), (b"k".to_vec(), vec![IAC, DO, ECHO]));
    }

    #[test]
    fn binary_keeps_every_byte() {
        let mut t = Telnet::new(SIZE);
        receive(&mut t, &[IAC, WILL, BINARY, IAC, DO, BINARY]);
        assert_eq!(receive(&mut t, b"\r\0\n").0, b"\r\0\n");
        assert_eq!(t.encode(b"a\r\xff"), b"a\r\xff\xff");
    }

    #[test]
    fn typing() {
        let mut t = Telnet::new(SIZE);
        // A server that reads lines: they end with CR LF and are shown here.
        assert_eq!(t.encode(b"a\rb\r\n\xff"), b"a\r\nb\r\n\xff\xff");
        assert_eq!(t.echo(b"ab\x7f\x03\r"), b"ab\x08 \x08\r\n");
        assert_eq!(t.echo(b"\x1b[A"), b"");
        receive(&mut t, &[IAC, WILL, ECHO]);
        assert_eq!(t.encode(b"a\r"), b"a\r\0");
        assert_eq!(t.echo(b"a"), b"");
    }

    #[tokio::test]
    async fn terminal_over_a_stream() {
        let (stream, mut server) = tokio::io::duplex(4096);
        let (session, mut rx) =
            open_telnet_terminal(Box::new(stream), SIZE, FlowOptions::default());
        server.write_all(&[IAC, DO, NAWS]).await.unwrap();
        let mut reply = [0; 13];
        server.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[..3], [IAC, WILL, NAWS]);
        session.resize(TerminalSize { cols: 80, rows: 50 });
        let mut window = [0; 9];
        server.read_exact(&mut window).await.unwrap();
        assert_eq!(window, [IAC, SB, NAWS, 0, 80, 0, 50, IAC, SE]);

        session.write(b"hi").await.unwrap();
        let Some(TerminalOutput::Data(echo)) = rx.recv().await else {
            panic!("no echo");
        };
        assert_eq!(echo, b"hi");
        server.write_all(b"\xff\xffbye").await.unwrap();
        drop(server);
        let mut text = Vec::new();
        let end = loop {
            match rx.recv().await.unwrap() {
                TerminalOutput::Data(d) => text.extend(d),
                TerminalOutput::Event(e) => break e,
            }
        };
        assert_eq!(text, b"\xffbye");
        assert!(matches!(end, TerminalEvent::Exit { code: None }));
        assert!(rx.recv().await.is_none());
        assert!(session.write(b"x").await.is_err());
    }

    #[tokio::test]
    async fn closing_drops_the_connection() {
        let (stream, mut server) = tokio::io::duplex(64);
        let (session, _rx) = open_telnet_terminal(Box::new(stream), SIZE, FlowOptions::default());
        // Even with a server that does not read.
        session.write(&[b'x'; 4096]).await.unwrap();
        session.close();
        let mut rest = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), server.read_to_end(&mut rest))
            .await
            .unwrap()
            .unwrap();
        assert!(rest.len() <= 64);
    }
}
