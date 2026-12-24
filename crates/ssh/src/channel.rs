use crate::error::{connection_lost, from_russh};
use bytes::Bytes;
use hostdeck_core::{Error, ErrorCode, Result};
use russh::client::Msg;
use russh::{Channel, ChannelMsg, ChannelReadHalf, ChannelWriteHalf};
use std::collections::VecDeque;
use std::sync::Arc;
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;

/// Canal aberto que se fecha no servidor ao ser descartado, em qualquer etapa.
pub(crate) struct OpenChannel {
    channel: Option<Channel<Msg>>,
    early: VecDeque<ChannelMsg>,
    pub closed: CancellationToken,
    runtime: Handle,
}

impl OpenChannel {
    pub fn new(channel: Channel<Msg>, closed: CancellationToken) -> Self {
        Self {
            channel: Some(channel),
            early: VecDeque::new(),
            closed,
            runtime: Handle::current(),
        }
    }

    pub fn get(&self) -> Result<&Channel<Msg>> {
        self.channel.as_ref().ok_or_else(connection_lost)
    }

    /// Espera a resposta de um pedido feito com `want_reply`.
    pub async fn expect_success(&mut self, what: &str) -> Result<()> {
        let channel = self.channel.as_mut().ok_or_else(connection_lost)?;
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Success) => return Ok(()),
                Some(ChannelMsg::Failure) => {
                    return Err(Error::new(
                        ErrorCode::Unsupported,
                        format!("the server refused: {what}"),
                    ));
                }
                Some(ChannelMsg::Close) | None => {
                    return Err(if self.closed.is_cancelled() {
                        connection_lost()
                    } else {
                        Error::new(
                            ErrorCode::Network,
                            format!("the server closed the channel during: {what}"),
                        )
                    });
                }
                Some(
                    msg @ (ChannelMsg::Data { .. }
                    | ChannelMsg::ExtendedData { .. }
                    | ChannelMsg::Eof
                    | ChannelMsg::ExitStatus { .. }
                    | ChannelMsg::ExitSignal { .. }),
                ) => self.early.push_back(msg),
                Some(_) => {}
            }
        }
    }

    pub fn into_channel(mut self) -> Result<Channel<Msg>> {
        self.channel.take().ok_or_else(connection_lost)
    }

    pub fn split(mut self) -> Result<(ChannelReader, ChannelWriter)> {
        let (read, write) = self.channel.take().ok_or_else(connection_lost)?.split();
        Ok((
            ChannelReader {
                early: std::mem::take(&mut self.early),
                read,
            },
            ChannelWriter {
                write: Arc::new(write),
                runtime: self.runtime.clone(),
            },
        ))
    }
}

impl Drop for OpenChannel {
    fn drop(&mut self) {
        if let Some(channel) = self.channel.take() {
            self.runtime.spawn(async move {
                let _ = channel.close().await;
            });
        }
    }
}

pub(crate) struct ChannelReader {
    early: VecDeque<ChannelMsg>,
    read: ChannelReadHalf,
}

impl ChannelReader {
    pub async fn next(&mut self) -> Option<ChannelMsg> {
        match self.early.pop_front() {
            Some(msg) => Some(msg),
            None => self.read.wait().await,
        }
    }
}

/// Fecha o canal ao ser descartado.
pub(crate) struct ChannelWriter {
    pub write: Arc<ChannelWriteHalf<Msg>>,
    pub runtime: Handle,
}

impl ChannelWriter {
    pub async fn data(&self, data: impl Into<Bytes>) -> Result<()> {
        self.write.data_bytes(data).await.map_err(from_russh)
    }
}

impl Drop for ChannelWriter {
    fn drop(&mut self) {
        let write = self.write.clone();
        self.runtime.spawn(async move {
            let _ = write.close().await;
        });
    }
}
