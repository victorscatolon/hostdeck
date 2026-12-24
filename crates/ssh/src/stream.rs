use bytes::{Buf, BytesMut};
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::runtime::Handle;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

/// Quanto o transporte lê adiante enquanto uma escrita está bloqueada.
const READ_AHEAD: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Transporte: o token derruba leitura e escrita na hora.
    Transport,
    /// Canal: o token diz que a sessão acabou. O que já chegou ainda é lido, e o fim vira erro em vez
    /// de EOF, para que uma queda não pareça um fluxo completo.
    Channel,
}

/// Liga um stream a um token. Sem isso o russh deixa a tarefa da sessão viva se o handshake for
/// abandonado, e a escrita em um canal espera janela para sempre quando a sessão morre.
pub(crate) struct Guarded<S> {
    inner: Option<S>,
    token: CancellationToken,
    cancelled: Pin<Box<WaitForCancellationFutureOwned>>,
    mode: Mode,
    eof: bool,
    ahead: BytesMut,
    /// O canal do russh usa `tokio::spawn` ao ser descartado, o que exige estar em um runtime.
    runtime: Handle,
}

impl<S> Guarded<S> {
    pub fn transport(inner: S, token: CancellationToken) -> Self {
        Self::new(inner, token, Mode::Transport)
    }
    pub fn channel(inner: S, token: CancellationToken) -> Self {
        Self::new(inner, token, Mode::Channel)
    }
    fn new(inner: S, token: CancellationToken, mode: Mode) -> Self {
        Self {
            inner: Some(inner),
            cancelled: Box::pin(token.clone().cancelled_owned()),
            token,
            mode,
            eof: false,
            ahead: BytesMut::new(),
            runtime: Handle::current(),
        }
    }

    /// `true` quando o token já disparou; senão registra o waker.
    fn poll_cancelled(&mut self, cx: &mut Context<'_>) -> bool {
        self.token.is_cancelled() || self.cancelled.as_mut().poll(cx).is_ready()
    }

    fn poll_write_side<T>(
        &mut self,
        cx: &mut Context<'_>,
        op: impl FnOnce(Pin<&mut S>, &mut Context<'_>) -> Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>>
    where
        S: Unpin,
    {
        if self.poll_cancelled(cx) {
            return Poll::Ready(Err(io::ErrorKind::ConnectionReset.into()));
        }
        let Some(inner) = self.inner.as_mut() else {
            return Poll::Ready(Err(io::ErrorKind::NotConnected.into()));
        };
        op(Pin::new(inner), cx)
    }

    /// O russh não lê enquanto escreve. Se o servidor fizer o mesmo (os baseados em russh fazem), os
    /// dois lados enchem os buffers do TCP e esperam para sempre. Ler adiante quebra o impasse.
    fn read_ahead(&mut self, cx: &mut Context<'_>)
    where
        S: AsyncRead + Unpin,
    {
        let Some(inner) = self.inner.as_mut().filter(|_| self.mode == Mode::Transport) else {
            return;
        };
        while !self.eof && self.ahead.len() < READ_AHEAD {
            let mut chunk = [0; 16 * 1024];
            let mut buf = ReadBuf::new(&mut chunk);
            match Pin::new(&mut *inner).poll_read(cx, &mut buf) {
                Poll::Ready(Ok(())) if buf.filled().is_empty() => self.eof = true,
                Poll::Ready(Ok(())) => self.ahead.extend_from_slice(buf.filled()),
                // O erro reaparece na próxima leitura ou escrita.
                Poll::Ready(Err(_)) | Poll::Pending => return,
            }
        }
    }
}

impl<S> Drop for Guarded<S> {
    fn drop(&mut self) {
        let _runtime = self.runtime.enter();
        self.inner.take();
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Guarded<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.mode == Mode::Transport && self.poll_cancelled(cx) {
            return Poll::Ready(Err(io::ErrorKind::ConnectionAborted.into()));
        }
        if !self.ahead.is_empty() {
            let n = self.ahead.len().min(buf.remaining());
            buf.put_slice(&self.ahead[..n]);
            self.ahead.advance(n);
            if self.ahead.is_empty() {
                self.ahead = BytesMut::new();
            }
            return Poll::Ready(Ok(()));
        }
        if self.eof || buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        let before = buf.filled().len();
        let Some(inner) = self.inner.as_mut() else {
            return Poll::Ready(Ok(()));
        };
        let result = Pin::new(inner).poll_read(cx, buf);
        if self.mode == Mode::Channel
            && matches!(result, Poll::Ready(Ok(())))
            && buf.filled().len() == before
        {
            if self.token.is_cancelled() {
                return Poll::Ready(Err(io::ErrorKind::ConnectionReset.into()));
            }
            self.eof = true;
        }
        result
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for Guarded<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        // O escritor do russh trata buffer vazio como erro.
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let result = self.poll_write_side(cx, |s, cx| s.poll_write(cx, buf));
        if result.is_pending() {
            self.read_ahead(cx);
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.poll_write_side(cx, |s, cx| s.poll_flush(cx))
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.poll_write_side(cx, |s, cx| s.poll_shutdown(cx))
    }
}

/// Conta os bytes que passam pelo lado remoto de um túnel.
pub(crate) struct Counted<'a, S> {
    pub inner: S,
    pub read: &'a AtomicU64,
    pub written: &'a AtomicU64,
}

impl<S: AsyncRead + Unpin> AsyncRead for Counted<'_, S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, buf);
        self.read
            .fetch_add((buf.filled().len() - before) as u64, Ordering::Relaxed);
        result
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Counted<'_, S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = &result {
            self.written.fetch_add(*n as u64, Ordering::Relaxed);
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
