//! NTLM v2 (MS-NLMP). The three messages belong to one connection.
use super::challenge::parse;
use super::param;
use crate::Auth;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hmac::digest::KeyInit;
use hmac::{Hmac, Mac};
use hostdeck_core::{Error, ErrorCode, Result};
use md4::{Digest, Md4};
use md5::Md5;

const SIGNATURE: &[u8; 8] = b"NTLMSSP\0";
/// Unicode, request target, NTLM, always sign, extended session security, target info, 128 and 56.
const FLAGS: u32 = 0x0000_0001
    | 0x0000_0004
    | 0x0000_0200
    | 0x0000_8000
    | 0x0008_0000
    | 0x0080_0000
    | 0x2000_0000
    | 0x8000_0000;

/// First message, without the names of this computer.
pub(crate) fn negotiate() -> Vec<u8> {
    let mut out = SIGNATURE.to_vec();
    out.extend(1u32.to_le_bytes());
    out.extend(FLAGS.to_le_bytes());
    out.extend([0; 16]);
    out
}

/// Which scheme the server offers, and its message if it is already in the middle.
pub(crate) fn offered<'a>(
    headers: impl IntoIterator<Item = &'a str>,
) -> Option<(&'static str, Option<Vec<u8>>)> {
    let found = parse(headers);
    ["NTLM", "Negotiate"].into_iter().find_map(|scheme| {
        let challenge = found
            .iter()
            .find(|c| c.scheme.eq_ignore_ascii_case(scheme))?;
        let message = STANDARD
            .decode(&challenge.token)
            .ok()
            .filter(|m| m.starts_with(SIGNATURE));
        Some((scheme, message))
    })
}

pub(crate) fn header(scheme: &str, message: &[u8]) -> String {
    format!("{scheme} {}", STANDARD.encode(message))
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn hmac(key: &[u8], parts: &[&[u8]]) -> Result<[u8; 16]> {
    let mut mac =
        Hmac::<Md5>::new_from_slice(key).map_err(|_| Error::internal("invalid key for HMAC"))?;
    for part in parts {
        mac.update(part);
    }
    Ok(mac.finalize().into_bytes().into())
}

/// Third message. `binding` ties it to the TLS connection.
pub(crate) fn authenticate(
    auth: &Auth,
    negotiate: &[u8],
    challenge: &[u8],
    binding: Option<[u8; 16]>,
) -> Result<Vec<u8>> {
    let now = (crate::now() + 11_644_473_600_000) * 10_000;
    respond(
        auth,
        negotiate,
        challenge,
        binding,
        crate::payload::random()?,
        now,
    )
}

fn respond(
    auth: &Auth,
    negotiate: &[u8],
    challenge: &[u8],
    binding: Option<[u8; 16]>,
    client: [u8; 8],
    now: u64,
) -> Result<Vec<u8>> {
    let invalid = || Error::new(ErrorCode::Network, "invalid NTLM message from the server");
    let server: [u8; 8] = challenge
        .get(24..32)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(invalid)?;
    let number = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            challenge.get(at..at + 4)?.try_into().ok()?,
        ))
    };
    let flags = number(20).ok_or_else(invalid)?;
    let info = if flags & 0x0080_0000 == 0 {
        &[]
    } else {
        let size = (number(40).ok_or_else(invalid)? & 0xffff) as usize;
        let from = number(44).ok_or_else(invalid)? as usize;
        challenge
            .get(from..from.saturating_add(size))
            .ok_or_else(invalid)?
    };

    let user = param(auth, "username");
    let (domain, user) = match user.split_once('\\') {
        Some((domain, user)) => (domain, user),
        None => (param(auth, "domain").trim(), user),
    };
    let keys = Keys::new(user, domain, param(auth, "password"))?;
    let pairs = target_info(info).ok_or_else(invalid)?;
    let time = pairs
        .iter()
        .find(|(id, _)| *id == 7)
        .and_then(|(_, v)| <[u8; 8]>::try_from(*v).ok());
    let mut own = Vec::new();
    for (id, value) in pairs.iter().filter(|(id, _)| !matches!(id, 6 | 10)) {
        push_pair(&mut own, *id, value);
    }
    if time.is_some() {
        // Says that there is an integrity code.
        push_pair(&mut own, 6, &2u32.to_le_bytes());
    }
    if let Some(binding) = binding {
        push_pair(&mut own, 10, &binding);
    }
    push_pair(&mut own, 0, &[]);

    let mut blob = vec![1, 1, 0, 0, 0, 0, 0, 0];
    blob.extend(time.unwrap_or(now.to_le_bytes()));
    blob.extend(client);
    blob.extend([0; 4]);
    blob.extend(&own);
    blob.extend([0; 4]);
    let proof = hmac(&keys.v2, &[&server, &blob])?;
    let mut nt = proof.to_vec();
    nt.extend(&blob);
    let lm = if time.is_some() {
        vec![0; 24]
    } else {
        let mut lm = hmac(&keys.v2, &[&server, &client])?.to_vec();
        lm.extend(client);
        lm
    };

    const HEADER: usize = 88;
    let mut body: Vec<u8> = Vec::new();
    let mut fields = Vec::new();
    let unicode = flags & 1 != 0;
    let encode = |text: &str| {
        if unicode {
            utf16(text)
        } else {
            text.as_bytes().to_vec()
        }
    };
    for part in [
        lm,
        nt,
        encode(domain),
        encode(user),
        encode(param(auth, "workstation")),
        Vec::new(),
    ] {
        let size = u16::try_from(part.len()).map_err(|_| invalid())?;
        fields.extend(size.to_le_bytes());
        fields.extend(size.to_le_bytes());
        fields.extend(((HEADER + body.len()) as u32).to_le_bytes());
        body.extend(part);
    }
    let mut out = SIGNATURE.to_vec();
    out.extend(3u32.to_le_bytes());
    out.extend(fields);
    out.extend((flags & FLAGS).to_le_bytes());
    out.extend([0; 8]);
    let mic = out.len();
    out.extend([0; 16]);
    out.extend(body);
    if time.is_some() {
        let session = hmac(&keys.v2, &[&proof])?;
        let code = hmac(&session, &[negotiate, challenge, &out])?;
        out[mic..mic + 16].copy_from_slice(&code);
    }
    Ok(out)
}

struct Keys {
    v2: [u8; 16],
}

impl Keys {
    fn new(user: &str, domain: &str, password: &str) -> Result<Self> {
        let password = zeroize::Zeroizing::new(utf16(password));
        let nt = Md4::digest(&*password);
        let name = utf16(&format!("{}{domain}", user.to_uppercase()));
        Ok(Self {
            v2: hmac(&nt, &[&name])?,
        })
    }
}

fn target_info(mut info: &[u8]) -> Option<Vec<(u16, &[u8])>> {
    let mut out = Vec::new();
    while let Some((head, rest)) = info.split_at_checked(4) {
        let id = u16::from_le_bytes([head[0], head[1]]);
        let size = usize::from(u16::from_le_bytes([head[2], head[3]]));
        if id == 0 {
            break;
        }
        let (value, rest) = rest.split_at_checked(size)?;
        out.push((id, value));
        info = rest;
    }
    Some(out)
}

fn push_pair(out: &mut Vec<u8>, id: u16, value: &[u8]) {
    out.extend(id.to_le_bytes());
    out.extend((value.len() as u16).to_le_bytes());
    out.extend(value);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::testing::auth;
    use super::*;
    use crate::pem::{hex, to_hex};
    use hostdeck_core::api::ApiAuthKind;

    const INFO: &str = "02000c0044006f006d00610069006e0001000c005300650072007600650072000000 0000";

    pub(crate) fn challenge(server: [u8; 8], info: &[u8]) -> Vec<u8> {
        let mut out = SIGNATURE.to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend([0, 0, 0, 0, 48, 0, 0, 0]);
        out.extend(FLAGS.to_le_bytes());
        out.extend(server);
        out.extend([0; 8]);
        out.extend((info.len() as u16).to_le_bytes());
        out.extend((info.len() as u16).to_le_bytes());
        out.extend(48u32.to_le_bytes());
        out.extend(info);
        out
    }

    /// Checks the third message as a server does.
    pub(crate) fn accepts(
        message: &[u8],
        server: [u8; 8],
        user: &str,
        domain: &str,
        password: &str,
    ) -> bool {
        let field = |i: usize| {
            let at = 12 + i * 8;
            let size = u16::from_le_bytes([message[at], message[at + 1]]) as usize;
            let from = u32::from_le_bytes(message[at + 4..at + 8].try_into().unwrap()) as usize;
            &message[from..from + size]
        };
        let keys = Keys::new(user, domain, password).unwrap();
        let (proof, blob) = field(1).split_at(16);
        field(3) == utf16(user) && hmac(&keys.v2, &[&server, blob]).unwrap() == proof
    }

    // MS-NLMP, 4.2.4.
    #[test]
    fn documented_example() {
        let keys = Keys::new("User", "Domain", "Password").unwrap();
        assert_eq!(to_hex(keys.v2), "0c868a403bfd7a93a3001ef22ef02e3f");
        let auth = auth(
            ApiAuthKind::Ntlm,
            &[("username", "Domain\\User"), ("password", "Password")],
        );
        let info = hex(&INFO.replace(' ', "")).unwrap();
        let server = [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef];
        let message = respond(
            &auth,
            &negotiate(),
            &challenge(server, &info),
            None,
            [0xaa; 8],
            0,
        )
        .unwrap();
        let text = to_hex(&message);
        assert!(text.contains("86c35097ac9cec102554764a57cccc19aaaaaaaaaaaaaaaa"));
        assert!(text.contains("68cd0ab851e51c96aabc927bebef6a1c0101000000000000"));
        assert!(accepts(&message, server, "User", "Domain", "Password"));
        assert!(!accepts(&message, server, "User", "Domain", "password"));
    }

    #[test]
    fn hostile_messages_are_refused() {
        let auth = auth(ApiAuthKind::Ntlm, &[("username", "u"), ("password", "p")]);
        let good = challenge([1; 8], &[2, 0, 200, 0, 1]);
        for message in [&good[..], &good[..20], &good[..46], b""] {
            assert!(respond(&auth, &[], message, None, [0; 8], 0).is_err());
        }
    }
}
