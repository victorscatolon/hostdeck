//! HAR 1.2: what a browser or proxy recorded.
use crate::assemble::{
    Assembly, body_media, essence, has_header, header, join_url, list, reason, row, scalar,
    split_url, text,
};
use crate::common::{
    Notes, content_type_of, guess_language, is_reference, language_of, looks_like_secret,
    unsupported,
};
use crate::detect::Source;
use crate::fill::Values;
use crate::postman::names;
use crate::{Document, OutFile, WriteOptions};
use portopus_core::Result;
use portopus_core::api::{
    ApiAuth, ApiAuthKind, ApiBody, ApiBodyMode, ApiConversionNote, ApiExample, ApiFolder,
    ApiFormField, ApiFormat, ApiLanguage, ApiNoteCode, ApiParam, ApiRequest, ApiRequestKind,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// Written by the connection itself, not by who makes the request.
const CONNECTION: [&str; 6] = [
    "host",
    "content-length",
    "connection",
    "proxy-connection",
    "transfer-encoding",
    "keep-alive",
];

pub fn read(source: &Source) -> Result<Vec<Document>> {
    let parsed;
    let root = match &source.value {
        Some(v) => v,
        None => {
            parsed = serde_json::from_str(&source.text)?;
            &parsed
        }
    };
    let log = root.get("log").unwrap_or(&Value::Null);
    let name = source
        .name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim_end_matches(".har");
    let mut out = Assembly::new(ApiFormat::Har, if name.is_empty() { "HAR" } else { name });
    out.collection.description = text(log, "comment").to_owned();
    let mut notes = Notes::default();
    let mut budget = crate::common::Budget::default();
    let pages: HashMap<&str, &str> = list(log, "pages")
        .iter()
        .map(|p| (text(p, "id"), text(p, "title")))
        .collect();
    let mut folders: HashMap<String, String> = HashMap::new();
    let mut assets = 0usize;
    for entry in list(log, "entries") {
        budget.take()?;
        let raw = entry.get("request").unwrap_or(&Value::Null);
        let address = text(raw, "url");
        if address.is_empty() {
            notes.skipped(ApiNoteCode::InvalidPart, "entry without an address");
            continue;
        }
        let response = entry.get("response").unwrap_or(&Value::Null);
        assets += usize::from(is_asset(entry, response));
        // The page, as the person saw it; without pages, the server.
        let group = pages
            .get(text(entry, "pageref"))
            .filter(|t| !t.is_empty())
            .map(|t| crate::common::shorten(t, 120))
            .unwrap_or_else(|| host(address).to_owned());
        let folder = match folders.get(&group) {
            Some(id) => id.clone(),
            None => {
                let id = out.folder(None, &group).id.clone();
                folders.insert(group.clone(), id.clone());
                id
            }
        };
        let request = request(raw, address, &mut notes);
        notes.enter(&group);
        notes.enter(&request.name);
        notes.plain_secrets(&request.headers);
        notes.plain_secrets(&request.query);
        let place = format!("{group} / {}", request.name);
        let id = out.request(Some(folder), request);
        if let Some(e) = example(response, &mut notes) {
            out.example(&id, &place, e);
        }
        notes.leave();
        notes.leave();
    }
    if assets > 0 {
        notes.info(
            ApiNoteCode::UnsupportedRequest,
            format!("{assets} static files (images, fonts, styles, scripts)"),
        );
    }
    let mut out = out.finish();
    out.notes.extend(notes.into_list());
    Ok(vec![out])
}

fn host(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    // The user and password are not part of the name.
    host.rsplit_once('@').map_or(host, |(_, h)| h)
}

fn is_asset(entry: &Value, response: &Value) -> bool {
    let kind = text(entry, "_resourceType");
    if !kind.is_empty() {
        return matches!(kind, "image" | "font" | "stylesheet" | "script" | "media");
    }
    let media = essence(text(
        response.get("content").unwrap_or(&Value::Null),
        "mimeType",
    ));
    ["image/", "font/", "audio/", "video/"]
        .iter()
        .any(|p| media.starts_with(p))
        || media == "text/css"
        || media.ends_with("javascript")
}

fn rows(raw: &[Value]) -> Vec<ApiParam> {
    raw.iter()
        .filter(|h| !text(h, "name").is_empty())
        .map(|h| ApiParam {
            description: text(h, "comment").to_owned(),
            ..row(
                text(h, "name"),
                scalar(h.get("value").unwrap_or(&Value::Null)),
                true,
            )
        })
        .collect()
}

fn request(raw: &Value, address: &str, notes: &mut Notes) -> ApiRequest {
    let (url, query) = split_url(address);
    let method = text(raw, "method").to_ascii_uppercase();
    let path = url.split_once("://").map_or(url.as_str(), |(_, r)| r);
    let path = path.find('/').map_or("/", |i| &path[i..]);
    // `:authority` and the others of HTTP/2 repeat the address.
    let headers: Vec<ApiParam> = rows(list(raw, "headers"))
        .into_iter()
        .filter(|h| {
            !h.key.starts_with(':') && !CONNECTION.iter().any(|c| h.key.eq_ignore_ascii_case(c))
        })
        .collect();
    let mut out = ApiRequest {
        name: format!("{method} {}", crate::common::shorten(path, 100)),
        method,
        kind: match url.starts_with("ws://") || url.starts_with("wss://") {
            true => ApiRequestKind::WebSocket,
            false => ApiRequestKind::Http,
        },
        url,
        // Some writers leave the query out of the address.
        query: match query.is_empty() {
            true => rows(list(raw, "queryString")),
            false => query,
        },
        headers,
        description: text(raw, "comment").to_owned(),
        ..ApiRequest::default()
    };
    if let Some(data) = raw.get("postData") {
        out.body = body(data, &out.headers, notes);
        let media = text(data, "mimeType");
        let form = out.body.mode == ApiBodyMode::FormData;
        // The boundary belongs to the body recorded; the one sent has another.
        if form {
            out.headers
                .retain(|h| !h.key.eq_ignore_ascii_case("content-type"));
        } else if !media.is_empty()
            && out.body.mode != ApiBodyMode::None
            && !has_header(&out.headers, "content-type")
            && content_type_of(out.body.language) != Some(media)
            && out.body.mode != ApiBodyMode::UrlEncoded
        {
            out.headers.push(row("Content-Type", media, true));
        }
    }
    out
}

fn body(data: &Value, headers: &[ApiParam], notes: &mut Notes) -> ApiBody {
    let media = match text(data, "mimeType") {
        "" => header(headers, "content-type"),
        m => m,
    };
    let kind = essence(media);
    let params = list(data, "params");
    let content = text(data, "text");
    let mut out = ApiBody::default();
    if kind == "multipart/form-data" {
        out.mode = ApiBodyMode::FormData;
        out.form = if params.is_empty() {
            multipart(content, media)
        } else {
            params
                .iter()
                .map(|p| {
                    let file = !text(p, "fileName").is_empty();
                    ApiFormField {
                        key: text(p, "name").to_owned(),
                        value: if file {
                            String::new()
                        } else {
                            text(p, "value").to_owned()
                        },
                        file,
                        content_type: Some(text(p, "contentType"))
                            .filter(|c| !c.is_empty())
                            .map(str::to_owned),
                        enabled: true,
                        ..ApiFormField::default()
                    }
                })
                .collect()
        };
        for f in out.form.iter().filter(|f| f.file) {
            notes.lossy(ApiNoteCode::LocalFile, f.key.clone());
        }
        return out;
    }
    if kind == "application/x-www-form-urlencoded" {
        out.mode = ApiBodyMode::UrlEncoded;
        out.url_encoded = match content.is_empty() {
            true => rows(params),
            // The text is what was really sent: the parameters may be decoded or not.
            false => decode_form(content),
        };
        return out;
    }
    if content.is_empty() {
        return out;
    }
    out.mode = ApiBodyMode::Raw;
    out.raw = content.to_owned();
    out.language = match kind.is_empty() {
        true => guess_language(content),
        false => language_of(&kind),
    };
    out
}

/// Names and values of a form, decoded: the app encodes them when sending.
pub(crate) fn decode_form(text: &str) -> Vec<ApiParam> {
    let decode = |t: &str| {
        let t = t.replace('+', " ");
        crate::openapi::percent_decode(&t)
    };
    text.split('&')
        .map(|p| p.trim_matches(['\r', '\n']))
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            row(decode(k), decode(v), true)
        })
        .collect()
}

/// Fields of a multipart body. The content of files is not kept.
pub(crate) fn multipart(content: &str, media: &str) -> Vec<ApiFormField> {
    let boundary = media
        .split(';')
        .find_map(|p| p.trim().strip_prefix("boundary="))
        .map(|b| b.trim_matches('"').to_owned())
        .or_else(|| {
            let first = content.trim_start().lines().next()?;
            first.strip_prefix("--").map(|b| b.trim_end().to_owned())
        })
        .filter(|b| !b.is_empty());
    let Some(boundary) = boundary else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let content = content.replace("\r\n", "\n");
    for part in content.split(&format!("--{boundary}")).skip(1) {
        if part.starts_with("--") {
            break;
        }
        let part = part.strip_prefix('\n').unwrap_or(part);
        let (head, value) = part.split_once("\n\n").unwrap_or((part, ""));
        let mut field = ApiFormField {
            value: value.strip_suffix('\n').unwrap_or(value).to_owned(),
            enabled: true,
            ..ApiFormField::default()
        };
        for line in head.lines() {
            let Some((name, rest)) = line.split_once(':') else {
                continue;
            };
            if name.trim().eq_ignore_ascii_case("content-type") {
                field.content_type = Some(rest.trim().to_owned());
            }
            if name.trim().eq_ignore_ascii_case("content-disposition") {
                for item in rest.split(';').map(str::trim) {
                    let (k, v) = item.split_once('=').unwrap_or((item, ""));
                    match k {
                        "name" => field.key = v.trim_matches('"').to_owned(),
                        "filename" | "filename*" => field.file = true,
                        _ => {}
                    }
                }
            }
        }
        if field.file {
            field.value.clear();
        }
        out.push(field);
    }
    out
}

fn example(raw: &Value, notes: &mut Notes) -> Option<ApiExample> {
    // 0 is a request that was blocked or cancelled.
    let status = raw
        .get("status")
        .and_then(Value::as_u64)
        .and_then(|n| u16::try_from(n).ok())
        .filter(|n| *n >= 100)?;
    let content = raw.get("content").unwrap_or(&Value::Null);
    let headers = rows(list(raw, "headers"))
        .into_iter()
        .filter(|h| !h.key.starts_with(':'))
        .collect();
    let media = text(content, "mimeType");
    let mut body = text(content, "text").to_owned();
    if text(content, "encoding").eq_ignore_ascii_case("base64") {
        body = decode_base64(&body)
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_else(|| {
                notes.info(ApiNoteCode::UnsupportedBody, essence(media));
                String::new()
            });
    }
    let status_text = match text(raw, "statusText") {
        "" => reason(status),
        t => t,
    };
    Some(ApiExample {
        name: format!("{status} {status_text}").trim_end().to_owned(),
        status,
        status_text: status_text.to_owned(),
        headers,
        language: match media.is_empty() {
            true => guess_language(&body),
            false => language_of(media),
        },
        body,
        ..ApiExample::default()
    })
}

fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        bits = bits << 6 | u32::from(v);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}
pub(crate) fn encode_base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = c
            .iter()
            .chain(&[0, 0])
            .take(3)
            .fold(0u32, |n, b| n << 8 | u32::from(*b));
        for i in 0..4 {
            out.push(match i <= c.len() {
                true => ABC[(n >> (18 - 6 * i) & 63) as usize] as char,
                false => '=',
            });
        }
    }
    out
}

/// `1970-01-01T00:00:00.000Z`
fn now() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let (days, rest) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // Civil date from a count of days, by Howard Hinnant.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
        rest % 1000
    )
}

fn pairs(rows: &[ApiParam]) -> Vec<Value> {
    rows.iter()
        .filter(|r| r.enabled)
        .map(|r| json!({"name": r.key, "value": r.value}))
        .collect()
}

/// What an authentication adds to the headers and the query, for the ones that are only that.
/// `None` for one that has to be calculated when sending.
pub(crate) fn plain_auth(
    auth: &ApiAuth,
    values: &Values,
) -> Option<(Vec<ApiParam>, Vec<ApiParam>)> {
    let get = |k: &str| {
        let v = auth
            .params
            .get(k)
            .map(|v| v.value.as_str())
            .unwrap_or_default();
        values.fill(v).unwrap_or_else(|| v.to_owned())
    };
    let header = |v: String| (vec![row("Authorization", v, true)], Vec::new());
    Some(match auth.kind {
        ApiAuthKind::None | ApiAuthKind::Inherit => (Vec::new(), Vec::new()),
        ApiAuthKind::Bearer => header(format!("Bearer {}", get("token"))),
        ApiAuthKind::Basic => header(format!(
            "Basic {}",
            encode_base64(format!("{}:{}", get("username"), get("password")).as_bytes())
        )),
        ApiAuthKind::ApiKey => {
            let one = vec![row(get("key"), get("value"), true)];
            match get("in").as_str() {
                "query" => (Vec::new(), one),
                _ => (one, Vec::new()),
            }
        }
        _ => return None,
    })
}

/// An entry for each saved response, or one without a response.
pub fn write(
    doc: &Document,
    options: &WriteOptions,
) -> Result<(Vec<OutFile>, Vec<ApiConversionNote>)> {
    let collection = doc
        .collection
        .as_ref()
        .ok_or_else(|| unsupported("only a collection can be written as HAR"))?;
    let values = Values::new(doc);
    let mut notes = Notes::default();
    let started = now();
    let mut entries = Vec::new();
    let mut pages: Vec<(String, String)> = Vec::new();
    let tree = crate::fill::Tree::new(doc);
    for r in tree.requests() {
        let path = tree.path(r);
        path.iter().for_each(|f| notes.enter(&f.name));
        notes.enter(&r.name);
        let depth = path.len() + 1;
        if r.kind == ApiRequestKind::Grpc {
            notes.skipped(ApiNoteCode::UnsupportedRequest, "gRPC");
            (0..depth).for_each(|_| notes.leave());
            continue;
        }
        let request = entry_request(r, tree.auth(r), &values, options, &mut notes);
        let page = page_of(&path, &mut pages);
        let examples = match options.examples {
            true => tree.examples(r),
            false => &[],
        };
        let responses: Vec<Value> = match examples.is_empty() {
            true => vec![response(None, options)],
            false => examples
                .iter()
                .map(|e| response(Some(e), options))
                .collect(),
        };
        for response in responses {
            let mut entry = json!({
                "startedDateTime": started,
                "time": 0,
                "request": request,
                "response": response,
                "cache": {},
                "timings": {"send": 0, "wait": 0, "receive": 0},
            });
            if let Some(id) = &page {
                entry["pageref"] = id.as_str().into();
            }
            entries.push(entry);
        }
        if !r.scripts.pre_request.is_empty() || !r.scripts.test.is_empty() {
            notes.skipped(ApiNoteCode::UnsupportedField, "scripts");
        }
        (0..depth).for_each(|_| notes.leave());
    }
    let pages: Vec<Value> = pages
        .into_iter()
        .map(|(id, title)| {
            json!({"startedDateTime": started, "id": id, "title": title, "pageTimings": {}})
        })
        .collect();
    let log = json!({"log": {
        "version": "1.2",
        "creator": {"name": "Portopus", "version": env!("CARGO_PKG_VERSION")},
        "pages": pages,
        "entries": entries,
        "comment": collection.description,
    }});
    let file = OutFile {
        path: format!("{}.har", names::safe(&collection.name)),
        data: serde_json::to_vec_pretty(&log)?,
    };
    Ok((vec![file], notes.into_list()))
}

fn page_of(path: &[&ApiFolder], pages: &mut Vec<(String, String)>) -> Option<String> {
    let last = path.last()?;
    if !pages.iter().any(|(id, _)| *id == last.id) {
        let title: Vec<&str> = path.iter().map(|f| f.name.as_str()).collect();
        pages.push((last.id.clone(), title.join(" / ")));
    }
    Some(last.id.clone())
}

fn hidden(rows: &mut [ApiParam], options: &WriteOptions, notes: &mut Notes) {
    if options.secrets {
        return;
    }
    for r in rows.iter_mut() {
        if looks_like_secret(&r.key, &r.value) {
            notes.skipped(ApiNoteCode::SecretLeftOut, r.key.clone());
            r.value.clear();
        }
    }
}

fn entry_request(
    r: &ApiRequest,
    auth: Option<&ApiAuth>,
    values: &Values,
    options: &WriteOptions,
    notes: &mut Notes,
) -> Value {
    let fill = |t: &str| values.fill(t).unwrap_or_else(|| t.to_owned());
    let filled = |rows: &[ApiParam]| -> Vec<ApiParam> {
        rows.iter()
            .filter(|p| p.enabled)
            .map(|p| row(fill(&p.key), fill(&p.value), true))
            .collect()
    };
    let (mut headers, mut query) = (filled(&r.headers), filled(&r.query));
    hidden(&mut headers, options, notes);
    hidden(&mut query, options, notes);
    if let Some(a) = auth.filter(|a| a.kind != ApiAuthKind::None) {
        let secret = a.params.iter().any(|(k, v)| {
            portopus_core::api::secret_auth_param(k)
                && (!v.value.is_empty() || v.secret_id.is_some())
                && !is_reference(&v.value)
        });
        match plain_auth(a, values) {
            None => notes.lossy(ApiNoteCode::UnsupportedAuth, crate::fill::auth_name(a.kind)),
            Some(_) if secret && !options.secrets => {
                notes.skipped(ApiNoteCode::SecretLeftOut, "authorization");
            }
            Some((h, q)) => {
                headers.extend(h);
                query.extend(q);
            }
        }
    }
    let mut url = r.url.clone();
    for p in &r.path_vars {
        url = crate::fill::path_value(&url, &p.key, &p.value);
    }
    let url = fill(&url);
    let mut out = json!({
        "method": if r.method.is_empty() { "GET" } else { &r.method },
        "url": join_url(&url, &query),
        "httpVersion": "HTTP/1.1",
        "cookies": [],
        "headers": [],
        "queryString": pairs(&query),
        "headersSize": -1,
        "bodySize": -1,
    });
    if let Some(media) = body_media(r) {
        if !has_header(&headers, "content-type") && r.body.mode != ApiBodyMode::FormData {
            headers.push(row("Content-Type", media.as_str(), true));
        }
        let mut data = json!({"mimeType": media});
        let b = &r.body;
        match b.mode {
            ApiBodyMode::None => {}
            ApiBodyMode::Raw => data["text"] = fill(&b.raw).into(),
            ApiBodyMode::Graphql => {
                let variables: Value =
                    serde_json::from_str(&fill(&b.graphql_variables)).unwrap_or(Value::Null);
                let mut v = json!({"query": b.graphql_query});
                if !variables.is_null() {
                    v["variables"] = variables;
                }
                if !b.graphql_operation.is_empty() {
                    v["operationName"] = b.graphql_operation.as_str().into();
                }
                data["text"] = v.to_string().into();
            }
            ApiBodyMode::UrlEncoded => {
                let mut rows = filled(&b.url_encoded);
                hidden(&mut rows, options, notes);
                data["params"] = pairs(&rows).into();
            }
            ApiBodyMode::FormData => {
                let params = b.form.iter().filter(|f| f.enabled).map(|f| {
                    let mut p = json!({"name": fill(&f.key)});
                    if f.file {
                        notes.info(ApiNoteCode::LocalFile, f.key.clone());
                        // The name of the file says nothing about the computer; its folder does.
                        let name = f.files.first().map(|p| base_name(p)).unwrap_or("file");
                        p["fileName"] = name.into();
                    } else {
                        p["value"] = fill(&f.value).into();
                    }
                    if let Some(t) = &f.content_type {
                        p["contentType"] = t.as_str().into();
                    }
                    p
                });
                data["params"] = params.collect();
            }
            ApiBodyMode::File => {
                notes.info(ApiNoteCode::LocalFile, "body");
                data["text"] = "".into();
            }
        }
        out["postData"] = data;
    }
    out["headers"] = pairs(&headers).into();
    out
}

pub(crate) fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn response(example: Option<&ApiExample>, options: &WriteOptions) -> Value {
    let Some(e) = example else {
        return json!({
            "status": 0, "statusText": "", "httpVersion": "", "cookies": [], "headers": [],
            "content": {"size": 0, "mimeType": ""}, "redirectURL": "", "headersSize": -1, "bodySize": -1,
        });
    };
    let media = match header(&e.headers, "content-type") {
        "" if e.language == ApiLanguage::Text => "text/plain",
        "" => content_type_of(e.language).unwrap_or("text/plain"),
        m => m,
    };
    let headers: Vec<ApiParam> = e
        .headers
        .iter()
        .filter(|h| options.secrets || !h.key.eq_ignore_ascii_case("set-cookie"))
        .cloned()
        .collect();
    json!({
        "status": e.status,
        "statusText": e.status_text,
        "httpVersion": "HTTP/1.1",
        "cookies": [],
        "headers": pairs(&headers),
        "content": {"size": e.body.len(), "mimeType": media, "text": e.body},
        "redirectURL": header(&e.headers, "location"),
        "headersSize": -1,
        "bodySize": e.body.len(),
    })
}
