//! Names and content of the objects in the storage.
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use hostdeck_core::{Error, ErrorCode, Result};
use hostdeck_store::Change;
use hostdeck_vault::{PasswordSlot, SealedKey, SymmetricKey};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{Read, Write};
use zeroize::Zeroizing;

/// Version written by this code.
const FORMAT: u8 = 1;
/// Highest `min_reader` this code can read. A future version that only adds data keeps `min_reader`
/// at 1; one that changes the meaning raises it and makes us stop.
const READER: u8 = 1;
const MAGIC: &[u8; 3] = b"HDK";
const HEADER_LEN: usize = 5;
/// Ceiling when decompressing, against a hostile object.
const MAX_INFLATED: u64 = 512 * 1024 * 1024;

pub(crate) fn random_hex() -> Result<String> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|_| Error::internal("system random source unavailable"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn newer() -> Error {
    Error::new(
        ErrorCode::NewerFormat,
        "sync data was written by a newer version of the app",
    )
}

fn corrupted(what: &str) -> Error {
    Error::new(ErrorCode::Corrupted, format!("damaged sync object: {what}"))
}

/// Name of an object. It only has random identifiers and counters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Name {
    /// Description of the repository; the one with the greatest `(generation, id)` applies.
    Meta { generation: u64, id: String },
    Object {
        epoch: String,
        stream: String,
        part: Part,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Part {
    Log(u64),
    /// Covers its own stream's log up to `seq`. The `id` separates different attempts.
    Snapshot {
        seq: u64,
        id: String,
        index: u32,
        total: u32,
    },
    Info(u64),
    /// The given stream was removed by this one.
    Removed(String),
    /// Piece of the content of an attachment. Its bytes are not JSON nor compressed.
    Blob {
        /// 32 digits: the content id in the record of the attachment.
        id: String,
        index: u32,
        total: u32,
    },
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Meta { generation, id } => write!(f, "meta-{generation:010}-{id}"),
            Self::Object {
                epoch,
                stream,
                part,
            } => {
                write!(f, "{epoch}-{stream}-")?;
                match part {
                    Part::Log(seq) => write!(f, "l-{seq:012}"),
                    Part::Snapshot {
                        seq,
                        id,
                        index,
                        total,
                    } => write!(f, "s-{seq:012}-{id}-{index:05}-{total:05}"),
                    Part::Info(n) => write!(f, "i-{n:012}"),
                    Part::Removed(target) => write!(f, "r-{target}"),
                    Part::Blob { id, index, total } => {
                        write!(f, "b-{id}-{index:05}-{total:05}")
                    }
                }
            }
        }
    }
}

impl Name {
    /// `None` for foreign files and for object types this version does not know.
    pub(crate) fn parse(name: &str) -> Option<Self> {
        let parts: Vec<&str> = name.split('-').collect();
        let hex = |s: &str, len: usize| {
            (s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.to_owned())
        };
        let id = |s: &str| hex(s, 16);
        let parsed = match parts.as_slice() {
            ["meta", generation, i] => Self::Meta {
                generation: generation.parse().ok()?,
                id: id(i)?,
            },
            [epoch, stream, rest @ ..] => Self::Object {
                epoch: id(epoch)?,
                stream: id(stream)?,
                part: match rest {
                    ["l", seq] => Part::Log(seq.parse().ok()?),
                    ["s", seq, i, index, total] => Part::Snapshot {
                        seq: seq.parse().ok()?,
                        id: id(i)?,
                        index: index.parse().ok()?,
                        total: total.parse().ok()?,
                    },
                    ["i", n] => Part::Info(n.parse().ok()?),
                    ["r", target] => Part::Removed(id(target)?),
                    ["b", i, index, total] => {
                        let (index, total) = (index.parse().ok()?, total.parse().ok()?);
                        if index >= total {
                            return None;
                        }
                        Part::Blob {
                            id: hex(i, 32)?,
                            index,
                            total,
                        }
                    }
                    _ => return None,
                },
            },
            _ => return None,
        };
        // Only the canonical form: "l-1" and "l-000000000001" would be the same object.
        (parsed.to_string() == name).then_some(parsed)
    }
}

pub(crate) fn deflate(plain: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
    z.write_all(plain)?;
    Ok(Zeroizing::new(z.finish()?))
}

pub(crate) fn inflate(data: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(Vec::new());
    ZlibDecoder::new(data)
        .take(MAX_INFLATED)
        .read_to_end(&mut out)
        .map_err(|_| corrupted("compression"))?;
    Ok(out)
}

fn object_aad(header: &[u8], name: &str) -> Vec<u8> {
    [b"hostdeck/sync/object/", header, name.as_bytes()].concat()
}

/// The name goes in as authenticated data: the provider cannot swap one object for another.
pub(crate) fn seal<T: Serialize>(key: &SymmetricKey, name: &str, value: &T) -> Result<Vec<u8>> {
    let plain = Zeroizing::new(serde_json::to_vec(value)?);
    seal_bytes(key, name, &deflate(&plain)?)
}

/// For the pieces of attachments; everything else goes through [`seal`].
pub(crate) fn seal_bytes(key: &SymmetricKey, name: &str, plain: &[u8]) -> Result<Vec<u8>> {
    let header = [MAGIC[0], MAGIC[1], MAGIC[2], FORMAT, 1];
    let sealed = key.seal(&object_aad(&header, name), plain)?;
    Ok([&header[..], &sealed].concat())
}

pub(crate) fn open<T: DeserializeOwned>(key: &SymmetricKey, name: &str, data: &[u8]) -> Result<T> {
    serde_json::from_slice(&inflate(&open_bytes(key, name, data)?)?)
        .map_err(|_| corrupted("content"))
}

pub(crate) fn open_bytes(
    key: &SymmetricKey,
    name: &str,
    data: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    if data.len() < HEADER_LEN || !data.starts_with(MAGIC) {
        return Err(corrupted("header"));
    }
    let (header, sealed) = data.split_at(HEADER_LEN);
    if header[4] > READER {
        return Err(newer());
    }
    key.open(&object_aad(header, name), sealed)
        .map_err(|_| corrupted("authentication"))
}

/// Content of a log item or of a snapshot part.
#[derive(Serialize, Deserialize)]
pub(crate) struct Batch {
    pub changes: Vec<Change>,
}

/// Borrow of [`Batch`], to avoid cloning the content when writing.
#[derive(Serialize)]
pub(crate) struct BatchRef<'a> {
    pub changes: &'a [Change],
}

/// Data of the device that owns the stream.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Info {
    pub device_id: String,
    pub name: String,
    pub platform: String,
    pub last_seen: u64,
}

/// The only plaintext object: tells which epoch is in use and holds the sync key encrypted with the
/// key the master password opens.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Meta {
    format: u8,
    min_reader: u8,
    pub epoch: String,
    /// The data was migrated to another provider.
    #[serde(default)]
    pub moved: bool,
    slot: PasswordSlot,
    key: SealedKey,
    /// Proof, for whoever already has the sync key, that the content is legitimate.
    proof: String,
}

impl Meta {
    pub(crate) fn new(
        name: &str,
        epoch: &str,
        moved: bool,
        sync_key: &SymmetricKey,
        (slot, share_key): (PasswordSlot, SymmetricKey),
    ) -> Result<Self> {
        let aad = Self::aad(name, epoch, moved);
        Ok(Self {
            format: FORMAT,
            min_reader: 1,
            epoch: epoch.to_owned(),
            moved,
            slot,
            key: share_key.wrap(&aad, sync_key)?,
            proof: STANDARD.encode(sync_key.seal(&aad, b"")?),
        })
    }

    fn aad(name: &str, epoch: &str, moved: bool) -> Vec<u8> {
        format!("hostdeck/sync/meta/v1/{name}/{epoch}/{moved}").into_bytes()
    }

    pub(crate) fn to_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(self)?)
    }

    pub(crate) fn from_bytes(data: &[u8]) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Probe {
            min_reader: u8,
        }
        let probe: Probe = serde_json::from_slice(data).map_err(|_| corrupted("metadata"))?;
        if probe.min_reader > READER {
            return Err(newer());
        }
        serde_json::from_slice(data).map_err(|_| corrupted("metadata"))
    }

    /// Blocking (Argon2). A wrong password returns `WrongPassword`.
    pub(crate) fn unlock(
        &self,
        name: &str,
        password: &hostdeck_core::Secret,
    ) -> Result<SymmetricKey> {
        self.slot
            .open(password)?
            .unwrap(&Self::aad(name, &self.epoch, self.moved), &self.key)
            .map_err(|_| corrupted("metadata"))
    }

    pub(crate) fn verify(&self, name: &str, sync_key: &SymmetricKey) -> Result<()> {
        STANDARD
            .decode(&self.proof)
            .ok()
            .and_then(|p| {
                sync_key
                    .open(&Self::aad(name, &self.epoch, self.moved), &p)
                    .ok()
            })
            .map(drop)
            .ok_or_else(|| corrupted("metadata"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_reject_foreign_files() {
        let object = |part| Name::Object {
            epoch: "00112233445566aa".into(),
            stream: "ffeeddccbbaa9988".into(),
            part,
        };
        for name in [
            Name::Meta {
                generation: 3,
                id: "0011223344556677".into(),
            },
            object(Part::Log(7)),
            object(Part::Snapshot {
                seq: 9,
                id: "0123456789abcdef".into(),
                index: 0,
                total: 2,
            }),
            object(Part::Info(1)),
            object(Part::Removed("0123456789abcdef".into())),
            object(Part::Blob {
                id: "0123456789abcdef0123456789abcdef".into(),
                index: 1,
                total: 2,
            }),
        ] {
            assert_eq!(Name::parse(&name.to_string()), Some(name));
        }
        for bad in [
            "",
            "readme.txt",
            "meta-1-0011223344556677",
            "00112233445566aa-ffeeddccbbaa9988-l-7",
            "00112233445566aa-ffeeddccbbaa9988-z-000000000007",
            "00112233445566aa-ffeeddccbbaa9988-b-0123456789abcdef-00000-00001",
            "00112233445566aa-ffeeddccbbaa9988-b-0123456789abcdef0123456789abcdef-00002-00002",
        ] {
            assert_eq!(Name::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn objects_are_bound_to_name_and_version() {
        let key = SymmetricKey::random().unwrap();
        let data = seal(&key, "a", &"payload").unwrap();
        assert_eq!(open::<String>(&key, "a", &data).unwrap(), "payload");
        assert_eq!(
            open::<String>(&key, "b", &data).unwrap_err().code,
            ErrorCode::Corrupted
        );
        for i in 0..data.len() {
            assert!(open::<String>(&key, "a", &data[..i]).is_err());
        }
        // A tampered header also fails; a higher version is refused before decrypting.
        let mut other = data.clone();
        other[3] = 2;
        assert_eq!(
            open::<String>(&key, "a", &other).unwrap_err().code,
            ErrorCode::Corrupted
        );
        let mut newer = data;
        newer[4] = 2;
        assert_eq!(
            open::<String>(&key, "a", &newer).unwrap_err().code,
            ErrorCode::NewerFormat
        );
    }

    /// What a version without attachments relies on: a type letter it does not know, and a header
    /// it would accept.
    #[test]
    fn attachments_do_not_raise_the_minimum_reader() {
        let key = SymmetricKey::random().unwrap();
        let name =
            "00112233445566aa-ffeeddccbbaa9988-b-0123456789abcdef0123456789abcdef-00000-00001";
        assert!(!["l", "s", "i", "r"].contains(&name.split('-').nth(2).unwrap()));
        let data = seal_bytes(&key, name, b"\x00\xff").unwrap();
        assert_eq!(&data[..5], b"HDK\x01\x01");
        assert_eq!(&open_bytes(&key, name, &data).unwrap()[..], b"\x00\xff");
        assert!(open_bytes(&key, "other", &data).is_err());
    }

    #[test]
    fn metadata_detects_tampering_and_newer_versions() {
        let password = hostdeck_core::Secret::new("pw");
        let envelope =
            PasswordSlot::create(&password, hostdeck_vault::KdfParams::INSECURE_FAST).unwrap();
        let key = SymmetricKey::random().unwrap();
        let meta = Meta::new("m", "e", false, &key, envelope).unwrap();
        let mut back = Meta::from_bytes(&meta.to_bytes().unwrap()).unwrap();
        assert_eq!(back.unlock("m", &password).unwrap().expose(), key.expose());
        back.verify("m", &key).unwrap();
        assert!(back.verify("other", &key).is_err());
        back.moved = true;
        assert!(back.verify("m", &key).is_err());
        assert_eq!(
            Meta::from_bytes(br#"{"minReader":2,"x":[]}"#)
                .err()
                .unwrap()
                .code,
            ErrorCode::NewerFormat
        );
    }
}
