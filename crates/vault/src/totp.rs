//! One-time codes (RFC 6238).
use hmac::{Hmac, KeyInit, Mac};
use hostdeck_core::model::TotpCode;
use hostdeck_core::{Error, Result, Secret};
use sha1::Sha1;
use sha2::{Sha256, Sha512};
use zeroize::Zeroizing;

#[derive(Clone, Copy)]
enum Algorithm {
    Sha1,
    Sha256,
    Sha512,
}

pub struct Totp {
    key: Zeroizing<Vec<u8>>,
    algorithm: Algorithm,
    digits: u32,
    period: u32,
}

fn invalid() -> Error {
    Error::invalid("not a valid one-time code key")
}

impl Totp {
    /// Accepts the Base32 key, with spaces or hyphens, or an `otpauth://totp` address.
    pub fn parse(value: &Secret) -> Result<Self> {
        let value = value.expose().trim();
        let mut totp = Self {
            key: Zeroizing::default(),
            algorithm: Algorithm::Sha1,
            digits: 6,
            period: 30,
        };
        let is_address = value
            .get(..10)
            .is_some_and(|p| p.eq_ignore_ascii_case("otpauth://"));
        if !is_address {
            totp.key = base32(value)?;
            return Ok(totp);
        }
        let rest = &value[10..];
        if !rest
            .get(..5)
            .is_some_and(|t| t.eq_ignore_ascii_case("totp/") || t.eq_ignore_ascii_case("totp?"))
        {
            return Err(invalid());
        }
        let query = rest.split_once('?').ok_or_else(invalid)?.1;
        let query = query.split('#').next().unwrap_or_default();
        for pair in query.split('&') {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            match name.to_ascii_lowercase().as_str() {
                "secret" => totp.key = base32(&value.replace("%3D", "").replace("%3d", ""))?,
                "algorithm" => {
                    totp.algorithm = match value.to_ascii_uppercase().as_str() {
                        "SHA1" => Algorithm::Sha1,
                        "SHA256" => Algorithm::Sha256,
                        "SHA512" => Algorithm::Sha512,
                        _ => return Err(invalid()),
                    }
                }
                "digits" => totp.digits = number(value, 6..=8)?,
                "period" => totp.period = number(value, 1..=3600)?,
                _ => {}
            }
        }
        if totp.key.is_empty() {
            return Err(invalid());
        }
        Ok(totp)
    }

    pub fn at(&self, unix_secs: u64) -> Result<TotpCode> {
        let period = u64::from(self.period);
        let counter = (unix_secs / period).to_be_bytes();
        let hash = match self.algorithm {
            Algorithm::Sha1 => mac::<Hmac<Sha1>>(&self.key, &counter)?,
            Algorithm::Sha256 => mac::<Hmac<Sha256>>(&self.key, &counter)?,
            Algorithm::Sha512 => mac::<Hmac<Sha512>>(&self.key, &counter)?,
        };
        let offset = usize::from(hash.last().copied().unwrap_or(0) & 0x0f);
        let word = hash
            .get(offset..offset + 4)
            .and_then(|b| <[u8; 4]>::try_from(b).ok())
            .ok_or_else(invalid)?;
        let number = (u32::from_be_bytes(word) & 0x7fff_ffff) % 10_u32.pow(self.digits);
        Ok(TotpCode {
            code: format!("{number:0width$}", width = self.digits as usize),
            period_secs: self.period,
            remaining_secs: self.period - u32::try_from(unix_secs % period).unwrap_or(0),
        })
    }
}

fn number(value: &str, allowed: std::ops::RangeInclusive<u32>) -> Result<u32> {
    value
        .parse()
        .ok()
        .filter(|n| allowed.contains(n))
        .ok_or_else(invalid)
}

fn mac<M: Mac + KeyInit>(key: &[u8], message: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let mut mac = <M as KeyInit>::new_from_slice(key).map_err(|_| invalid())?;
    mac.update(message);
    Ok(Zeroizing::new(mac.finalize().into_bytes().to_vec()))
}

fn base32(text: &str) -> Result<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(Vec::with_capacity(text.len()));
    let (mut buffer, mut bits) = (0_u32, 0);
    for c in text.trim_end_matches('=').chars() {
        let value = match c.to_ascii_uppercase() {
            c @ 'A'..='Z' => c as u32 - 'A' as u32,
            c @ '2'..='7' => c as u32 - '2' as u32 + 26,
            ' ' | '-' => continue,
            _ => return Err(invalid()),
        };
        buffer = (buffer << 5 | value) & 0xfff;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits & 0xff) as u8);
        }
    }
    if out.is_empty() {
        return Err(invalid());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(value: &str, at: u64) -> String {
        Totp::parse(&Secret::new(value))
            .unwrap()
            .at(at)
            .unwrap()
            .code
    }

    /// Test vectors of RFC 6238, appendix B.
    #[test]
    fn rfc_vectors() {
        let k20 = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        let k32 = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZA";
        let k64 = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNA";
        for (key, algorithm, codes) in [
            (
                k20,
                "SHA1",
                ["94287082", "07081804", "14050471", "65353130"],
            ),
            (
                k32,
                "SHA256",
                ["46119246", "68084774", "67062674", "77737706"],
            ),
            (
                k64,
                "SHA512",
                ["90693936", "25091201", "99943326", "47863826"],
            ),
        ] {
            let address = format!("otpauth://totp/x?secret={key}&algorithm={algorithm}&digits=8");
            for (at, want) in [59, 1_111_111_109, 1_111_111_111, 20_000_000_000]
                .into_iter()
                .zip(codes)
            {
                assert_eq!(code(&address, at), want, "{algorithm} {at}");
            }
        }
    }

    #[test]
    fn accepted_forms() {
        assert_eq!(
            code("gezd gnbv-gy3t qojq gezd gnbv gy3t qojq", 59),
            "287082"
        );
        let c = Totp::parse(&Secret::new(
            "OTPAUTH://TOTP/a:b?period=60&secret=GEZDGNBV%3D",
        ))
        .unwrap()
        .at(61)
        .unwrap();
        assert_eq!((c.period_secs, c.remaining_secs), (60, 59));
        for bad in [
            "",
            "abc1",
            "otpauth://hotp/x?secret=GEZDGNBV&counter=1",
            "otpauth://totp/x",
            "otpauth://totp/x?secret=GEZDGNBV&digits=20",
            "otpauth://totp/x?secret=GEZDGNBV&period=0",
            "otpauth:çç",
        ] {
            assert!(Totp::parse(&Secret::new(bad)).is_err(), "{bad}");
        }
    }
}
