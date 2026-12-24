//! Kit de recuperação: chave aleatória em Base32 de Crockford (sem letras ambíguas), com checksum.
use hostdeck_core::{Error, Result, Secret};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::SymmetricKey;

const PREFIX: &str = "HD1";
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// 32 bytes de chave e 5 de checksum: 296 bits em 60 caracteres (12 grupos de 5).
const LEN: usize = 37;
const CHARS: usize = 60;

pub(crate) fn encode(key: &SymmetricKey) -> Secret {
    let mut data = Zeroizing::new([0u8; LEN]);
    data[..32].copy_from_slice(key.expose());
    data[32..].copy_from_slice(&checksum(key.expose()));
    let mut out = Zeroizing::new(String::with_capacity(PREFIX.len() + CHARS + CHARS / 5));
    out.push_str(PREFIX);
    let (mut acc, mut bits, mut count) = (0u32, 0u32, 0usize);
    let mut push = |v: u32| {
        if count.is_multiple_of(5) {
            out.push('-');
        }
        count += 1;
        out.push(char::from(ALPHABET[(v & 31) as usize]));
    };
    for byte in data.iter() {
        acc = (acc << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            push(acc >> bits);
        }
        acc &= (1 << bits) - 1;
    }
    if bits > 0 {
        push(acc << (5 - bits));
    }
    Secret::new(out.as_str())
}

/// Aceita minúsculas, espaços, quebras de linha e as trocas comuns O/0 e I/L/1.
pub(crate) fn decode(text: &Secret) -> Result<SymmetricKey> {
    let clean: Zeroizing<String> = Zeroizing::new(
        text.expose()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect(),
    );
    // O próprio prefixo pode vir com a troca de 1 por I ou L.
    let body = ["HD1", "HDI", "HDL"]
        .iter()
        .find_map(|p| clean.strip_prefix(p).filter(|rest| rest.len() == CHARS))
        .unwrap_or(&clean);
    if body.len() != CHARS {
        return Err(Error::invalid("recovery kit is incomplete"));
    }
    let mut data = Zeroizing::new([0u8; LEN]);
    let (mut acc, mut bits, mut n) = (0u32, 0u32, 0usize);
    for c in body.bytes() {
        let c = match c {
            b'O' => b'0',
            b'I' | b'L' => b'1',
            c => c,
        };
        let v = ALPHABET
            .iter()
            .position(|a| *a == c)
            .ok_or_else(|| Error::invalid("recovery kit has an invalid character"))?;
        acc = (acc << 5) | v as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            if let Some(slot) = data.get_mut(n) {
                *slot = (acc >> bits) as u8;
            }
            n += 1;
            acc &= (1 << bits) - 1;
        }
    }
    if checksum(&data[..32]) != data[32..] {
        return Err(Error::invalid("recovery kit has a typing error"));
    }
    SymmetricKey::from_slice(&data[..32])
}

fn checksum(key: &[u8]) -> [u8; LEN - 32] {
    let hash = Sha256::new()
        .chain_update(b"hostdeck/recovery/v1")
        .chain_update(key)
        .finalize();
    let mut out = [0; LEN - 32];
    out.copy_from_slice(&hash[..LEN - 32]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hostdeck_core::ErrorCode;

    #[test]
    fn round_trip_tolerates_formatting() {
        let key = SymmetricKey::random().unwrap();
        let kit = encode(&key);
        assert_eq!(kit.expose().len(), 3 + 60 + 12);
        assert_eq!(decode(&kit).unwrap().expose(), key.expose());
        let messy = kit
            .expose()
            .to_lowercase()
            .replace('-', " \n")
            .replace('0', "o")
            .replace('1', "l");
        for text in [messy.as_str(), messy.trim_start_matches("hdl")] {
            assert_eq!(decode(&Secret::new(text)).unwrap().expose(), key.expose());
        }
    }

    #[test]
    fn typo_is_reported_before_trying_the_key() {
        let kit = encode(&SymmetricKey::random().unwrap());
        let last = kit.expose().chars().nth(10).unwrap();
        let mut chars: Vec<char> = kit.expose().chars().collect();
        chars[10] = if last == 'A' { 'B' } else { 'A' };
        let typo = Secret::new(chars.into_iter().collect::<String>());
        let err = decode(&typo).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(!err.message.contains(kit.expose()));
        assert!(decode(&Secret::new("HD1-ABC")).is_err());
    }
}
