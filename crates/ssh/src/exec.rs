use crate::channel::{ChannelReader, ChannelWriter};
use crate::error::{from_russh, timeout};
use crate::session::Session;
use crate::stream::Guarded;
use bytes::Bytes;
use hostdeck_core::ssh::{RemoteProcess, SshChannels};
use hostdeck_core::{Error, Result};
use russh::client::Msg;
use russh::{ChannelMsg, ChannelWriteHalf, Sig};
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, Empty, Join, empty, join};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use tokio_util::io::StreamReader;
use tokio_util::sync::CancellationToken;

type Chunk = io::Result<Bytes>;

pub(crate) async fn start(session: &Arc<Session>, command: &str) -> Result<RemoteProcess> {
    let mut channel = session.open_session().await?;
    channel
        .get()?
        .exec(true, command)
        .await
        .map_err(from_russh)?;
    channel.expect_success("running a command").await?;
    let (reader, writer) = channel.split()?;
    let (out_tx, stdout) = pipe();
    let (err_tx, stderr) = pipe();
    let (exit_tx, exit) = oneshot::channel();
    let stdin = Stdin {
        inner: Guarded::channel(
            join(empty(), Box::pin(writer.write.make_writer())),
            session.closed.clone(),
        ),
        write: writer.write.clone(),
        runtime: writer.runtime.clone(),
        eof_sent: false,
    };
    tokio::spawn(pump(
        reader,
        writer,
        [Some(out_tx), Some(err_tx)],
        exit_tx,
        session.closed.clone(),
    ));
    Ok(RemoteProcess {
        stdin: Box::new(stdin),
        stdout,
        stderr,
        exit,
    })
}

/// Fila curta: quando o consumidor não lê, a janela do canal deixa de ser devolvida e o servidor para.
fn pipe() -> (mpsc::Sender<Chunk>, Box<dyn AsyncRead + Unpin + Send>) {
    let (tx, mut rx) = mpsc::channel::<Chunk>(2);
    let stream = futures::stream::poll_fn(move |cx| rx.poll_recv(cx));
    (tx, Box::new(StreamReader::new(stream)))
}

/// Fechar a escrita, explicitamente ou por descarte, manda EOF ao processo.
struct Stdin {
    inner: Guarded<Join<Empty, Pin<Box<dyn AsyncWrite + Send>>>>,
    write: Arc<ChannelWriteHalf<Msg>>,
    runtime: Handle,
    eof_sent: bool,
}

impl AsyncWrite for Stdin {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.eof_sent {
            return Poll::Ready(Ok(()));
        }
        let result = Pin::new(&mut self.inner).poll_shutdown(cx);
        self.eof_sent = result.is_ready();
        result
    }
}

impl Drop for Stdin {
    fn drop(&mut self) {
        if !self.eof_sent {
            let write = self.write.clone();
            self.runtime.spawn(async move {
                let _ = write.eof().await;
            });
        }
    }
}

async fn abandoned(
    outputs: &[Option<mpsc::Sender<Chunk>>; 2],
    exit: &mut oneshot::Sender<Option<u32>>,
) {
    for tx in outputs.iter().flatten() {
        tx.closed().await;
    }
    exit.closed().await;
}

async fn pump(
    mut reader: ChannelReader,
    writer: ChannelWriter,
    mut outputs: [Option<mpsc::Sender<Chunk>>; 2],
    mut exit: oneshot::Sender<Option<u32>>,
    closed: CancellationToken,
) {
    let mut code = None;
    let mut finished = false;
    loop {
        let msg = tokio::select! {
            msg = reader.next() => msg,
            () = abandoned(&outputs, &mut exit) => {
                if !finished {
                    // Fechar o canal sozinho não encerra um processo que não escreve nem lê.
                    let _ = writer.write.signal(Sig::TERM).await;
                }
                return;
            }
        };
        match msg {
            // Com o leitor descartado a saída é jogada fora, para o processo não travar.
            Some(ChannelMsg::Data { data }) => send(&outputs[0], data).await,
            Some(ChannelMsg::ExtendedData { data, ext: 1 }) => send(&outputs[1], data).await,
            Some(ChannelMsg::ExitStatus { exit_status }) => {
                code = Some(exit_status);
                finished = true;
            }
            Some(ChannelMsg::ExitSignal { .. }) => finished = true,
            Some(ChannelMsg::Eof) => {
                outputs = [None, None];
                finished = true;
            }
            Some(ChannelMsg::Close) => break,
            None => {
                if closed.is_cancelled() {
                    for tx in outputs.iter().flatten() {
                        let _ = tx.send(Err(io::ErrorKind::ConnectionReset.into())).await;
                    }
                }
                break;
            }
            Some(_) => {}
        }
    }
    let _ = exit.send(code);
}

async fn send(tx: &Option<mpsc::Sender<Chunk>>, data: Bytes) {
    if let Some(tx) = tx {
        let _ = tx.send(Ok(data)).await;
    }
}

#[derive(Debug, Clone)]
pub struct ExecOptions {
    /// Enviado ao processo antes de fechar a entrada.
    pub stdin: Vec<u8>,
    /// Limite somado de stdout e stderr. Ao atingi-lo o processo é encerrado.
    pub max_output: usize,
    pub timeout: Duration,
}

impl Default for ExecOptions {
    fn default() -> Self {
        Self {
            stdin: Vec::new(),
            max_output: 1024 * 1024,
            timeout: Duration::from_secs(60),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ExecOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// `None` se o processo foi encerrado por sinal, pelo limite de saída ou por queda da conexão.
    pub exit_code: Option<u32>,
    pub truncated: bool,
}

/// Executa e recolhe a saída, com limite de tamanho e de tempo.
pub async fn exec_collect(
    channels: &dyn SshChannels,
    command: &str,
    options: ExecOptions,
    cancel: &CancellationToken,
) -> Result<ExecOutput> {
    let run = async {
        let RemoteProcess {
            mut stdin,
            mut stdout,
            mut stderr,
            exit,
        } = channels.exec(command).await?;
        let input = options.stdin;
        // Concorrente com a leitura: um processo que ecoa a entrada travaria os dois lados.
        let feed = async move {
            // O processo pode sair sem ler tudo; isso não é erro da execução.
            let _ = stdin.write_all(&input).await;
            let _ = stdin.shutdown().await;
            drop(stdin);
            std::future::pending::<()>().await;
        };
        let collect = async {
            let mut output = ExecOutput::default();
            let (mut a, mut b) = (vec![0; 32 * 1024], vec![0; 32 * 1024]);
            let (mut out_open, mut err_open) = (true, true);
            while out_open || err_open {
                let room = options.max_output - output.stdout.len() - output.stderr.len();
                let (n, chunk, target, open) = tokio::select! {
                    r = stdout.read(&mut a), if out_open => (r?, &a, &mut output.stdout, &mut out_open),
                    r = stderr.read(&mut b), if err_open => (r?, &b, &mut output.stderr, &mut err_open),
                };
                *open = n > 0;
                target.extend(chunk.iter().take(n.min(room)));
                if n > room {
                    output.truncated = true;
                    return Ok(output);
                }
            }
            output.exit_code = exit.await.unwrap_or(None);
            Ok::<_, Error>(output)
        };
        tokio::select! {
            r = collect => r,
            () = feed => Err(Error::internal("unreachable")),
        }
    };
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Error::cancelled()),
        r = tokio::time::timeout(options.timeout, run) => r.map_err(|_| timeout("remote command"))?,
    }
}
