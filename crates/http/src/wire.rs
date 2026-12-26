//! `hyper` lowercases the headers and groups the repeated ones. This layer below it puts the head of
//! an HTTP/1.1 request on the wire exactly as written, and keeps the one of the response as it came.
use portopus_core::api::ApiHeader;
use portopus_core::ssh::BoxStream;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, ready};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

const MAX_HEAD: usize = 1 << 20;

#[derive(Default)]
struct State {
    /// Takes the place of the next head `hyper` writes.
    replacement: Option<Vec<u8>>,
    /// Start of that head, until it is complete.
    dropped: Vec<u8>,
    /// Accepted from `hyper` and not written yet.
    pending: Vec<u8>,
    written: usize,
    /// Bytes received while the head of the response is not complete.
    receiving: Option<Vec<u8>>,
    head: Option<RawHead>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct RawHead {
    pub status_text: String,
    pub headers: Vec<ApiHeader>,
}

#[derive(Clone, Default)]
pub(crate) struct Wire(Arc<Mutex<State>>);

impl Wire {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `head`: from the request line to the empty line.
    pub fn next(&self, head: Vec<u8>) {
        let mut state = self.state();
        state.replacement = Some(head);
        state.dropped.clear();
        state.receiving = Some(Vec::new());
        state.head = None;
    }

    pub fn take_head(&self) -> Option<RawHead> {
        self.state().head.take()
    }

    pub fn wrap(&self, stream: BoxStream) -> WireStream {
        WireStream {
            stream,
            wire: self.clone(),
        }
    }
}

pub(crate) struct WireStream {
    stream: BoxStream,
    wire: Wire,
}

impl WireStream {
    fn drain(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let mut state = self.wire.state();
        while state.written < state.pending.len() {
            let sent =
                ready!(Pin::new(&mut self.stream).poll_write(cx, &state.pending[state.written..]))?;
            if sent == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            state.written += sent;
        }
        state.pending = Vec::new();
        state.written = 0;
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for WireStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        ready!(this.drain(cx))?;
        {
            let mut state = this.wire.state();
            if state.replacement.is_none() {
                drop(state);
                return Pin::new(&mut this.stream).poll_write(cx, buf);
            }
            let from = state.dropped.len().saturating_sub(3);
            state.dropped.extend_from_slice(buf);
            if let Some(end) = find(&state.dropped[from..], b"\r\n\r\n") {
                let rest = state.dropped.split_off(from + end + 4);
                state.dropped.clear();
                let mut out = state.replacement.take().unwrap_or_default();
                out.extend(rest);
                state.pending = out;
                state.written = 0;
            }
        }
        if let Poll::Ready(Err(e)) = this.drain(cx) {
            return Poll::Ready(Err(e));
        }
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.drain(cx))?;
        Pin::new(&mut this.stream).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.drain(cx))?;
        Pin::new(&mut this.stream).poll_shutdown(cx)
    }
}

impl AsyncRead for WireStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        ready!(Pin::new(&mut this.stream).poll_read(cx, buf))?;
        let mut state = this.wire.state();
        if let Some(mut received) = state.receiving.take() {
            received.extend_from_slice(&buf.filled()[before..]);
            loop {
                let Some(end) = head_end(&received) else {
                    if received.len() < MAX_HEAD {
                        state.receiving = Some(received);
                    }
                    break;
                };
                let (informational, head) = parse(&received[..end]);
                if informational {
                    received.drain(..end);
                    continue;
                }
                state.head = Some(head);
                break;
            }
        }
        Poll::Ready(Ok(()))
    }
}

fn find(data: &[u8], what: &[u8]) -> Option<usize> {
    data.windows(what.len()).position(|w| w == what)
}

fn head_end(data: &[u8]) -> Option<usize> {
    let strict = find(data, b"\r\n\r\n").map(|i| i + 4);
    let loose = find(data, b"\n\n").map(|i| i + 2);
    match (strict, loose) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Headers are UTF-8 in practice and Latin-1 by the letter.
pub(crate) fn text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

fn parse(head: &[u8]) -> (bool, RawHead) {
    let mut lines = head
        .split(|b| *b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l));
    let status = text(lines.next().unwrap_or_default());
    let mut words = status.splitn(3, ' ').skip(1);
    let code = words.next().unwrap_or_default();
    let mut out = RawHead {
        status_text: words.next().unwrap_or_default().trim().to_owned(),
        headers: Vec::new(),
    };
    for line in lines.filter(|l| !l.is_empty()) {
        match (line[0], out.headers.last_mut()) {
            // Continuation of the previous line, from old servers.
            (b' ' | b'\t', Some(last)) => {
                last.value.push(' ');
                last.value.push_str(text(line).trim());
            }
            _ => {
                let line = text(line);
                if let Some((name, value)) = line.split_once(':') {
                    out.headers.push(ApiHeader {
                        name: name.trim().to_owned(),
                        value: value.trim().to_owned(),
                    });
                }
            }
        }
    }
    (code.starts_with('1') && code != "101", out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn replaces_the_head_even_in_pieces() {
        let (near, mut far) = tokio::io::duplex(7);
        let wire = Wire::default();
        let mut stream = wire.wrap(Box::new(near));
        wire.next(b"GET /raw HTTP/1.1\r\nX-One: 1\r\n\r\n".to_vec());
        let writer = tokio::spawn(async move {
            for piece in ["GET / HTTP/1.1\r\nx-one: 1\r", "\n\r", "\nbody", " more"] {
                stream.write_all(piece.as_bytes()).await.unwrap();
            }
            stream.shutdown().await.unwrap();
        });
        let mut got = String::new();
        far.read_to_string(&mut got).await.unwrap();
        writer.await.unwrap();
        assert_eq!(got, "GET /raw HTTP/1.1\r\nX-One: 1\r\n\r\nbody more");
    }

    #[tokio::test]
    async fn keeps_the_head_received() {
        let (near, mut far) = tokio::io::duplex(1024);
        let wire = Wire::default();
        let mut stream = wire.wrap(Box::new(near));
        wire.next(Vec::new());
        far.write_all(
            b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 299 Very Odd\r\nX-A: 1\r\nx-B: caf\xe9\r\n folded\r\nX-A: 2\r\n\r\nbody: no",
        )
        .await
        .unwrap();
        drop(far);
        let mut all = Vec::new();
        stream.read_to_end(&mut all).await.unwrap();
        let head = wire.take_head().unwrap();
        assert_eq!(head.status_text, "Very Odd");
        let headers: Vec<_> = head.headers.iter().map(|h| (&*h.name, &*h.value)).collect();
        assert_eq!(
            headers,
            [("X-A", "1"), ("x-B", "café folded"), ("X-A", "2")]
        );
    }
}
