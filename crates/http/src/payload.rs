//! Body of a request: known size, read again if it has to be sent again.
use crate::conn::SendBody;
use crate::{Body, Part, PartContent};
use bytes::Bytes;
use futures::{Stream, StreamExt, TryStreamExt, stream};
use http_body_util::{BodyExt, Empty, Full, StreamBody};
use hyper::body::Frame;
use portopus_core::{Error, Result};
use sha2::digest::{Digest, Output};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::sync::watch;
use tokio_util::io::ReaderStream;

/// Of a body shown to the user.
const PREVIEW: usize = 64 << 10;
/// Without an answer to `Expect: 100-continue`, the body goes anyway (RFC 9110, 10.1.1).
const EXPECT: Duration = Duration::from_secs(1);
const CHUNK: usize = 64 << 10;

#[derive(Debug, Clone)]
enum Piece {
    Bytes(Bytes),
    File { path: PathBuf, size: u64 },
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Payload {
    pieces: Vec<Piece>,
    pub size: u64,
    /// There is a body, even if empty.
    pub present: bool,
    pub content_type: Option<String>,
    /// Whole body, when it is in memory.
    pub bytes: Option<Bytes>,
    pub multipart: bool,
    pub preview: Option<String>,
}

impl Payload {
    /// `content_type` is the one the user wrote, which may have the boundary.
    pub async fn new(body: &Body, content_type: Option<&str>) -> Result<Self> {
        match body {
            Body::None => Ok(Self::default()),
            Body::Bytes(data) => {
                let bytes = Bytes::from(data.clone());
                Ok(Self {
                    size: bytes.len() as u64,
                    present: true,
                    preview: preview(&bytes),
                    pieces: vec![Piece::Bytes(bytes.clone())],
                    bytes: Some(bytes),
                    ..Self::default()
                })
            }
            Body::File(path) => {
                let size = file_size(path).await?;
                Ok(Self {
                    pieces: vec![Piece::File {
                        path: path.clone(),
                        size,
                    }],
                    size,
                    present: true,
                    content_type: Some(guess_type(path).into()),
                    ..Self::default()
                })
            }
            Body::Form(parts) => Self::form(parts, content_type).await,
        }
    }

    async fn form(parts: &[Part], content_type: Option<&str>) -> Result<Self> {
        let own = content_type
            .filter(|t| t.to_ascii_lowercase().starts_with("multipart/"))
            .and_then(|t| parameter(t, "boundary"));
        let boundary = match &own {
            Some(boundary) => boundary.clone(),
            None => format!("----portopus{}", crate::pem::to_hex(random::<12>()?)),
        };
        let kind = content_type
            .filter(|t| t.to_ascii_lowercase().starts_with("multipart/"))
            .and_then(|t| t.split(';').next())
            .unwrap_or("multipart/form-data")
            .trim();
        let mut out = Self {
            present: true,
            multipart: true,
            content_type: Some(format!("{kind}; boundary={boundary}")),
            ..Self::default()
        };
        let mut preview = String::new();
        let mut text = String::new();
        for part in parts {
            text.push_str(&format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"",
                quote(&part.name)
            ));
            let mut kind = part.content_type.clone().filter(|t| !t.trim().is_empty());
            if let PartContent::File(path) = &part.content {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                text.push_str(&format!("; filename=\"{}\"", quote(&name)));
                kind.get_or_insert_with(|| guess_type(path).into());
            }
            if let Some(kind) = kind {
                if kind.chars().any(|c| c.is_ascii_control()) {
                    return Err(Error::invalid(
                        "invalid content type in a field of the form",
                    ));
                }
                text.push_str(&format!("\r\nContent-Type: {}", kind.trim()));
            }
            text.push_str("\r\n\r\n");
            match &part.content {
                PartContent::Text(value) => text.push_str(value),
                PartContent::File(path) => {
                    let size = file_size(path).await?;
                    if preview.len() < PREVIEW {
                        preview.push_str(&text);
                        preview.push_str(&format!("<{size} bytes>"));
                    }
                    out.push(Piece::Bytes(Bytes::from(std::mem::take(&mut text))));
                    out.push(Piece::File {
                        path: path.clone(),
                        size,
                    });
                }
            }
            text.push_str("\r\n");
        }
        text.push_str(&format!("--{boundary}--\r\n"));
        preview.push_str(&text);
        out.push(Piece::Bytes(Bytes::from(text)));
        if let [Piece::Bytes(only)] = out.pieces.as_slice() {
            out.bytes = Some(only.clone());
        }
        cut(&mut preview);
        out.preview = Some(preview);
        Ok(out)
    }

    fn push(&mut self, piece: Piece) {
        self.size += match &piece {
            Piece::Bytes(bytes) => bytes.len() as u64,
            Piece::File { size, .. } => *size,
        };
        self.pieces.push(piece);
    }

    fn read(&self) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
        stream::iter(self.pieces.clone())
            .then(|piece| async move {
                Ok::<_, io::Error>(match piece {
                    Piece::Bytes(bytes) => stream::iter([Ok(bytes)]).left_stream(),
                    Piece::File { path, size } => {
                        let file = tokio::fs::File::open(&path).await?;
                        let mut left = size;
                        ReaderStream::with_capacity(file.take(size), CHUNK)
                            .chain(stream::iter([Ok(Bytes::new())]))
                            .map(move |chunk| {
                                let chunk = chunk?;
                                left -= chunk.len() as u64;
                                if chunk.is_empty() && left > 0 {
                                    return Err(io::Error::new(
                                        io::ErrorKind::UnexpectedEof,
                                        "the file changed while it was being sent",
                                    ));
                                }
                                Ok(chunk)
                            })
                            .right_stream()
                    }
                })
            })
            .try_flatten()
    }

    /// `gate` holds the body until the server asks for it.
    pub fn body(&self, sent: &SentAt, gate: Option<watch::Receiver<bool>>) -> SendBody {
        sent.mark();
        if !self.present || self.size == 0 {
            return Empty::new().map_err(|e| match e {}).boxed_unsync();
        }
        if let (Some(bytes), None) = (&self.bytes, &gate) {
            return Full::new(bytes.clone())
                .map_err(|e| match e {})
                .boxed_unsync();
        }
        let sent = sent.clone();
        let wait = stream::once(async move {
            if let Some(mut gate) = gate {
                let _ = tokio::time::timeout(EXPECT, gate.wait_for(|open| *open)).await;
            }
            Ok(Bytes::new())
        });
        StreamBody::new(
            wait.chain(self.read())
                .try_filter(|bytes| std::future::ready(!bytes.is_empty()))
                .inspect(move |_| sent.mark())
                .map_ok(Frame::data),
        )
        .boxed_unsync()
    }

    /// Digest of the body as it goes on the wire.
    pub async fn hash<D: Digest>(&self) -> Result<Output<D>> {
        let mut hash = D::new();
        let mut data = std::pin::pin!(self.read());
        while let Some(chunk) = data.try_next().await? {
            hash.update(&chunk);
        }
        Ok(hash.finalize())
    }
}

/// When the last byte of the request was handed over.
#[derive(Clone)]
pub(crate) struct SentAt(Arc<Mutex<Instant>>);

impl SentAt {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }
    fn mark(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }
    pub fn get(&self) -> Instant {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|_| Error::internal("system random source unavailable"))?;
    Ok(bytes)
}

async fn file_size(path: &Path) -> Result<u64> {
    let name = path.display();
    let meta = tokio::fs::metadata(path).await.map_err(|e| {
        let error = Error::from(e);
        Error::new(
            error.code,
            format!("could not read {name}: {}", error.message),
        )
    })?;
    if !meta.is_file() {
        return Err(Error::invalid(format!("{name} is not a file")));
    }
    Ok(meta.len())
}

/// As browsers do (WHATWG, multipart/form-data encoding).
fn quote(name: &str) -> String {
    name.replace('"', "%22")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn cut(text: &mut String) {
    if text.len() > PREVIEW {
        text.truncate(text.floor_char_boundary(PREVIEW));
        text.push('…');
    }
}

fn preview(bytes: &[u8]) -> Option<String> {
    let start = &bytes[..bytes.len().min(PREVIEW + 4)];
    let mut text = match std::str::from_utf8(start) {
        Ok(text) => text.to_owned(),
        Err(e) if start.len() < bytes.len() && start.len() - e.valid_up_to() < 4 => {
            text_until(start, e.valid_up_to())
        }
        Err(_) => return None,
    };
    if text.contains('\0') {
        return None;
    }
    cut(&mut text);
    Some(text)
}

fn text_until(bytes: &[u8], end: usize) -> String {
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// Parameter of a header such as `text/html; charset="utf-8"`.
pub(crate) fn parameter(value: &str, name: &str) -> Option<String> {
    let mut rest = value.split_once(';')?.1;
    loop {
        let (key, after) = rest.split_once('=')?;
        // A parameter without a value may come before.
        let key = key.rsplit(';').next().unwrap_or(key).trim();
        let after = after.trim_start();
        let (found, next) = if let Some(quoted) = after.strip_prefix('"') {
            let mut out = String::new();
            let mut chars = quoted.char_indices();
            let mut end = quoted.len();
            while let Some((i, c)) = chars.next() {
                match c {
                    '"' => {
                        end = i + 1;
                        break;
                    }
                    '\\' => out.extend(chars.next().map(|(_, c)| c)),
                    _ => out.push(c),
                }
            }
            (out, &quoted[end..])
        } else {
            let end = after.find(';').unwrap_or(after.len());
            (after[..end].trim().to_owned(), &after[end..])
        };
        if key.eq_ignore_ascii_case(name) {
            return Some(found).filter(|f| !f.is_empty());
        }
        rest = next.split_once(';').map(|(_, r)| r)?;
    }
}

fn guess_type(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "json" => "application/json",
        "xml" => "application/xml",
        "html" | "htm" => "text/html",
        "txt" | "log" => "text/plain",
        "csv" => "text/csv",
        "md" => "text/markdown",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "yaml" | "yml" => "application/yaml",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ico" => "image/vnd.microsoft.icon",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "tar" => "application/x-tar",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn collect(payload: &Payload) -> Vec<u8> {
        let body = payload.body(&SentAt::new(), None);
        body.collect().await.unwrap().to_bytes().to_vec()
    }

    #[test]
    fn parameters() {
        for (value, found) in [
            ("a/b; charset=utf-8", Some("utf-8")),
            ("a/b;x=\"a;charset=no\"; Charset=\"l\\\"1\"", Some("l\"1")),
            ("a/b; flag; charset=x", Some("x")),
            ("a/b", None),
            ("a/b; charset=", None),
        ] {
            assert_eq!(parameter(value, "charset").as_deref(), found, "{value}");
        }
    }

    #[tokio::test]
    async fn form_with_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a\"b.json").with_file_name("ab.json");
        std::fs::write(&path, vec![b'x'; 200_000]).unwrap();
        let parts = [
            Part {
                name: "a\"\r\n".into(),
                content_type: None,
                content: PartContent::Text("ção".into()),
            },
            Part {
                name: "f".into(),
                content_type: None,
                content: PartContent::File(path.clone()),
            },
        ];
        let payload = Payload::new(
            &Body::Form(parts.to_vec()),
            Some("multipart/form-data; boundary=BB"),
        )
        .await
        .unwrap();
        let sent = collect(&payload).await;
        assert_eq!(sent.len() as u64, payload.size);
        let expected = format!(
            "--BB\r\nContent-Disposition: form-data; name=\"a%22%0D%0A\"\r\n\r\nção\r\n--BB\r\nContent-Disposition: form-data; name=\"f\"; filename=\"ab.json\"\r\nContent-Type: application/json\r\n\r\n{}\r\n--BB--\r\n",
            "x".repeat(200_000)
        );
        assert!(sent == expected.as_bytes());
        assert!(
            payload
                .preview
                .unwrap()
                .contains("<200000 bytes>\r\n--BB--")
        );
        assert_eq!(
            payload.content_type.unwrap(),
            "multipart/form-data; boundary=BB"
        );
    }

    #[tokio::test]
    async fn a_file_that_shrinks_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, [1; 100]).unwrap();
        let payload = Payload::new(&Body::File(path.clone()), None).await.unwrap();
        std::fs::write(&path, [1; 10]).unwrap();
        assert!(payload.body(&SentAt::new(), None).collect().await.is_err());
        assert!(
            Payload::new(&Body::File(dir.path().into()), None)
                .await
                .is_err()
        );
        let missing = Payload::new(&Body::File(dir.path().join("no")), None).await;
        assert_eq!(
            missing.unwrap_err().code,
            portopus_core::ErrorCode::NotFound
        );
    }
}
