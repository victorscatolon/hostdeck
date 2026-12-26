//! OpenAPI 3.0, 3.1 and 3.2 and Swagger 2.0.
use crate::assemble::{Assembly, flag, text};
use crate::common::unsupported;
use crate::detect::Source;
use crate::{Document, ReadOptions, yaml};
use portopus_core::Result;
use portopus_core::api::{ApiFormat, ApiRequest, ApiSpec};
use serde_json::Value;

mod auth;
mod body;
mod diff;
mod export;
mod infer;
mod modern;
mod operation;
mod params;
mod read;
mod refs;
mod schema;
mod secure;
mod swagger;
mod target;
mod xml;

pub use diff::{Current, SpecUpdate, apply, diff};
pub(crate) use modern::modernise;
pub(crate) use refs::{Resolver, percent_decode, reference};

/// Id of the format in `extra`.
pub(crate) const EXTRA: &str = "openapi";

fn parse(text: &str) -> Result<Value> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim_start().starts_with('{')
        && let Ok(value) = serde_json::from_str(text)
    {
        return Ok(value);
    }
    yaml::parse(text)
}

fn version(root: &Value) -> Option<ApiFormat> {
    let of = |key: &str| match root.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let (new, old) = (of("openapi"), of("swagger"));
    match new.as_str() {
        "" if old.starts_with('2') => Some(ApiFormat::Swagger20),
        v if v == "3" || v.starts_with("3.0") => Some(ApiFormat::Openapi30),
        v if v.starts_with("3.1") => Some(ApiFormat::Openapi31),
        v if v.starts_with("3.2") => Some(ApiFormat::Openapi32),
        _ => None,
    }
}

/// The document of `text` in the shape of 3.x, whatever its version.
pub(crate) fn load(text: &str) -> Result<(ApiFormat, Value)> {
    let root = parse(text)?;
    let format =
        version(&root).ok_or_else(|| unsupported("this version of OpenAPI is not supported"))?;
    Ok(match format {
        ApiFormat::Swagger20 => (format, swagger::upgrade(&root)),
        _ => (format, root),
    })
}

pub fn read(source: &Source, options: &ReadOptions) -> Result<Vec<Document>> {
    let mut root = match &source.value {
        Some(v) => v.clone(),
        None => parse(&source.text)?,
    };
    let format =
        version(&root).ok_or_else(|| unsupported("this version of OpenAPI is not supported"))?;
    let mut out = Assembly::new(format, "");
    let origin = refs::Origin {
        path: source.path.as_deref(),
        follow: options.external_refs,
    };
    // Without the files next to it, the text alone would not describe the same thing later.
    let spec = match refs::bundle(&mut root, &origin, &mut out) {
        true => serde_json::to_string(&root)?,
        false => source.text.clone(),
    };
    if format == ApiFormat::Swagger20 {
        root = swagger::upgrade(&root);
    }
    let address = match &source.path {
        Some(p) => p.to_string_lossy().into_owned(),
        None => source.name.clone(),
    };
    let operations = read::document(&root, &address, options, &mut out);
    out.spec = Some(ApiSpec {
        id: out.collection.id.clone(),
        source: address,
        text: spec,
        operations,
        ..ApiSpec::default()
    });
    Ok(vec![out.finish()])
}

pub use export::{write, write_as};

/// Key of the operation a request was created from: "GET /pets".
pub fn operation_key(request: &ApiRequest) -> Option<&str> {
    request.extra.get(EXTRA)?.get("operation")?.as_str()
}
fn operation_id(request: &ApiRequest) -> Option<&str> {
    request.extra.get(EXTRA)?.get("operationId")?.as_str()
}
