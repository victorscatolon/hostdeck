//! Manual backup in a single file encrypted with its own password.
//!
//! Format 2 is a sequence of frames, so that the attachments never have to fit in memory. Format 1,
//! a single encrypted JSON, is still read.
use portopus_core::{Error, ErrorCode, Result, Secret};
use portopus_store::{BackupReader, BlobWriter, NoteContent, PlainRecord, Store};
use portopus_vault::{KdfParams, PasswordSlot, SymmetricKey};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, BufWriter};
use zeroize::Zeroizing;

use crate::format::{deflate, inflate};

const MAGIC: &[u8; 4] = b"HDBK";
const FORMAT: u8 = 2;
/// Approximate size of the records in each frame, before compression.
const RECORDS_BYTES: usize = 1024 * 1024;

/// Content of format 1.
#[derive(Deserialize)]
struct Content {
    records: Vec<PlainRecord>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Start {
    created_at: u64,
}

/// Announces the content of an attachment, whose bytes come in the next frames.
#[derive(Serialize, Deserialize)]
struct Announced {
    id: String,
    size: u64,
    sha256: String,
}

/// First byte of a frame.
mod frame {
    pub const START: u8 = 0;
    pub const ATTACHMENT: u8 = 1;
    pub const BYTES: u8 = 2;
    pub const RECORDS: u8 = 3;
    pub const END: u8 = 4;
}

fn not_a_backup() -> Error {
    Error::new(ErrorCode::Corrupted, "file is not a valid Portopus backup")
}

/// A file that ends early is damaged, not an I/O failure.
fn cut(e: std::io::Error) -> Error {
    if e.kind() == std::io::ErrorKind::UnexpectedEof {
        not_a_backup()
    } else {
        e.into()
    }
}

/// `size (u32 LE) | nonce, ciphertext and tag`. The header of the file and the position of the
/// frame are authenticated data, and only a frame of type `END` closes the file.
struct Frames<T> {
    io: T,
    key: SymmetricKey,
    header: Vec<u8>,
    next: u64,
}

impl<T> Frames<T> {
    fn aad(&mut self) -> Vec<u8> {
        let aad = [&self.header[..], &self.next.to_le_bytes()].concat();
        self.next += 1;
        aad
    }
}

impl<T: AsyncWrite + Unpin> Frames<T> {
    async fn write(&mut self, kind: u8, content: &[u8]) -> Result<()> {
        let mut plain = Zeroizing::new(Vec::with_capacity(content.len() + 1));
        plain.push(kind);
        plain.extend_from_slice(content);
        let aad = self.aad();
        let sealed = self.key.seal(&aad, &plain)?;
        let len = u32::try_from(sealed.len()).map_err(|_| Error::internal("frame too large"))?;
        self.io.write_all(&len.to_le_bytes()).await?;
        self.io.write_all(&sealed).await?;
        Ok(())
    }

    async fn write_json<V: Serialize>(&mut self, kind: u8, value: &V) -> Result<()> {
        let json = Zeroizing::new(serde_json::to_vec(value)?);
        self.write(kind, &deflate(&json)?).await
    }
}

impl<T: AsyncRead + Unpin> Frames<T> {
    /// Type and content.
    async fn read(&mut self) -> Result<(u8, Zeroizing<Vec<u8>>)> {
        let len = self.io.read_u32_le().await.map_err(cut)?;
        // Grows with what the file really has, whatever the announced size.
        let mut sealed = Vec::new();
        (&mut self.io)
            .take(u64::from(len))
            .read_to_end(&mut sealed)
            .await?;
        if sealed.len() != len as usize {
            return Err(not_a_backup());
        }
        let aad = self.aad();
        let mut plain = self.key.open(&aad, &sealed).map_err(|_| not_a_backup())?;
        if plain.is_empty() {
            return Err(not_a_backup());
        }
        let kind = plain.remove(0);
        Ok((kind, plain))
    }
}

fn parse<V: serde::de::DeserializeOwned>(content: &[u8]) -> Result<V> {
    serde_json::from_slice(&inflate(content)?).map_err(|_| not_a_backup())
}

/// Exports all records, including passwords and private keys, and the attachments that are on this
/// device. Query history, earlier versions of the notes and sync configuration are left out.
pub async fn export_backup(store: &Store, path: &Path, password: Secret) -> Result<()> {
    if password.is_empty() {
        return Err(Error::invalid("password cannot be empty"));
    }
    let reader = store.backup_reader().await?;
    let (slot, key) =
        tokio::task::spawn_blocking(move || PasswordSlot::create(&password, KdfParams::default()))
            .await
            .map_err(|_| Error::internal("background task failed"))??;
    // A previous backup is only replaced once the new one is entirely on disk.
    let mut name = path
        .file_name()
        .ok_or_else(|| Error::invalid("invalid backup path"))?
        .to_owned();
    name.push(".tmp");
    let temp = path.with_file_name(name);
    let written = async {
        let mut file = BufWriter::new(tokio::fs::File::create(&temp).await?);
        write_backup(reader, store.now(), &slot, key, &mut file).await?;
        file.flush().await?;
        file.get_ref().sync_all().await?;
        drop(file);
        tokio::fs::rename(&temp, path).await?;
        Ok(())
    }
    .await;
    if written.is_err() {
        let _ = tokio::fs::remove_file(&temp).await;
    }
    written
}

async fn write_backup(
    mut reader: BackupReader,
    created_at: u64,
    slot: &PasswordSlot,
    key: SymmetricKey,
    file: &mut (impl AsyncWrite + Unpin),
) -> Result<()> {
    let slot = serde_json::to_vec(slot)?;
    let len = u32::try_from(slot.len()).map_err(|_| Error::internal("envelope too large"))?;
    let header = [MAGIC, &[FORMAT][..], &len.to_le_bytes(), &slot].concat();
    file.write_all(&header).await?;
    let mut out = Frames {
        io: file,
        key,
        header,
        next: 0,
    };
    out.write_json(frame::START, &Start { created_at }).await?;
    // Before the records that refer to them.
    for content in reader.contents().await? {
        let announced = Announced {
            id: content.id,
            size: content.size,
            sha256: content.sha256,
        };
        out.write_json(frame::ATTACHMENT, &announced).await?;
        let mut index = 0;
        while let Some(chunk) = reader.chunk(&announced.id, index).await? {
            out.write(frame::BYTES, &chunk).await?;
            index += 1;
        }
    }
    while let Some(records) = reader.records(RECORDS_BYTES).await? {
        out.write_json(frame::RECORDS, &records).await?;
    }
    out.write(frame::END, &[]).await
}

/// Restores a backup over the current data: the file's content prevails and whatever is not in it
/// is kept. Returns how many records changed.
pub async fn import_backup(store: &Store, path: &Path, password: Secret) -> Result<usize> {
    let mut file = BufReader::new(tokio::fs::File::open(path).await?);
    let mut start = [0; 9];
    file.read_exact(&mut start).await.map_err(cut)?;
    let [magic @ .., _, _, _, _, _] = &start;
    if magic != MAGIC {
        return Err(not_a_backup());
    }
    match start[4] {
        1 => {
            drop(file);
            let data = tokio::fs::read(path).await?;
            let content = tokio::task::spawn_blocking(move || decode_1(&data, &password))
                .await
                .map_err(|_| Error::internal("background task failed"))??;
            return store.import_records(content.records).await;
        }
        FORMAT => {}
        0 => return Err(not_a_backup()),
        _ => {
            return Err(Error::new(
                ErrorCode::NewerFormat,
                "backup was created by a newer version of the app",
            ));
        }
    }
    drop(file);
    let (key, header) = unlock(path, password).await?;
    // The first pass only checks: a damaged or incomplete file changes nothing.
    read_backup(open_frames(path, &key, &header).await?, None).await?;
    let records = read_backup(open_frames(path, &key, &header).await?, Some(store)).await?;
    store.import_records(records).await
}

async fn unlock(path: &Path, password: Secret) -> Result<(SymmetricKey, Vec<u8>)> {
    let mut file = tokio::fs::File::open(path).await?;
    let mut header = vec![0; 9];
    file.read_exact(&mut header).await.map_err(cut)?;
    let len = header
        .last_chunk::<4>()
        .map(|b| u32::from_le_bytes(*b))
        .ok_or_else(not_a_backup)?;
    let read = file.take(u64::from(len)).read_to_end(&mut header).await?;
    if read != len as usize {
        return Err(not_a_backup());
    }
    let slot: PasswordSlot = serde_json::from_slice(&header[9..]).map_err(|_| not_a_backup())?;
    let key = tokio::task::spawn_blocking(move || slot.open(&password))
        .await
        .map_err(|_| Error::internal("background task failed"))??;
    Ok((key, header))
}

async fn open_frames(
    path: &Path,
    key: &SymmetricKey,
    header: &[u8],
) -> Result<Frames<BufReader<tokio::fs::File>>> {
    let mut io = BufReader::new(tokio::fs::File::open(path).await?);
    let mut same = vec![0; header.len()];
    io.read_exact(&mut same).await.map_err(cut)?;
    Ok(Frames {
        io,
        key: key.clone(),
        header: header.to_vec(),
        next: 0,
    })
}

/// Reads up to the end mark. With a `store`, writes the attachments to it, where they stay invisible
/// until a record refers to them, and returns the records.
async fn read_backup(
    mut file: Frames<BufReader<tokio::fs::File>>,
    store: Option<&Store>,
) -> Result<Vec<PlainRecord>> {
    let mut records = Vec::new();
    // Attachment being read, how much is missing and where it goes (nowhere if it is already here).
    let mut current: Option<(NoteContent, Option<BlobWriter>)> = None;
    if file.read().await?.0 != frame::START {
        return Err(not_a_backup());
    }
    loop {
        let (kind, content) = file.read().await?;
        if kind == frame::BYTES {
            let (_, writer) = current.as_mut().ok_or_else(not_a_backup)?;
            if let Some(writer) = writer {
                writer.write(&content).await?;
            }
            continue;
        }
        if let Some((content, Some(writer))) = current.take() {
            writer.finish(&content).await?;
        }
        match kind {
            frame::ATTACHMENT => {
                let Announced { id, size, sha256 } = parse(&content)?;
                let writer = match store {
                    Some(store) if !store.has_blob(&id).await? => {
                        Some(store.blob_writer("backup", &id).await?)
                    }
                    _ => None,
                };
                let content = NoteContent {
                    id,
                    size,
                    sha256,
                    files: Vec::new(),
                };
                current = Some((content, writer));
            }
            frame::RECORDS => {
                let batch: Vec<PlainRecord> = parse(&content)?;
                if store.is_some() {
                    records.extend(batch);
                }
            }
            frame::END => break,
            _ => return Err(not_a_backup()),
        }
    }
    if file.io.read(&mut [0]).await? != 0 {
        return Err(not_a_backup());
    }
    Ok(records)
}

/// `MAGIC | 1 | envelope size (u32 LE) | JSON envelope | encrypted content`. Everything before the
/// content is included as authenticated data.
fn decode_1(data: &[u8], password: &Secret) -> Result<Content> {
    let rest = data
        .strip_prefix(MAGIC)
        .and_then(|r| r.strip_prefix(&[1]))
        .ok_or_else(not_a_backup)?;
    let (len, rest) = rest.split_first_chunk::<4>().ok_or_else(not_a_backup)?;
    let (slot, sealed) = rest
        .split_at_checked(u32::from_le_bytes(*len) as usize)
        .ok_or_else(not_a_backup)?;
    let slot: PasswordSlot = serde_json::from_slice(slot).map_err(|_| not_a_backup())?;
    let key = slot.open(password)?;
    let header = &data[..data.len() - sealed.len()];
    let plain = key.open(header, sealed).map_err(|_| not_a_backup())?;
    serde_json::from_slice(&inflate(&plain)?).map_err(|_| not_a_backup())
}
