//! Messages between the app and the script process: a length in 4 bytes, little endian, and that much
//! JSON, over the standard input and output.
use crate::{CookieOp, ScriptInfo, ScriptRequest, ScriptResponse};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use portopus_core::api::{ApiCookie, ApiLog, ApiScope, ApiScriptStage, ApiTest};
use portopus_core::{Error, ErrorCode, Result, Secret};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::io::{Read, Write};
use zeroize::Zeroizing;

pub(crate) const MAX_FRAME: usize = 128 << 20;
/// Largest response a script receives: base64 takes a third more, and has to fit in a frame.
pub(crate) const MAX_BODY: usize = 64 << 20;

/// How to turn the text of a variable back into what the script saved. Only inside a session: the app
/// keeps texts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Kind {
    #[default]
    Text,
    Json,
    Null,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Response {
    #[serde(flatten)]
    pub response: ScriptResponse,
    #[serde(serialize_with = "to_base64", deserialize_with = "from_base64")]
    pub body64: Vec<u8>,
}
fn to_base64<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&BASE64_STANDARD.encode(bytes))
}
fn from_base64<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
    BASE64_STANDARD
        .decode(String::deserialize(d)?)
        .map_err(serde::de::Error::custom)
}
impl From<ScriptResponse> for Response {
    fn from(mut response: ScriptResponse) -> Self {
        let body64 = std::mem::take(&mut response.body);
        Self { response, body64 }
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Variable {
    pub key: String,
    /// `None` is a secret, asked for when it is read.
    pub value: Option<String>,
    pub kind: Kind,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Run {
    pub stage: ApiScriptStage,
    pub origin: String,
    pub source: String,
    pub request: ScriptRequest,
    pub response: Option<Response>,
    pub variables: Vec<(ApiScope, Vec<Variable>)>,
    pub data: Map<String, Value>,
    pub info: ScriptInfo,
    pub limits: WireLimits,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(crate) struct WireLimits {
    pub time_ms: u64,
    pub memory: usize,
    pub output: usize,
    pub requests: usize,
    pub timers: usize,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum ToChild {
    Run(Box<Run>),
    Reply {
        id: u64,
        result: Result<Answer, String>,
    },
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Answer {
    Text(Option<(String, Kind)>),
    Response(Box<Response>),
    Cookies(Vec<ApiCookie>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Call {
    Secret {
        scope: ApiScope,
        key: String,
    },
    Send(Box<ScriptRequest>),
    Cookies(CookieOp),
    Vault {
        name: String,
    },
    RunRequest {
        id: String,
        variables: Map<String, Value>,
    },
}

/// Everything a script does is told at once, so that a process that dies leaves what came before.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum FromChild {
    Ready,
    Test(ApiTest),
    Log(ApiLog),
    Change {
        scope: ApiScope,
        key: String,
        value: Option<Secret>,
        kind: Kind,
    },
    Next(Option<String>),
    Skip,
    Visualizer(Option<String>),
    Call {
        id: u64,
        call: Call,
    },
    /// It only waits for answers: the time stops counting.
    Idle,
    /// It works again without having received one.
    Busy,
    Done(Box<Done>),
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Done {
    pub request: Option<ScriptRequest>,
    pub error: Option<Failure>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Failure {
    pub message: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// The same as [`FromChild`], as the process writes it: a [`Secret`] cannot be serialised.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Event<'a> {
    Ready,
    Test(&'a ApiTest),
    Log(&'a ApiLog),
    Change {
        scope: ApiScope,
        key: &'a str,
        value: Option<&'a str>,
        kind: Kind,
    },
    Next(Option<&'a str>),
    Skip,
    Visualizer(Option<&'a str>),
    Call {
        id: u64,
        call: &'a Call,
    },
    Idle,
    Busy,
    Done(&'a Done),
}

pub(crate) fn encode<T: Serialize>(message: &T) -> Result<Zeroizing<Vec<u8>>> {
    let mut frame = Zeroizing::new(vec![0u8; 4]);
    serde_json::to_writer(&mut *frame, message)
        .map_err(|_| Error::internal("a message for the script could not be written"))?;
    let len = frame.len() - 4;
    if len > MAX_FRAME {
        return Err(Error::invalid("too much data for a script"));
    }
    let len = u32::try_from(len).unwrap_or(u32::MAX).to_le_bytes();
    frame[..4].copy_from_slice(&len);
    Ok(frame)
}

pub(crate) fn write(out: &mut impl Write, frame: &[u8]) -> std::io::Result<()> {
    out.write_all(frame)?;
    out.flush()
}

/// `None` at the end of the stream.
pub(crate) fn read(input: &mut impl Read) -> Result<Option<ToChild>> {
    let mut len = [0u8; 4];
    if input.read_exact(&mut len).is_err() {
        return Ok(None);
    }
    let len = check(len)?;
    let mut frame = Zeroizing::new(Vec::new());
    input.take(len as u64).read_to_end(&mut frame)?;
    if frame.len() < len {
        return Ok(None);
    }
    Ok(Some(serde_json::from_slice(&frame)?))
}

pub(crate) fn check(len: [u8; 4]) -> Result<usize> {
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(Error::new(
            ErrorCode::Corrupted,
            "message over the size limit",
        ));
    }
    Ok(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_over_the_limit_is_refused_before_reading_it() {
        let bytes = u32::MAX.to_le_bytes();
        assert!(read(&mut bytes.as_slice()).is_err());
    }

    #[test]
    fn a_cut_frame_is_the_end() {
        let frame = encode(&ToChild::Reply {
            id: 1,
            result: Err("no".into()),
        })
        .unwrap();
        assert!(read(&mut &frame[..frame.len() - 1]).unwrap().is_none());
        assert!(read(&mut &frame[..]).unwrap().is_some());
    }

    #[test]
    fn events_are_read_as_they_are_written() {
        let frame = encode(&Event::Change {
            scope: ApiScope::Local,
            key: "a",
            value: Some("b"),
            kind: Kind::Json,
        })
        .unwrap();
        let back: FromChild = serde_json::from_slice(&frame[4..]).unwrap();
        assert!(matches!(back, FromChild::Change { key, kind: Kind::Json, .. } if key == "a"));
    }
}
