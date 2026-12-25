//! Lines of the log of a container, from the bytes of the API.
use crate::api::{Api, name};
use crate::wire::millis;
use hostdeck_core::Result;
use hostdeck_core::containers::{ContainerLogLine, ContainerStream};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// What does not fit is left out of the line.
const MAX_LINE: usize = 64 * 1024;
const MAX_BATCH: usize = 500;
const MAX_BATCH_BYTES: usize = 256 * 1024;
/// Long enough to group a burst, short enough not to be seen.
const LINGER: Duration = Duration::from_millis(40);
/// "2026-12-25T08:12:28.008882788Z " and the longest zone.
const MAX_TIME: usize = 40;

#[derive(Default)]
struct Pending {
    time: Option<u64>,
    text: Vec<u8>,
    cut: bool,
    /// Something arrived for this line, even if it has no text.
    open: bool,
    /// Beginning of a chunk that may be a time split in two.
    head: Vec<u8>,
    /// The next bytes begin with a time.
    timed: bool,
}

impl Pending {
    /// Beginning of a line, or of another part of a long one: both carry a time.
    fn begin(&mut self) {
        self.timed = true;
    }

    fn push(&mut self, mut bytes: &[u8]) {
        self.open = true;
        if self.timed {
            let space = bytes.iter().position(|b| *b == b' ');
            let taken = space.map_or(bytes.len(), |at| at + 1);
            self.head.extend(&bytes[..taken]);
            bytes = &bytes[taken..];
            if space.is_none() && self.head.len() < MAX_TIME {
                return;
            }
            self.resolve();
        }
        self.add(bytes);
    }

    fn resolve(&mut self) {
        self.timed = false;
        let head = std::mem::take(&mut self.head);
        let time = std::str::from_utf8(&head)
            .ok()
            .and_then(|t| millis(t.trim_end_matches(' ')));
        match time {
            Some(time) => {
                self.time.get_or_insert(time);
            }
            None => self.add(&head),
        }
    }

    fn add(&mut self, bytes: &[u8]) {
        let room = MAX_LINE - self.text.len();
        self.cut |= bytes.len() > room;
        self.text.extend(bytes.iter().take(room));
    }

    fn end(&mut self, stream: ContainerStream) -> Option<ContainerLogLine> {
        if !self.head.is_empty() {
            self.resolve();
        }
        let mut line = std::mem::take(self);
        if !line.open {
            return None;
        }
        // A terminal ends its lines with both characters.
        if line.text.last() == Some(&b'\r') {
            line.text.pop();
        }
        // Only now, so that a character split between two chunks is whole.
        let mut text = String::from_utf8_lossy(&line.text).into_owned();
        if line.cut {
            text.push('…');
        }
        Some(ContainerLogLine {
            stream,
            time: line.time,
            text,
        })
    }
}

/// Without a terminal, the output comes in frames: stream, three zeros, length and content.
pub(crate) struct Decoder {
    framed: bool,
    header: Vec<u8>,
    left: usize,
    stream: ContainerStream,
    out: Pending,
    err: Pending,
}

impl Decoder {
    pub fn new(tty: bool) -> Self {
        let mut decoder = Self {
            framed: !tty,
            header: Vec::new(),
            left: 0,
            stream: ContainerStream::Stdout,
            out: Pending::default(),
            err: Pending::default(),
        };
        decoder.out.begin();
        decoder
    }

    fn pending(&mut self) -> &mut Pending {
        match self.stream {
            ContainerStream::Stdout => &mut self.out,
            ContainerStream::Stderr => &mut self.err,
        }
    }

    pub fn push(&mut self, mut bytes: &[u8], lines: &mut Vec<ContainerLogLine>) {
        if !self.framed {
            return self.content(bytes, lines);
        }
        while !bytes.is_empty() {
            if self.left == 0 {
                let missing = (8 - self.header.len()).min(bytes.len());
                self.header.extend(&bytes[..missing]);
                bytes = &bytes[missing..];
                let [stream, _, _, _, a, b, c, d] = self.header[..] else {
                    return;
                };
                self.header.clear();
                self.stream = if stream == 2 {
                    ContainerStream::Stderr
                } else {
                    ContainerStream::Stdout
                };
                self.left = usize::try_from(u32::from_be_bytes([a, b, c, d])).unwrap_or(0);
                self.pending().begin();
            }
            let taken = self.left.min(bytes.len());
            self.left -= taken;
            self.content(&bytes[..taken], lines);
            bytes = &bytes[taken..];
        }
    }

    fn content(&mut self, mut bytes: &[u8], lines: &mut Vec<ContainerLogLine>) {
        let stream = self.stream;
        let pending = self.pending();
        while let Some(at) = bytes.iter().position(|b| *b == b'\n') {
            pending.push(&bytes[..at]);
            lines.extend(pending.end(stream));
            pending.begin();
            bytes = &bytes[at + 1..];
        }
        if !bytes.is_empty() {
            pending.push(bytes);
        }
    }

    /// What was left without a line break.
    pub fn finish(&mut self, lines: &mut Vec<ContainerLogLine>) {
        lines.extend(self.out.end(ContainerStream::Stdout));
        lines.extend(self.err.end(ContainerStream::Stderr));
    }
}

pub(crate) async fn follow(
    api: &Api,
    id: &str,
    tail: u32,
    sender: &mpsc::Sender<Vec<ContainerLogLine>>,
    cancel: &CancellationToken,
) -> Result<()> {
    let tty = api.inspect(id, cancel).await?.config.tty;
    let path = format!(
        "/containers/{}/logs?stdout=1&stderr=1&follow=1&timestamps=1&tail={tail}",
        name(id)?
    );
    let mut reply = api.stream(&path, cancel).await?;
    let mut decoder = Decoder::new(tty);
    let mut batch = Vec::new();
    let mut due = Instant::now();
    let mut open = true;
    while open {
        let was_empty = batch.is_empty();
        tokio::select! {
            chunk = reply.chunk() => match chunk? {
                Some(bytes) => {
                    decoder.push(&bytes, &mut batch);
                    if was_empty {
                        due = Instant::now() + LINGER;
                    }
                }
                None => {
                    decoder.finish(&mut batch);
                    open = false;
                }
            },
            () = tokio::time::sleep_until(due), if !was_empty => {}
        }
        // The next chunk is only read after this one is delivered: a slow receiver slows the
        // engine down instead of filling the memory.
        let full = batch.len() >= MAX_BATCH
            || batch.iter().map(|l| l.text.len()).sum::<usize>() >= MAX_BATCH_BYTES;
        if !batch.is_empty() && (full || !open || Instant::now() >= due) {
            while !batch.is_empty() {
                let rest = batch.split_off(batch.len().min(MAX_BATCH));
                let now = std::mem::replace(&mut batch, rest);
                if sender.send(now).await.is_err() {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(stream: u8, text: &str) -> Vec<u8> {
        let length = u32::try_from(text.len()).unwrap().to_be_bytes();
        [&[stream, 0, 0, 0], &length[..], text.as_bytes()].concat()
    }

    fn decode(tty: bool, bytes: &[u8], step: usize) -> Vec<(ContainerStream, Option<u64>, String)> {
        let mut decoder = Decoder::new(tty);
        let mut lines = Vec::new();
        for chunk in bytes.chunks(step) {
            decoder.push(chunk, &mut lines);
        }
        decoder.finish(&mut lines);
        lines
            .into_iter()
            .map(|l| (l.stream, l.time, l.text))
            .collect()
    }

    const T1: &str = "2026-12-25T08:12:28.008882788Z";
    const T2: &str = "2026-12-25T08:12:29.5-03:00";
    const M1: Option<u64> = Some(1_798_186_348_008);
    const M2: Option<u64> = Some(1_798_197_149_500);

    #[test]
    fn frames_split_anywhere_give_the_same_lines() {
        let bytes = [
            frame(1, &format!("{T1} olá ação\n")),
            frame(2, &format!("{T2} bad\r\n")),
            // Parts of a long line, with another stream in the middle.
            frame(1, &format!("{T1} part one,")),
            frame(2, &format!("{T2} \n")),
            frame(1, &format!("{T2} part two\n{T1} last")),
        ]
        .concat();
        use ContainerStream::{Stderr, Stdout};
        let expected = [
            (Stdout, M1, "olá ação"),
            (Stderr, M2, "bad"),
            (Stderr, M2, ""),
            (Stdout, M1, "part one,part two"),
            (Stdout, M1, "last"),
        ]
        .map(|(s, t, l)| (s, t, l.to_owned()));
        for step in 1..bytes.len() + 1 {
            assert_eq!(decode(false, &bytes, step), expected, "in chunks of {step}");
        }
    }

    #[test]
    fn a_terminal_has_no_frames() {
        let text = format!("{T1} \u{1b}[31ma\u{1b}[0m\r\nno time here\r\n\r\n{T2} é");
        let expected = [
            (M1, "\u{1b}[31ma\u{1b}[0m"),
            (None, "no time here"),
            (None, ""),
            (M2, "é"),
        ]
        .map(|(t, l)| (ContainerStream::Stdout, t, l.to_owned()));
        for step in 1..text.len() + 1 {
            assert_eq!(decode(true, text.as_bytes(), step), expected, "{step}");
        }
    }

    #[test]
    fn an_endless_line_does_not_fill_the_memory() {
        let mut decoder = Decoder::new(true);
        let mut lines = Vec::new();
        for _ in 0..1000 {
            decoder.push(&[b'x'; 1024], &mut lines);
        }
        assert!(decoder.out.text.len() <= MAX_LINE && lines.is_empty());
        decoder.push(b"\nnext\n", &mut lines);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].text.ends_with("x…"));
        assert_eq!(lines[1].text, "next");
        assert!(decode(true, b"", 1).is_empty());
    }
}
