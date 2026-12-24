//! Cópia de um arquivo entre dois endpoints: pedidos em paralelo com janela limitada, gravação em
//! parcial no mesmo diretório e troca atômica no fim.
use crate::endpoint::{Attrs, Endpoint, Meta, Reader, Writer, uninterrupted};
use crate::files::cancellable;
use crate::plan::same_time;
use crate::sftp::lock;
use futures::future::BoxFuture;
use futures::stream::{FuturesOrdered, StreamExt};
use hostdeck_core::files::{FileKind, FileVersion};
use hostdeck_core::{Error, ErrorCode, Result};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

/// Bytes em trânsito por tarefa. É também o quanto um parcial pode ter de buracos após uma queda.
pub(crate) const WINDOW: u64 = 8 * 1024 * 1024;
const UNIT: u64 = 1024;
/// Até este tamanho a conferência de versão relê o conteúdo, e não só tamanho e data.
pub(crate) const VERIFY_LIMIT: u64 = 10 * 1024 * 1024;

pub(crate) fn budget() -> Arc<Semaphore> {
    Arc::new(Semaphore::new((WINDOW / UNIT) as usize))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

pub(crate) fn sha256(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

/// Contadores de um arquivo dentro da tarefa a que pertence.
#[derive(Debug, Default)]
pub(crate) struct Counters {
    /// Bytes prontos, incluindo o aproveitado de parciais.
    pub done: AtomicU64,
    /// Bytes que passaram pela rede ou pelo disco nesta execução; base da velocidade.
    pub moved: AtomicU64,
}

#[derive(Clone, Copy)]
pub(crate) struct Progress<'a> {
    pub file: &'a AtomicU64,
    pub task: &'a Counters,
}

impl Progress<'_> {
    pub fn set(&self, bytes: u64) {
        let before = self.file.swap(bytes, Ordering::Relaxed);
        self.task.done.fetch_add(bytes, Ordering::Relaxed);
        self.task.done.fetch_sub(before, Ordering::Relaxed);
    }

    fn add(&self, bytes: u64) {
        self.file.fetch_add(bytes, Ordering::Relaxed);
        self.task.done.fetch_add(bytes, Ordering::Relaxed);
        self.task.moved.fetch_add(bytes, Ordering::Relaxed);
    }
}

/// Arquivo incompleto deixado por esta tarefa, por destino.
#[derive(Debug, Clone)]
pub(crate) struct Partial {
    pub path: String,
    key: String,
    /// Gravação direta em um arquivo que já existia: não pode ser apagado no cancelamento.
    pub keep: bool,
}

pub(crate) type Partials = Mutex<HashMap<String, Partial>>;

pub(crate) struct CopyJob<'a> {
    pub reader: Reader,
    /// Identifica a origem no nome do parcial.
    pub source_key: &'a str,
    pub target: &'a Endpoint,
    pub path: &'a str,
    /// Pode substituir o que estiver no destino.
    pub replace: bool,
    /// Aproveita parcial da mesma versão da origem, ainda que de outra execução do app.
    pub resume: bool,
    pub keep_time: bool,
    /// Modo de um arquivo novo; o existente mantém o seu.
    pub mode: Option<u32>,
    pub hash: bool,
    /// Falha com `RemoteChanged` se o destino não for mais esta versão na hora da troca.
    pub expected: Option<&'a FileVersion>,
    pub durable: bool,
    pub budget: &'a Arc<Semaphore>,
    pub partials: &'a Partials,
    pub progress: Progress<'a>,
    /// Interrompe a cópia, mas nunca a troca do arquivo final já iniciada.
    pub cancel: &'a CancellationToken,
}

pub(crate) struct Copied {
    pub source: Meta,
    #[cfg_attr(not(feature = "external-edit"), allow(dead_code))]
    pub sha256: Option<String>,
}

struct Target {
    writer: Writer,
    /// Onde os bytes estão sendo gravados.
    temp: String,
    direct: bool,
    offset: u64,
}

fn partial_key(source_key: &str, path: &str, meta: &Meta) -> String {
    let id = format!("{source_key}\0{path}\0{}\0{:?}", meta.size, meta.modified);
    sha256(id.as_bytes())[..16].to_owned()
}

/// Um recomeço é seguro só até onde não pode haver buraco de gravações fora de ordem.
fn resume_offset(partial: u64, source: u64) -> u64 {
    if partial > source {
        return 0;
    }
    partial.saturating_sub(WINDOW)
}

impl CopyJob<'_> {
    pub async fn run(self) -> Result<Copied> {
        // Origem que muda durante a cópia: recomeça em vez de entregar conteúdo misturado.
        for attempt in 0..3 {
            let source = cancellable(self.cancel, self.reader.meta()).await?;
            if source.kind != FileKind::File {
                return Err(Error::new(
                    ErrorCode::Unsupported,
                    "source is not a regular file",
                ));
            }
            let (path, existing) = cancellable(self.cancel, self.resolve_target()).await?;
            if cancellable(self.cancel, self.already_there(&path, &source)).await? {
                lock(self.partials).remove(&path);
                self.progress.set(source.size);
                let sha256 = None;
                return Ok(Copied { source, sha256 });
            }
            let open = self.open_target(&path, &source, existing.as_ref());
            let target = cancellable(self.cancel, open).await?;
            self.progress.set(target.offset);
            let sha256 = cancellable(self.cancel, self.pump(&target, source.size)).await?;
            if source.size > self.reader.chunk() as u64 {
                let now = cancellable(self.cancel, self.reader.meta()).await?;
                let changed = now.size < source.size
                    || (now.size == source.size && now.modified != source.modified);
                if changed {
                    if attempt == 2 {
                        break;
                    }
                    drop(target);
                    self.discard(&path).await;
                    continue;
                }
            }
            self.commit(target, path, &source, existing).await?;
            return Ok(Copied { source, sha256 });
        }
        Err(Error::new(
            ErrorCode::Conflict,
            "source file kept changing during the copy",
        ))
    }

    /// Gravar por cima de um symlink deve atualizar o arquivo apontado.
    async fn resolve_target(&self) -> Result<(String, Option<Meta>)> {
        if !self.replace {
            return Ok((self.path.to_owned(), None));
        }
        let existing = self.target.try_lstat(self.path).await?;
        match existing {
            Some(m) if m.kind == FileKind::Dir => {
                Err(Error::invalid(format!("target is a folder: {}", self.path)))
            }
            Some(m) if m.kind == FileKind::Symlink => match self.target.stat(self.path).await {
                Ok(real) if real.kind == FileKind::File => {
                    Ok((self.target.follow(self.path).await?, Some(real)))
                }
                Ok(_) => Err(Error::invalid(format!(
                    "target is a link to a folder: {}",
                    self.path
                ))),
                // Link quebrado: é o próprio link que será substituído.
                Err(e) if e.code == ErrorCode::NotFound => Ok((self.path.to_owned(), None)),
                Err(e) => Err(e),
            },
            other => Ok((self.path.to_owned(), other)),
        }
    }

    /// A conexão pode cair depois da troca do arquivo e antes da resposta. Sem o parcial e com o
    /// destino idêntico à origem, a cópia anterior terminou.
    async fn already_there(&self, path: &str, source: &Meta) -> Result<bool> {
        let known = lock(self.partials).get(path).cloned();
        let key = partial_key(self.source_key, path, source);
        let Some(known) = known.filter(|p| p.key == key && p.path != path && !self.hash) else {
            return Ok(false);
        };
        if source.modified.is_none() || self.target.try_lstat(&known.path).await?.is_some() {
            return Ok(false);
        }
        let there = self.target.try_lstat(path).await?;
        Ok(there.is_some_and(|m| {
            m.size == source.size && m.modified.is_some() && same_time(m.modified, source.modified)
        }))
    }

    async fn open_target(
        &self,
        path: &str,
        source: &Meta,
        existing: Option<&Meta>,
    ) -> Result<Target> {
        let style = self.target.style();
        let key = partial_key(self.source_key, path, source);
        let dir = style.parent(path).unwrap_or_default();
        let temp = style.join(&dir, &format!(".hostdeck-{key}.part"));
        let known = lock(self.partials).get(path).cloned();
        let same = known.as_ref().is_some_and(|p| p.key == key);
        if let Some(old) = known.as_ref().filter(|p| !same && !p.keep) {
            let _ = self.target.remove_file(&old.path).await;
        }

        // Enquanto incompleto, o conteúdo de um arquivo restrito não pode ficar exposto.
        let private = existing.is_some() || self.mode.is_some();
        // Caso comum: nada a retomar. Evita uma consulta por arquivo, que pesa com latência.
        let mut created = None;
        if !same && !self.resume {
            self.remember(path, &temp, &key, false);
            created = Some(self.target.create_new(&temp, private).await);
        }
        let taken = matches!(&created, Some(Err(e)) if e.code == ErrorCode::AlreadyExists);
        let found = match created {
            Some(_) if !taken => None,
            _ => self.target.try_lstat(&temp).await?,
        };
        if let Some(found) = found {
            let offset = match self.target.can_resume() {
                true => resume_offset(found.size, source.size),
                false => 0,
            };
            // Com hash, é preciso ver o conteúdo inteiro.
            if (same || self.resume) && found.kind == FileKind::File && offset > 0 && !self.hash {
                let writer = self.target.open_write(&temp, false).await?;
                self.remember(path, &temp, &key, false);
                return Ok(Target {
                    writer,
                    temp,
                    direct: false,
                    offset,
                });
            }
            self.target.remove_file(&temp).await?;
        }

        self.remember(path, &temp, &key, false);
        let created = match created.filter(|_| !taken) {
            Some(created) => created,
            None => self.target.create_new(&temp, private).await,
        };
        let denied = match created {
            Ok(writer) => {
                return Ok(Target {
                    writer,
                    temp,
                    direct: false,
                    offset: 0,
                });
            }
            Err(e) => e,
        };
        lock(self.partials).remove(path);
        // Só a falta de permissão leva à gravação direta: com o disco cheio, por exemplo, ela
        // destruiria o original.
        if denied.code != ErrorCode::PermissionDenied {
            return Err(denied);
        }
        let partial_exists = known.as_ref().is_some_and(|p| p.path == path);
        verify(self.target, path, existing, self.expected).await?;
        if existing.is_none() && !partial_exists {
            let writer = self.target.create_new(path, false).await?;
            self.remember(path, path, &key, false);
            return Ok(Target {
                writer,
                temp: path.to_owned(),
                direct: true,
                offset: 0,
            });
        }
        let mut offset = 0;
        if same && partial_exists && !self.hash && self.target.can_resume() {
            let size = self.target.stat(path).await?.size;
            offset = resume_offset(size, source.size);
        }
        let writer = self.target.open_write(path, offset == 0).await?;
        let keep = known.as_ref().is_none_or(|p| p.path != path || p.keep);
        self.remember(path, path, &key, keep);
        Ok(Target {
            writer,
            temp: path.to_owned(),
            direct: true,
            offset,
        })
    }

    fn remember(&self, path: &str, temp: &str, key: &str, keep: bool) {
        let partial = Partial {
            path: temp.to_owned(),
            key: key.to_owned(),
            keep,
        };
        lock(self.partials).insert(path.to_owned(), partial);
    }

    async fn discard(&self, path: &str) {
        let partial = lock(self.partials).get(path).cloned();
        if let Some(partial) = partial.filter(|p| !p.keep && p.path != path) {
            let _ = self.target.remove_file(&partial.path).await;
            lock(self.partials).remove(path);
        }
    }

    /// Lê e grava com vários pedidos em voo. As confirmações são consumidas em ordem: assim o que
    /// falta confirmar nunca passa da janela, e a retomada sabe até onde pode confiar.
    async fn pump(&self, target: &Target, size: u64) -> Result<Option<String>> {
        type Read = BoxFuture<'static, Result<(u64, Vec<u8>, OwnedSemaphorePermit)>>;
        type Write = BoxFuture<'static, Result<(u64, OwnedSemaphorePermit)>>;
        let chunk = self
            .reader
            .chunk()
            .min(target.writer.chunk())
            .min(WINDOW as usize) as u64;
        let mut reads: FuturesOrdered<Read> = FuturesOrdered::new();
        let mut writes: FuturesOrdered<Write> = FuturesOrdered::new();
        let mut hasher = self.hash.then(Sha256::new);
        let mut next = target.offset;
        let parallel = self.reader.parallel();
        while next < size || !reads.is_empty() || !writes.is_empty() {
            let len = chunk.min(size.saturating_sub(next));
            let units = u32::try_from(len.div_ceil(UNIT)).unwrap_or(u32::MAX);
            tokio::select! {
                biased;
                Some(done) = writes.next(), if !writes.is_empty() => {
                    let (written, permit) = done?;
                    drop(permit);
                    self.progress.add(written);
                }
                Some(data) = reads.next(), if !reads.is_empty() => {
                    let (offset, data, permit) = data?;
                    if let Some(h) = hasher.as_mut() {
                        h.update(&data);
                    }
                    let write = target.writer.write(offset, data);
                    writes.push_back(Box::pin(async move { Ok((write.await?, permit)) }));
                }
                permit = self.budget.clone().acquire_many_owned(units), if next < size && reads.len() < parallel => {
                    let permit = permit.map_err(|_| Error::cancelled())?;
                    let (reader, offset) = (self.reader.clone(), next);
                    reads.push_back(Box::pin(async move {
                        let data = reader.read(offset, len as usize).await?;
                        if data.len() as u64 != len {
                            return Err(Error::new(
                                ErrorCode::Conflict,
                                "source file shrank during the copy",
                            ));
                        }
                        Ok((offset, data, permit))
                    }));
                    next += len;
                }
            }
        }
        Ok(hasher.map(|h| hex(&h.finalize())))
    }

    async fn commit(
        &self,
        target: Target,
        path: String,
        source: &Meta,
        existing: Option<Meta>,
    ) -> Result<()> {
        if target.offset > 0 {
            let written = target.writer.meta().await?.size;
            if written != source.size {
                return Err(Error::new(
                    ErrorCode::Io,
                    format!("resumed file has {written} bytes, expected {}", source.size),
                ));
            }
        }
        let new_file = existing.is_none();
        let attrs = Attrs {
            mode: match &existing {
                Some(_) if target.direct => None,
                Some(meta) => meta.mode,
                None => self.mode.map(|m| m & 0o777),
            },
            modified: source.modified.filter(|_| self.keep_time),
            owner: existing
                .as_ref()
                .filter(|_| !target.direct)
                .and_then(|m| m.owner),
        };
        let (endpoint, replace, durable) = (self.target.clone(), self.replace, self.durable);
        let expected = self.expected.cloned();
        let final_path = path.clone();
        uninterrupted(async move {
            let Target {
                writer,
                temp,
                direct,
                ..
            } = target;
            writer.finish(attrs, durable).await?;
            if direct {
                return Ok(());
            }
            if expected.is_some() {
                let now = endpoint.try_lstat(&final_path).await?;
                verify(&endpoint, &final_path, now.as_ref(), expected.as_ref()).await?;
            }
            if replace && !new_file {
                endpoint.rename_replace(&temp, &final_path).await
            } else {
                match endpoint.rename_new(&temp, &final_path).await {
                    // Apareceu depois da conferência, ou é um link quebrado.
                    Err(e) if replace && e.code == ErrorCode::AlreadyExists => {
                        endpoint.rename_replace(&temp, &final_path).await
                    }
                    other => other,
                }
            }
        })
        .await?;
        lock(self.partials).remove(&path);
        self.progress.set(source.size);
        Ok(())
    }
}

/// Confere se o arquivo ainda é a versão que o usuário abriu.
pub(crate) async fn verify(
    endpoint: &Endpoint,
    path: &str,
    now: Option<&Meta>,
    expected: Option<&FileVersion>,
) -> Result<()> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let changed = || {
        Err(Error::new(
            ErrorCode::RemoteChanged,
            format!("file changed on the server: {path}"),
        ))
    };
    let Some(now) = now else {
        return changed();
    };
    if now.size != expected.size {
        return changed();
    }
    // A data do SFTP tem resolução de 1 s: só o conteúdo prova que nada mudou.
    if now.size <= VERIFY_LIMIT {
        let (_, data) = read_all(endpoint, path, VERIFY_LIMIT).await?;
        return if sha256(&data) == expected.sha256 {
            Ok(())
        } else {
            changed()
        };
    }
    if now.modified.map(|m| m / 1000) != expected.modified.map(|m| m / 1000) {
        return changed();
    }
    Ok(())
}

/// Lê um arquivo inteiro para a memória, com limite.
pub(crate) async fn read_all(
    endpoint: &Endpoint,
    path: &str,
    limit: u64,
) -> Result<(Meta, Vec<u8>)> {
    let too_large = |size: u64| {
        Error::new(
            ErrorCode::Unsupported,
            format!("file too large ({size} bytes, limit {limit}): {path}"),
        )
        .with_detail("fileTooLarge")
    };
    // Abrir um FIFO bloquearia: confere o tipo antes.
    let before = endpoint.stat(path).await?;
    match before.kind {
        FileKind::File => {}
        FileKind::Dir => return Err(Error::invalid(format!("is a folder: {path}"))),
        _ => {
            return Err(Error::new(
                ErrorCode::Unsupported,
                format!("not a regular file: {path}"),
            ));
        }
    }
    if before.size > limit {
        return Err(too_large(before.size));
    }
    let reader = endpoint.open_read(path).await?;
    let meta = reader.meta().await?;
    let chunk = reader.chunk() as u64;
    // Além do tamanho informado: arquivos de /proc dizem ter 0 bytes.
    let parts = (0..=meta.size.min(limit) / chunk).map(|i| {
        let reader = reader.clone();
        reader.read(i * chunk, chunk as usize)
    });
    let mut parts = futures::stream::iter(parts).buffered(reader.parallel().min(16));
    let mut data = Vec::new();
    while let Some(part) = parts.next().await {
        data.extend_from_slice(&part?);
    }
    while data.len() as u64 <= limit {
        let more = reader
            .clone()
            .read(data.len() as u64, chunk as usize)
            .await?;
        if more.is_empty() {
            return Ok((meta, data));
        }
        data.extend_from_slice(&more);
    }
    Err(too_large(data.len() as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::endpoint::path_text;

    struct Env {
        dir: tempfile::TempDir,
        partials: Partials,
        counters: Counters,
        file: AtomicU64,
        budget: Arc<Semaphore>,
        cancel: CancellationToken,
    }

    impl Env {
        fn new() -> Self {
            Self {
                dir: tempfile::tempdir().unwrap(),
                partials: Partials::default(),
                counters: Counters::default(),
                file: AtomicU64::new(0),
                budget: budget(),
                cancel: CancellationToken::new(),
            }
        }
        fn path(&self, name: &str) -> String {
            path_text(&self.dir.path().join(name))
        }
        async fn job<'a>(&'a self, from: &str, to: &'a str) -> CopyJob<'a> {
            CopyJob {
                reader: Endpoint::Local.open_read(&self.path(from)).await.unwrap(),
                source_key: "origem",
                target: &Endpoint::Local,
                path: to,
                replace: false,
                resume: false,
                keep_time: true,
                mode: None,
                hash: false,
                expected: None,
                durable: false,
                budget: &self.budget,
                partials: &self.partials,
                progress: Progress {
                    file: &self.file,
                    task: &self.counters,
                },
                cancel: &self.cancel,
            }
        }
        fn names(&self) -> Vec<String> {
            let mut names: Vec<_> = std::fs::read_dir(self.dir.path())
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    fn sample(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }

    #[tokio::test]
    async fn copies_with_time_and_hash() {
        let env = Env::new();
        let data = sample(3_000_001);
        std::fs::write(env.path("a"), &data).unwrap();
        let target = env.path("b");
        let mut job = env.job("a", &target).await;
        job.hash = true;
        let copied = job.run().await.unwrap();
        assert_eq!(copied.sha256.unwrap(), sha256(&data));
        assert_eq!(std::fs::read(&target).unwrap(), data);
        let time = |p: &str| std::fs::metadata(env.path(p)).unwrap().modified().unwrap();
        let diff = time("a")
            .duration_since(time("b"))
            .unwrap_or_else(|e| e.duration());
        assert!(diff.as_millis() <= 1);
        assert_eq!(env.names(), ["a", "b"]);
        assert_eq!(env.counters.done.load(Ordering::Relaxed), 3_000_001);
    }

    #[tokio::test]
    async fn does_not_replace_without_permission() {
        let env = Env::new();
        std::fs::write(env.path("a"), "novo").unwrap();
        std::fs::write(env.path("b"), "velho").unwrap();
        let target = env.path("b");
        let err = env.job("a", &target).await.run().await.err().unwrap();
        assert_eq!(err.code, ErrorCode::AlreadyExists);
        assert_eq!(std::fs::read(&target).unwrap(), b"velho");
        let mut job = env.job("a", &target).await;
        job.replace = true;
        job.run().await.unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"novo");
        assert_eq!(env.names(), ["a", "b"]);
    }

    #[tokio::test]
    async fn resumes_only_the_same_source_version() {
        let env = Env::new();
        let data = sample(20 * 1024 * 1024);
        std::fs::write(env.path("a"), &data).unwrap();
        let target = env.path("b");
        let job = env.job("a", &target).await;
        let meta = job.reader.meta().await.unwrap();
        let key = partial_key("origem", &target, &meta);
        let partial = env.path(&format!(".hostdeck-{key}.part"));
        // Buracos na última janela, como após uma queda.
        let mut broken = data[..15 * 1024 * 1024].to_vec();
        broken[8 * 1024 * 1024..].fill(0);
        std::fs::write(&partial, &broken).unwrap();
        let mut job = env.job("a", &target).await;
        job.resume = true;
        job.run().await.unwrap();
        assert!(std::fs::read(&target).unwrap() == data);
        let moved = env.counters.moved.load(Ordering::Relaxed);
        assert_eq!(moved, 13 * 1024 * 1024, "aproveitou 7 MiB do parcial");

        std::fs::remove_file(&target).unwrap();
        std::fs::write(&partial, &broken).unwrap();
        std::fs::write(env.path("a"), &data[1..]).unwrap();
        let mut job = env.job("a", &target).await;
        job.resume = true;
        job.run().await.unwrap();
        assert!(std::fs::read(&target).unwrap() == data[1..]);
    }

    #[tokio::test]
    async fn expected_version_is_enforced() {
        let env = Env::new();
        std::fs::write(env.path("a"), "novo").unwrap();
        std::fs::write(env.path("b"), "v1").unwrap();
        let target = env.path("b");
        let old = FileVersion {
            size: 2,
            modified: None,
            sha256: sha256(b"v0"),
        };
        let mut job = env.job("a", &target).await;
        job.replace = true;
        job.expected = Some(&old);
        assert_eq!(
            job.run().await.err().unwrap().code,
            ErrorCode::RemoteChanged
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"v1");
    }

    #[test]
    fn resume_rewinds_one_window() {
        assert_eq!(resume_offset(WINDOW - 1, WINDOW * 4), 0);
        assert_eq!(resume_offset(WINDOW * 3, WINDOW * 4), WINDOW * 2);
        assert_eq!(resume_offset(WINDOW * 5, WINDOW * 4), 0);
    }
}
