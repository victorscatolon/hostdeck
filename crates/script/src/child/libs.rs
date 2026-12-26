//! JavaScript that comes with the app: ours, as it is, and the libraries, compressed. Each one is
//! only read when something requires it.
use rquickjs::context::EvalOptions;
use rquickjs::{Ctx, Exception, Function};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::rc::Rc;

/// Largest library, uncompressed: a guard against a damaged file.
const MAX_LIB: u64 = 4 << 20;

macro_rules! runtime {
    ($($name:literal)*) => {
        &[$(($name, include_str!(concat!("../../js/runtime/", $name, ".js")))),*]
    };
}
/// `name` in `require`, and the file.
macro_rules! libs {
    ($($name:literal $file:literal)*) => {
        &[$(($name, include_bytes!(concat!("../../js/libs/", $file, ".js.br")))),*]
    };
}

const RUNTIME: &[(&str, &str)] = runtime! {
    "boot" "console" "cookies" "crypto" "expect" "http" "inspect" "legacy" "pm" "process" "tests" "timers"
    "uuid" "variables" "web"
};
const LIBS: &[(&str, &[u8])] = libs! {
    "ajv" "ajv"
    "assert" "assert"
    "buffer" "buffer"
    "chai" "chai"
    "chai-postman" "chai-postman"
    "cheerio" "cheerio"
    "crypto-js" "crypto-js"
    "csv-parse/lib/sync" "csv-parse-lib-sync"
    "events" "events"
    "handlebars" "handlebars"
    "liquid-json" "liquid-json"
    "lodash" "lodash"
    "lodash3" "lodash3"
    "moment" "moment"
    "path" "path"
    "postman-collection" "postman-collection"
    "punycode" "punycode"
    "querystring" "querystring"
    "stream" "stream"
    "string_decoder" "string_decoder"
    "tv4" "tv4"
    "url" "url"
    "util" "util"
    "xml2js" "xml2js"
};

thread_local! {
    /// Libraries already uncompressed: the scripts of a session usually want the same ones.
    static TEXTS: RefCell<HashMap<&'static str, Rc<[u8]>>> = RefCell::default();
}

fn source(name: &str) -> Option<Result<Rc<[u8]>, String>> {
    if let Some((_, text)) = RUNTIME.iter().find(|(n, _)| *n == name) {
        return Some(Ok(text.as_bytes().into()));
    }
    let (name, packed) = LIBS.iter().find(|(n, _)| *n == name)?;
    if let Some(text) = TEXTS.with_borrow(|t| t.get(name).cloned()) {
        return Some(Ok(text));
    }
    let mut text = Vec::new();
    let read = brotli_decompressor::Decompressor::new(*packed, 32 << 10)
        .take(MAX_LIB)
        .read_to_end(&mut text);
    if let Err(e) = read {
        return Some(Err(e.to_string()));
    }
    let text: Rc<[u8]> = text.into();
    TEXTS.with_borrow_mut(|t| t.insert(name, text.clone()));
    Some(Ok(text))
}

/// Function of a CommonJS module: `(require, module, exports, process)`; `boot` has its own.
pub(super) fn compile<'js>(ctx: &Ctx<'js>, name: &str) -> rquickjs::Result<Function<'js>> {
    let Some(text) = source(name) else {
        return Err(Exception::throw_message(
            ctx,
            &format!("Cannot find module '{name}'"),
        ));
    };
    let text = text.map_err(|e| Exception::throw_message(ctx, &e))?;
    let head = if name == "boot" {
        "(function (native, config) {"
    } else {
        "(function (require, module, exports, process, global) {"
    };
    let mut code = Vec::with_capacity(text.len() + head.len() + 8);
    code.extend_from_slice(head.as_bytes());
    code.extend_from_slice(&text);
    code.extend_from_slice(b"\n})");
    let mut options = EvalOptions::default();
    options.strict = false;
    options.filename = Some(format!("portopus:{name}"));
    ctx.eval_with_options(code, options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_library_is_whole() {
        for (name, _) in LIBS {
            let text = source(name).unwrap().unwrap();
            assert!(std::str::from_utf8(&text).unwrap().len() > 500, "{name}");
        }
        assert!(source("fs").is_none());
    }

    #[test]
    fn libraries_come_with_their_licences() {
        let licences = include_str!("../../js/licences.json");
        let list: Vec<serde_json::Value> = serde_json::from_str(licences).unwrap();
        assert!(list.len() > 100);
        for item in &list {
            assert!(
                item["text"].as_str().unwrap().len() > 100,
                "{}",
                item["name"]
            );
        }
    }
}
