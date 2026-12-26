//! What the JavaScript side can call. Any script could reach this object by tampering with ours, so
//! nothing here does more than the `pm` API offers.
use super::host::Host;
use super::{crypto, libs, web};
use crate::dynamic;
use crate::protocol::{Answer, Call, Event, Kind, Response, Run};
use portopus_core::api::{ApiLog, ApiScope, ApiTest};
use rquickjs::function::Opt;
use rquickjs::{ArrayBuffer, Ctx, Exception, FromJs, Function, IntoJs, Object, Value};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use std::rc::Rc;

/// Half a character is valid in JavaScript, and becomes the replacement character here.
pub(super) struct Text(pub String);
impl<'js> FromJs<'js> for Text {
    fn from_js(ctx: &Ctx<'js>, value: Value<'js>) -> rquickjs::Result<Self> {
        rquickjs::String::from_js(ctx, value)?
            .to_string_lossy()
            .map(Self)
    }
}

/// Bytes, one per character: the engine only lends its buffers to unsafe code.
pub(super) struct Bytes(pub Vec<u8>);
impl<'js> FromJs<'js> for Bytes {
    fn from_js(ctx: &Ctx<'js>, value: Value<'js>) -> rquickjs::Result<Self> {
        let text = rquickjs::String::from_js(ctx, value)?.to_string_lossy()?;
        text.chars()
            .map(|c| u8::try_from(u32::from(c)))
            .collect::<Result<_, _>>()
            .map(Self)
            .map_err(|_| Exception::throw_type(ctx, "not a string of bytes"))
    }
}
impl<'js> IntoJs<'js> for Bytes {
    fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
        ArrayBuffer::new(ctx.clone(), self.0)?.into_js(ctx)
    }
}

pub(super) fn throw(ctx: &Ctx<'_>, message: impl AsRef<str>) -> rquickjs::Error {
    Exception::throw_message(ctx, message.as_ref())
}

fn parse<T: DeserializeOwned>(ctx: &Ctx<'_>, json: &str) -> rquickjs::Result<T> {
    serde_json::from_str(json)
        .map_err(|e| Exception::throw_type(ctx, &format!("invalid data: {e}")))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Said {
    Test(ApiTest),
    Log(ApiLog),
    Change {
        scope: ApiScope,
        key: String,
        value: Option<String>,
        kind: Kind,
    },
    Next(Option<String>),
    Skip,
    Visualizer(Option<String>),
}

macro_rules! add {
    ($object:ident, $ctx:ident, $($name:literal => $f:expr),* $(,)?) => {
        $($object.set($name, Function::new($ctx.clone(), $f)?)?;)*
    };
}

pub(super) fn object<'js>(ctx: &Ctx<'js>, host: &Rc<Host>) -> rquickjs::Result<Object<'js>> {
    let native = Object::new(ctx.clone())?;
    let h = || host.clone();

    let (say, call, ask, now, body, text, abort, timers) = (h(), h(), h(), h(), h(), h(), h(), h());
    add! { native, ctx,
        "say" => move |ctx: Ctx<'js>, json: Text| said(&ctx, &say, &json.0),
        "call" => move |ctx: Ctx<'js>, json: Text| -> rquickjs::Result<f64> {
            let id = call.call(&ctx, &parse(&ctx, &json.0)?)?;
            Ok(id as f64)
        },
        "ask" => move |ctx: Ctx<'js>, json: Text| {
            let request: Call = parse(&ctx, &json.0)?;
            let answer = ask.ask(&ctx, &request)?;
            to_js(&ctx, &ask, answer)
        },
        "now" => move || now.now(),
        "abort" => move |ctx: Ctx<'js>, message: Text| -> rquickjs::Result<()> {
            Err(abort.abort(&ctx, message.0))
        },
        "maxTimers" => move || timers.limits.timers as f64,
        "load" => |ctx: Ctx<'js>, name: Text| libs::compile(&ctx, &name.0),
        "body" => move |ctx: Ctx<'js>, id: u32| {
            let bodies = body.bodies.borrow();
            ArrayBuffer::new_copy(ctx, bodies.get(&id).map_or(&[][..], Vec::as_slice))
        },
        "bodyText" => move |id: u32, charset: Text| {
            let bodies = text.bodies.borrow();
            web::decode_lossy(bodies.get(&id).map_or(&[][..], Vec::as_slice), &charset.0)
        },
        "dynamic" => |name: Text| dynamic::value(&name.0),
        "dynamicNames" => || dynamic::NAMES.to_vec(),
        "random" => |ctx: Ctx<'js>, len: u32| {
            let mut bytes = vec![0; (len as usize).min(65_536)];
            getrandom::fill(&mut bytes).map_err(|_| throw(&ctx, "no source of random numbers"))?;
            ArrayBuffer::new(ctx, bytes)
        },
    }
    add! { native, ctx,
        "encode" => |text: Text| Bytes(text.0.into_bytes()),
        "decode" => |ctx: Ctx<'js>, bytes: Bytes, charset: Text, fatal: Opt<bool>, keep_bom: Opt<bool>| {
            web::decode(&bytes.0, &charset.0, fatal.0.unwrap_or(false), keep_bom.0.unwrap_or(false))
                .ok_or_else(|| Exception::throw_type(&ctx, "The encoded data was not valid"))
        },
        "charset" => |name: Text| web::charset(&name.0),
        "url" => |input: Text, base: Opt<Option<Text>>| {
            web::parse(&input.0, base.0.flatten().map(|b| b.0).as_deref())
        },
        "urlSet" => |href: Text, part: Text, value: Text| web::set(&href.0, &part.0, &value.0),
        "domain" => |name: Text, unicode: bool| web::domain(&name.0, unicode),
    }
    crypto::add(ctx, &native)?;
    Ok(native)
}

fn said(ctx: &Ctx<'_>, host: &Host, json: &str) -> rquickjs::Result<()> {
    match parse(ctx, json)? {
        Said::Test(t) => host.emit(ctx, &Event::Test(&t)),
        Said::Log(l) => host.emit(ctx, &Event::Log(&l)),
        Said::Change {
            scope,
            key,
            value,
            kind,
        } => host.emit(
            ctx,
            &Event::Change {
                scope,
                key: &key,
                value: value.as_deref(),
                kind,
            },
        ),
        Said::Next(name) => host.emit(ctx, &Event::Next(name.as_deref())),
        Said::Visualizer(html) => host.emit(ctx, &Event::Visualizer(html.as_deref())),
        Said::Skip => {
            host.emit(ctx, &Event::Skip)?;
            host.stopped.set(true);
            Ok(())
        }
    }
}

fn response(host: &Host, response: Response) -> serde_json::Value {
    let size = response.body64.len();
    let id = host.keep_body(response.body64);
    json!({ "response": response.response, "body": id, "size": size })
}

fn to_js<'js>(ctx: &Ctx<'js>, host: &Host, answer: Answer) -> rquickjs::Result<Value<'js>> {
    let value = match answer {
        Answer::Text(text) => json!(text),
        Answer::Response(r) => response(host, *r),
        Answer::Cookies(c) => json!(c),
    };
    ctx.json_parse(value.to_string())
}

pub(super) fn deliver<'js>(
    ctx: &Ctx<'js>,
    host: &Host,
    deliver: &Function<'js>,
    id: u64,
    result: Result<Answer, String>,
) -> rquickjs::Result<()> {
    let id = id as f64;
    match result {
        Ok(answer) => deliver.call((id, Option::<String>::None, to_js(ctx, host, answer)?)),
        Err(message) => deliver.call((id, message)),
    }
}

pub(super) fn config<'js>(ctx: &Ctx<'js>, host: &Host, run: &Run) -> rquickjs::Result<Value<'js>> {
    let answer = run.response.as_ref().map(|r| {
        response(
            host,
            Response {
                response: r.response.clone(),
                body64: r.body64.clone(),
            },
        )
    });
    let config = json!({
        "stage": run.stage,
        "origin": run.origin,
        "request": run.request,
        "response": answer,
        "variables": run.variables,
        "data": run.data,
        "info": run.info,
    });
    ctx.json_parse(config.to_string())
}
