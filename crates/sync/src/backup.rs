//! Backup manual em um único arquivo cifrado por senha própria.
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_store::{PlainRecord, Store};
use hostdeck_vault::{KdfParams, PasswordSlot};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio::io::AsyncWriteExt;
use zeroize::Zeroizing;

use crate::format::{deflate, inflate};

const MAGIC: &[u8; 4] = b"HDBK";
const FORMAT: u8 = 1;

#[derive(Serialize, Deserialize)]
struct Content {
    created_at: u64,
    records: Vec<PlainRecord>,
}

fn not_a_backup() -> Error {
    Error::new(ErrorCode::Corrupted, "file is not a valid Hostdeck backup")
}

/// Exporta todos os registros, inclusive senhas e chaves privadas. Histórico de queries e
/// configuração de sync ficam de fora.
pub async fn export_backup(store: &Store, path: &Path, password: Secret) -> Result<()> {
    if password.is_empty() {
        return Err(Error::invalid("password cannot be empty"));
    }
    let content = Content {
        created_at: store.now(),
        records: store.export_records().await?,
    };
    let data = tokio::task::spawn_blocking(move || encode(&content, &password))
        .await
        .map_err(|_| Error::internal("background task failed"))??;
    // Um backup anterior só é substituído quando o novo está inteiro no disco.
    let mut name = path
        .file_name()
        .ok_or_else(|| Error::invalid("invalid backup path"))?
        .to_owned();
    name.push(".tmp");
    let temp = path.with_file_name(name);
    let written = async {
        let mut file = tokio::fs::File::create(&temp).await?;
        file.write_all(&data).await?;
        file.sync_all().await?;
        drop(file);
        tokio::fs::rename(&temp, path).await
    }
    .await;
    if let Err(e) = written {
        let _ = tokio::fs::remove_file(&temp).await;
        return Err(e.into());
    }
    Ok(())
}

/// Restaura um backup sobre os dados atuais: o conteúdo do arquivo prevalece e o que não está
/// nele é mantido. Devolve quantos registros mudaram.
pub async fn import_backup(store: &Store, path: &Path, password: Secret) -> Result<usize> {
    let data = tokio::fs::read(path).await?;
    let content = tokio::task::spawn_blocking(move || decode(&data, &password))
        .await
        .map_err(|_| Error::internal("background task failed"))??;
    store.import_records(content.records).await
}

/// `MAGIC | versão | tamanho do envelope (u32 LE) | envelope JSON | conteúdo cifrado`. Tudo que
/// vem antes do conteúdo entra como dado autenticado.
fn encode(content: &Content, password: &Secret) -> Result<Vec<u8>> {
    let (slot, key) = PasswordSlot::create(password, KdfParams::default())?;
    let slot = serde_json::to_vec(&slot)?;
    let len = u32::try_from(slot.len()).map_err(|_| Error::internal("envelope too large"))?;
    let mut out = [MAGIC, &[FORMAT][..], &len.to_le_bytes(), &slot].concat();
    let plain = Zeroizing::new(serde_json::to_vec(content)?);
    let sealed = key.seal(&out, &deflate(&plain)?)?;
    out.extend_from_slice(&sealed);
    Ok(out)
}

fn decode(data: &[u8], password: &Secret) -> Result<Content> {
    let rest = data.strip_prefix(MAGIC).ok_or_else(not_a_backup)?;
    let (version, rest) = rest.split_first().ok_or_else(not_a_backup)?;
    if *version > FORMAT {
        return Err(Error::new(
            ErrorCode::NewerFormat,
            "backup was created by a newer version of the app",
        ));
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_or_newer_files_are_refused() {
        let content = Content {
            created_at: 1,
            records: Vec::new(),
        };
        let pw = Secret::new("pw");
        let data = encode(&content, &pw).unwrap();
        assert!(decode(&data, &pw).is_ok());
        let code = |d: &[u8], p: &str| decode(d, &Secret::new(p)).err().unwrap().code;
        assert_eq!(code(&data, "other"), ErrorCode::WrongPassword);
        assert_eq!(code(&data[..data.len() - 1], "pw"), ErrorCode::Corrupted);
        assert_eq!(code(&data[..6], "pw"), ErrorCode::Corrupted);
        assert_eq!(code(b"zip", "pw"), ErrorCode::Corrupted);
        let mut newer = data;
        newer[4] = 2;
        assert_eq!(code(&newer, "pw"), ErrorCode::NewerFormat);
    }
}
