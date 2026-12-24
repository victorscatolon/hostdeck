//! `SshChannels` mínimo sobre `russh`, só para os testes.
use async_trait::async_trait;
use hostdeck_core::ssh::{BoxStream, RemoteProcess, SshChannels};
use hostdeck_core::{Error, Result};
use russh::client::{self, Handle};
use russh::{ChannelMsg, Disconnect};
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio::sync::oneshot;

pub struct Trust;
impl client::Handler for Trust {
    type Error = russh::Error;
    async fn check_server_key(
        &mut self,
        _: &russh::keys::PublicKeyOrCertificate,
    ) -> std::result::Result<bool, russh::Error> {
        Ok(true)
    }
}

pub struct Ssh(Handle<Trust>);

/// `HOSTDECK_TEST_SSH_PORT` troca o servidor quando o do compose não tem as ferramentas.
pub async fn connect() -> Arc<Ssh> {
    let port = std::env::var("HOSTDECK_TEST_SSH_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(42022);
    let mut handle = client::connect(
        Arc::new(client::Config::default()),
        ("127.0.0.1", port),
        Trust,
    )
    .await
    .unwrap();
    assert!(
        handle
            .authenticate_password("deck", "deck-test")
            .await
            .unwrap()
            .success()
    );
    Arc::new(Ssh(handle))
}

impl Ssh {
    pub async fn output(&self, command: &str) -> String {
        use tokio::io::AsyncReadExt;
        let mut p = self.exec(command).await.unwrap();
        let mut out = String::new();
        p.stdout.read_to_string(&mut out).await.unwrap();
        out
    }
    pub async fn disconnect(&self) {
        let _ = self.0.disconnect(Disconnect::ByApplication, "", "").await;
    }
}

fn failed(e: russh::Error) -> Error {
    Error::internal(e.to_string())
}

#[async_trait]
impl SshChannels for Ssh {
    async fn open_subsystem(&self, _: &str) -> Result<BoxStream> {
        Err(Error::internal("não usado"))
    }
    async fn open_tcp(&self, _: &str, _: u16) -> Result<BoxStream> {
        Err(Error::internal("não usado"))
    }
    async fn exec(&self, command: &str) -> Result<RemoteProcess> {
        let channel = self.0.channel_open_session().await.map_err(failed)?;
        channel.exec(true, command).await.map_err(failed)?;
        let (mut read, write) = channel.split();
        let stdin = Box::new(write.make_writer());
        let (stdout, mut out) = tokio::io::duplex(256 * 1024);
        let (stderr, mut err) = tokio::io::duplex(64 * 1024);
        let (mut done, exit) = oneshot::channel();
        tokio::spawn(async move {
            let mut code = None;
            loop {
                let message = tokio::select! {
                    m = read.wait() => m,
                    () = done.closed() => break,
                };
                match message {
                    Some(ChannelMsg::Data { data }) => {
                        if out.write_all(&data).await.is_err() && code.is_none() {
                            break;
                        }
                    }
                    Some(ChannelMsg::ExtendedData { data, .. }) => {
                        let _ = err.write_all(&data).await;
                    }
                    Some(ChannelMsg::ExitStatus { exit_status }) => code = Some(exit_status),
                    Some(_) => {}
                    None => break,
                }
            }
            let _ = write.close().await;
            let _ = done.send(code);
        });
        Ok(RemoteProcess {
            stdin,
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
            exit,
        })
    }
}
