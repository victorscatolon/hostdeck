//! Version, security type and login.
use super::{STEP, closed, limited, lost, printable};
use crate::DesktopTarget;
use aes::cipher::{BlockCipherEncrypt, KeyInit};
use hostdeck_core::ssh::{AuthPrompt, AuthPromptField, SshDelegate};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use md5::{Digest, Md5};
use num_bigint::BigUint;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const NONE: u8 = 1;
const VNC: u8 = 2;
const APPLE: u8 = 30;
const MAX_REASON: u32 = 4096;
/// Apple uses 128 bytes.
const MAX_DH: usize = 256;

pub(super) async fn login(
    read: &mut (impl AsyncRead + Unpin),
    write: &mut (impl AsyncWrite + Unpin),
    target: &DesktopTarget,
    delegate: &dyn SshDelegate,
) -> Result<()> {
    let (minor, kind) = limited(STEP, async {
        let minor = version(read, write).await?;
        let offered = offers(read, minor).await?;
        let kind = choose(&offered, !target.username.is_empty())?;
        Ok((minor, kind))
    })
    .await?;
    let (user, password) = credentials(kind, target, delegate).await?;
    limited(STEP, async {
        if minor > 3 {
            send(write, &[kind]).await?;
        }
        match kind {
            VNC => {
                let mut challenge = [0; 16];
                read.read_exact(&mut challenge).await.map_err(lost)?;
                vnc_answer(&password, &mut challenge);
                send(write, &challenge).await?;
            }
            APPLE => apple(read, write, &user, &password).await?,
            // Before 3.8, a login that does not exist has no result.
            _ if minor < 8 => return Ok(()),
            _ => {}
        }
        if read.read_u32().await.map_err(lost)? == 0 {
            return Ok(());
        }
        let reason = if minor >= 8 { reason(read).await } else { None };
        Err(if kind == NONE {
            refused(reason)
        } else {
            Error::new(
                ErrorCode::AuthFailed,
                reason.unwrap_or_else(|| "the VNC server refused the password".into()),
            )
        })
    })
    .await
}

async fn send(write: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> Result<()> {
    write.write_all(bytes).await.map_err(lost)?;
    write.flush().await.map_err(lost)
}

/// Agrees on a version and returns its minor number: 3, 7 or 8. macOS says 3.889, and others 4 or 5.
async fn version(
    read: &mut (impl AsyncRead + Unpin),
    write: &mut (impl AsyncWrite + Unpin),
) -> Result<u8> {
    let mut line = [0; 12];
    read.read_exact(&mut line).await.map_err(lost)?;
    let number = |digits: &[u8]| {
        digits.iter().try_fold(0u32, |n, d| {
            d.is_ascii_digit().then(|| n * 10 + u32::from(d - b'0'))
        })
    };
    let [b'R', b'F', b'B', b' ', major @ .., b'\n'] = &line else {
        return Err(not_vnc());
    };
    let (Some(major), b'.', Some(minor)) = (number(&major[..3]), major[3], number(&major[4..]))
    else {
        return Err(not_vnc());
    };
    let minor = match (major, minor) {
        (0..=2, _) => return Err(not_vnc()),
        (3, 0..=6) => 3,
        (3, 7) => 7,
        _ => 8,
    };
    send(write, format!("RFB 003.00{minor}\n").as_bytes()).await?;
    Ok(minor)
}

fn not_vnc() -> Error {
    Error::invalid("the server at this address is not a VNC server")
}

async fn offers(read: &mut (impl AsyncRead + Unpin), minor: u8) -> Result<Vec<u8>> {
    // In 3.3 the server decides.
    let offered = if minor == 3 {
        let kind = read.read_u32().await.map_err(lost)?;
        if kind == 0 {
            Vec::new()
        } else {
            vec![u8::try_from(kind).map_err(|_| not_vnc())?]
        }
    } else {
        let mut kinds = vec![0; usize::from(read.read_u8().await.map_err(lost)?)];
        read.read_exact(&mut kinds).await.map_err(lost)?;
        kinds
    };
    if offered.is_empty() {
        return Err(refused(reason(read).await));
    }
    Ok(offered)
}

/// Before the login, or without one: there is no password to correct.
fn refused(reason: Option<String>) -> Error {
    match reason {
        Some(reason) => Error::new(
            ErrorCode::Network,
            format!("the VNC server refused the connection: {reason}"),
        ),
        None => closed(),
    }
}

async fn reason(read: &mut (impl AsyncRead + Unpin)) -> Option<String> {
    let text = async {
        let length = read.read_u32().await.ok()?.min(MAX_REASON);
        let mut text = vec![0; usize::try_from(length).ok()?];
        read.read_exact(&mut text).await.ok()?;
        Some(printable(&text)).filter(|t| !t.trim().is_empty())
    };
    // Some servers just close.
    tokio::time::timeout(Duration::from_secs(2), text)
        .await
        .ok()?
}

/// An Apple login, for whoever has an account there, goes straight to that user's screen.
fn choose(offered: &[u8], has_user: bool) -> Result<u8> {
    let order = if has_user {
        [NONE, APPLE, VNC]
    } else {
        [NONE, VNC, APPLE]
    };
    if let Some(kind) = order.into_iter().find(|k| offered.contains(k)) {
        return Ok(kind);
    }
    let names: Vec<_> = offered.iter().map(|k| name(*k)).collect();
    Err(Error::new(
        ErrorCode::Unsupported,
        format!(
            "the VNC server only accepts logins that are not supported: {}",
            names.join(", ")
        ),
    ))
}

fn name(kind: u8) -> String {
    match kind {
        5 | 129 => "RA2",
        6 | 130 => "RA2ne",
        16 => "Tight",
        17 => "UltraVNC",
        18 => "TLS",
        19 => "VeNCrypt",
        20 => "SASL",
        21 => "MD5",
        22 => "xvp",
        33 | 35 | 36 => "Apple",
        113 => "MS-Logon II",
        other => return format!("type {other}"),
    }
    .into()
}

async fn credentials(
    kind: u8,
    target: &DesktopTarget,
    delegate: &dyn SshDelegate,
) -> Result<(Secret, Secret)> {
    let mut user = Secret::new(target.username.clone());
    let mut password = target.password.clone();
    let ask_user = kind == APPLE && user.is_empty();
    let ask_password = kind != NONE && password.is_none();
    if ask_user || ask_password {
        let mut prompts = Vec::new();
        if ask_user {
            prompts.push(AuthPromptField {
                label: "user name".into(),
                echo: true,
            });
        }
        if ask_password {
            let label = if kind == VNC || ask_user {
                "password".into()
            } else {
                format!("{} · password", target.username)
            };
            prompts.push(AuthPromptField { label, echo: false });
        }
        let prompt = AuthPrompt {
            host_label: target.address.clone(),
            name: String::new(),
            instructions: String::new(),
            prompts,
        };
        let mut answers = delegate.answer_prompts(prompt).await?.into_iter();
        if ask_user {
            user = answers.next().ok_or_else(Error::cancelled)?;
        }
        if ask_password {
            password = Some(answers.next().ok_or_else(Error::cancelled)?);
        }
    }
    Ok((user, password.unwrap_or_default()))
}

/// Encrypts the challenge with DES, taking up to eight characters of the password as the key. The
/// protocol reads the bits of each byte backwards.
fn vnc_answer(password: &Secret, challenge: &mut [u8; 16]) {
    let mut key = [0u8; 8];
    for (k, byte) in key.iter_mut().zip(password.expose().bytes()) {
        *k = byte.reverse_bits();
    }
    let des = des::Des::new(&key.into());
    for block in challenge.as_chunks_mut::<8>().0 {
        des.encrypt_block(block.into());
    }
}

/// Diffie-Hellman, whose secret encrypts the user and the password with AES. It does not prove who
/// the server is.
async fn apple(
    read: &mut (impl AsyncRead + Unpin),
    write: &mut (impl AsyncWrite + Unpin),
    user: &Secret,
    password: &Secret,
) -> Result<()> {
    let generator = BigUint::from(read.read_u16().await.map_err(lost)?);
    let length = usize::from(read.read_u16().await.map_err(lost)?);
    if !(16..=MAX_DH).contains(&length) {
        return Err(bad_key());
    }
    let mut prime = vec![0; length];
    read.read_exact(&mut prime).await.map_err(lost)?;
    let mut theirs = vec![0; length];
    read.read_exact(&mut theirs).await.map_err(lost)?;
    let mut secret = vec![0; length];
    let mut block = [0; 128];
    for random in [&mut secret[..], &mut block] {
        getrandom::fill(random).map_err(|e| Error::internal(format!("no random numbers: {e}")))?;
    }
    let (block, public) = apple_answer(
        &generator,
        &BigUint::from_bytes_be(&prime),
        &BigUint::from_bytes_be(&theirs),
        &BigUint::from_bytes_be(&secret),
        block,
        (user, password),
        length,
    )?;
    send(write, &[&block[..], &public].concat()).await
}

fn bad_key() -> Error {
    Error::invalid("the VNC server sent an invalid key for the Apple login")
}

/// `block` comes with random bytes, which stay after the end of each text.
fn apple_answer(
    generator: &BigUint,
    prime: &BigUint,
    theirs: &BigUint,
    secret: &BigUint,
    mut block: [u8; 128],
    (user, password): (&Secret, &Secret),
    length: usize,
) -> Result<([u8; 128], Vec<u8>)> {
    let one = BigUint::from(1u8);
    // An even or tiny modulus, or a key without a secret, would reveal the password.
    if !prime.bit(0) || *prime <= BigUint::from(3u8) || *generator <= one || *theirs <= one {
        return Err(bad_key());
    }
    if *theirs >= prime - &one {
        return Err(bad_key());
    }
    let shared = padded(&theirs.modpow(secret, prime), length);
    let public = padded(&generator.modpow(secret, prime), length);
    for (field, text) in block
        .as_chunks_mut::<64>()
        .0
        .iter_mut()
        .zip([user, password])
    {
        let text = text.expose().as_bytes();
        let Some(end) = field.get_mut(text.len()) else {
            return Err(Error::new(
                ErrorCode::AuthFailed,
                "the Apple login takes at most 63 bytes in the user and in the password",
            ));
        };
        *end = 0;
        field[..text.len()].copy_from_slice(text);
    }
    let aes = aes::Aes128::new(&Md5::digest(&shared));
    for part in block.as_chunks_mut::<16>().0 {
        aes.encrypt_block(part.into());
    }
    Ok((block, public))
}

fn padded(n: &BigUint, length: usize) -> Vec<u8> {
    let bytes = n.to_bytes_be();
    let mut out = vec![0; length.saturating_sub(bytes.len())];
    out.extend(bytes);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockCipherDecrypt;

    #[test]
    fn prefers_the_account_when_there_is_a_user() {
        assert_eq!(choose(&[APPLE, VNC], true).unwrap(), APPLE);
        assert_eq!(choose(&[APPLE, VNC], false).unwrap(), VNC);
        assert_eq!(choose(&[APPLE, 33], false).unwrap(), APPLE);
        assert_eq!(choose(&[VNC, NONE], true).unwrap(), NONE);
        let e = choose(&[19, 5, 99], false).unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported);
        assert!(e.message.ends_with("VeNCrypt, RA2, type 99"), "{e}");
    }

    #[test]
    fn the_apple_login_reaches_the_server() {
        let n = |v: u64| BigUint::from(v);
        let prime = n(0xffff_ffff_ffff_ffc5);
        let (ours, theirs) = (n(123_456_789), n(987_654_321));
        let login = (&Secret::new("ana"), &Secret::new("sênha"));
        let answer = |peer: &BigUint, prime: &BigUint| {
            apple_answer(&n(5), prime, peer, &ours, [9; 128], login, 16)
        };
        let (mut block, public) = answer(&n(5).modpow(&theirs, &prime), &prime).unwrap();
        assert_eq!(public.len(), 16);
        let shared = BigUint::from_bytes_be(&public).modpow(&theirs, &prime);
        let aes = aes::Aes128::new(&Md5::digest(padded(&shared, 16)));
        for part in block.as_chunks_mut::<16>().0 {
            aes.decrypt_block(part.into());
        }
        assert_eq!(&block[..5], b"ana\0\x09");
        assert_eq!(&block[64..71], "sênha\0".as_bytes());
        for peer in [n(0), n(1), &prime - n(1), prime.clone()] {
            assert!(answer(&peer, &prime).is_err());
        }
        for prime in [n(0), n(1), n(1024)] {
            assert!(answer(&n(2), &prime).is_err());
        }
    }
}
