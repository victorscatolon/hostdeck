//! Cenários que o contêiner não oferece, contra um servidor russh no próprio processo.
// As funções de apoio ficam fora de `#[test]`, onde o clippy não aplica a exceção dos testes.
#![allow(clippy::unwrap_used, clippy::panic)]
mod common;
use common::*;
use hostdeck_core::ssh::*;
use hostdeck_core::{ErrorCode, Secret};
use hostdeck_ssh::*;
use russh::keys::{Algorithm, PrivateKey, key::safe_rng};
use russh::server::{self, Auth, ChannelOpenHandle, Msg, Response, Session};
use russh::{Channel, ChannelId, MethodKind, MethodSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

/// Exige senha e, depois, um código. Executa um eco.
#[derive(Default)]
struct TwoFactor {
    password_ok: bool,
    channel: Option<Channel<Msg>>,
}

fn next(method: MethodKind, partial_success: bool) -> Auth {
    Auth::Reject {
        proceed_with_methods: Some(MethodSet::from(&[method][..])),
        partial_success,
    }
}

impl server::Handler for TwoFactor {
    type Error = russh::Error;
    async fn auth_none(&mut self, _: &str) -> Result<Auth, russh::Error> {
        Ok(next(MethodKind::Password, false))
    }
    async fn auth_password(&mut self, _: &str, password: &str) -> Result<Auth, russh::Error> {
        self.password_ok = password == PASSWORD;
        Ok(if self.password_ok {
            next(MethodKind::KeyboardInteractive, true)
        } else {
            next(MethodKind::Password, false)
        })
    }
    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _: &str,
        _: &str,
        response: Option<Response<'a>>,
    ) -> Result<Auth, russh::Error> {
        let Some(mut response) = response else {
            return Ok(Auth::Partial {
                name: "2FA".into(),
                instructions: "Digite o código".into(),
                prompts: vec![("Verification code: ".into(), false)].into(),
            });
        };
        let ok = self.password_ok && response.next().is_some_and(|r| &r[..] == b"123456");
        Ok(if ok {
            Auth::Accept
        } else {
            next(MethodKind::KeyboardInteractive, false)
        })
    }
    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), russh::Error> {
        self.channel = Some(channel);
        reply.accept().await;
        Ok(())
    }
    async fn exec_request(
        &mut self,
        id: ChannelId,
        _: &[u8],
        session: &mut Session,
    ) -> Result<(), russh::Error> {
        session.channel_success(id)?;
        let (mut r, mut w) = tokio::io::split(self.channel.take().unwrap().into_stream());
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut r, &mut w).await;
            let _ = tokio::io::AsyncWriteExt::shutdown(&mut w).await;
        });
        Ok(())
    }
}

async fn serve() -> u16 {
    let mut config = server::Config::default();
    config.keys = vec![PrivateKey::random(&mut safe_rng(), Algorithm::Ed25519).unwrap()];
    config.auth_rejection_time = Duration::from_millis(10);
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            stream.set_nodelay(true).unwrap();
            let config = config.clone();
            tokio::spawn(async move {
                if let Ok(session) = server::run_stream(config, stream, TwoFactor::default()).await
                {
                    let _ = session.await;
                }
            });
        }
    });
    port
}

fn two_factor() -> Vec<SshAuth> {
    // Fora de ordem de propósito: a chave não serve e o código só é aceito depois da senha.
    let mut auth = vec![test_key(), SshAuth::KeyboardInteractive];
    auth.extend(password());
    auth
}

#[tokio::test]
async fn partial_success_continues_with_the_next_factor() {
    let port = serve().await;
    let (m, d) = manager();
    d.answers.lock().unwrap().push(Secret::new("123456"));
    connect(&m, target(port, two_factor())).await.unwrap();
    let prompts = d.prompts.lock().unwrap();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].instructions, "Digite o código");
}

#[tokio::test]
async fn wrong_code_is_asked_again_and_then_fails() {
    let port = serve().await;
    let (m, d) = manager();
    d.answers.lock().unwrap().push(Secret::new("000000"));
    let e = connect(&m, target(port, two_factor())).await.err().unwrap();
    assert_eq!(e.code, ErrorCode::AuthFailed);
    assert_eq!(e.detail.as_deref(), Some("keyboard-interactive"));
    assert_eq!(d.prompts.lock().unwrap().len(), 3);
    assert!(!e.message.contains("000000"));
}

/// Entrada e saída cheias ao mesmo tempo, muito além da janela do canal.
#[tokio::test(flavor = "multi_thread")]
async fn bidirectional_bulk_is_intact() {
    let port = serve().await;
    let (m, d) = manager();
    d.answers.lock().unwrap().push(Secret::new("123456"));
    let c = connect(&m, target(port, two_factor())).await.unwrap();
    let data: Vec<u8> = (0..32_000_000u32).map(|i| (i % 251) as u8).collect();
    let start = Instant::now();
    let out = exec_collect(
        &c,
        "eco",
        ExecOptions {
            stdin: data.clone(),
            max_output: data.len(),
            ..ExecOptions::default()
        },
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(out.stdout == data);
    println!(
        "eco em processo: {:.0} MB/s em cada sentido",
        32.0 / start.elapsed().as_secs_f64()
    );
}

/// Um servidor mudo não pode prender a conexão, e desistir precisa fechar o socket.
#[tokio::test]
async fn silent_server_times_out_and_leaves_nothing_behind() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let options = SshOptions {
        handshake_timeout: Duration::from_millis(500),
        ..SshOptions::default()
    };
    let m = SshManager::with_options(Arc::new(Delegate::default()), options);
    let (result, socket) = tokio::join!(connect(&m, target(port, password())), listener.accept());
    assert_eq!(result.err().unwrap().code, ErrorCode::Timeout);
    let mut rest = Vec::new();
    // Se a tarefa do russh ficasse órfã, o socket não fecharia.
    let _ = within(
        5,
        "socket fechado",
        socket.unwrap().0.read_to_end(&mut rest),
    )
    .await;
    assert!(rest.starts_with(b"SSH-2.0-Hostdeck"));
    assert!(m.connections().is_empty());
}

/// O mesmo vale quando o abandono acontece com a troca de chaves já em curso.
#[tokio::test]
async fn abandoning_a_host_key_question_closes_the_session() {
    let port = serve().await;
    let proxy = Proxy::new(port).await;
    let (m, d) = manager();
    d.confirm_delay_ms
        .store(60_000, std::sync::atomic::Ordering::Relaxed);
    let before = tokio::runtime::Handle::current()
        .metrics()
        .num_alive_tasks();
    let t = target(proxy.port, password());
    let r = tokio::time::timeout(Duration::from_millis(500), connect(&m, t)).await;
    assert!(r.is_err());
    within(5, "tarefas encerradas", async {
        while tokio::runtime::Handle::current()
            .metrics()
            .num_alive_tasks()
            > before
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

#[tokio::test]
async fn refused_connection_is_a_network_error() {
    let (m, _) = manager();
    let e = connect(&m, target(1, password())).await.err().unwrap();
    assert_eq!(e.code, ErrorCode::Network);
    let mut t = target(22, password());
    t.address = "nao-existe.invalid".into();
    let e = connect(&m, t).await.err().unwrap();
    assert_eq!(e.code, ErrorCode::Network);
}
