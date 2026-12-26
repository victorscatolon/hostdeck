//! AWS, with the credentials of the `aws` CLI and requests signed here (Signature Version 4).
//!
//! Metrics take a metric math or Metrics Insights expression, or the JSON list of
//! `MetricDataQueries` when it needs more than one. Logs take CloudWatch Logs Insights, whose log
//! groups come first, as in the widgets of a CloudWatch dashboard:
//!
//! ```text
//! SOURCE '/aws/lambda/one', '/aws/lambda/two'
//! | stats count(*) by bin(5m)
//! ```
//!
//! `SOURCE logGroups(...)`, native of the API, goes as it is. A metrics query that starts with
//! `SOURCE` also runs in Logs Insights. Traces take an X-Ray filter expression.
use super::cloud::*;
use crate::http::segment;
use crate::{SourceConfig, TelemetrySource};
use async_trait::async_trait;
use hmac::{Hmac, KeyInit, Mac};
use portopus_core::observe::*;
use portopus_core::{Error, ErrorCode, Result, Secret};
use reqwest::Method;
use reqwest::header::{HeaderMap, HeaderName};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::format_description;
use tokio::time::Instant;
use zeroize::Zeroizing;

const LOGIN: &str = "aws sso login` or `aws configure";
/// Permanent keys have no expiry; read again from time to time in case they changed.
const PERMANENT_MS: u64 = 50 * 60_000;
const MAX_PAGES: usize = 10;
const MAX_METRICS: usize = 500;
const DAY_MS: u64 = 86_400_000;
/// How long a Logs Insights query may run. Afterwards it is stopped, because it is charged by the
/// data it reads.
const PATIENCE: Duration = Duration::from_secs(60);
/// Lines read to group the errors.
const ERROR_SAMPLE: u32 = 2000;
const ERROR_WORDS: &str = "@message like /(?i)(error|exception|fatal|panic|critical)/";

const REGIONS: &[(&str, &str)] = &[
    ("us-east-1", "N. Virginia"),
    ("us-east-2", "Ohio"),
    ("us-west-1", "N. California"),
    ("us-west-2", "Oregon"),
    ("af-south-1", "Cape Town"),
    ("ap-east-1", "Hong Kong"),
    ("ap-east-2", "Taipei"),
    ("ap-northeast-1", "Tokyo"),
    ("ap-northeast-2", "Seoul"),
    ("ap-northeast-3", "Osaka"),
    ("ap-south-1", "Mumbai"),
    ("ap-south-2", "Hyderabad"),
    ("ap-southeast-1", "Singapore"),
    ("ap-southeast-2", "Sydney"),
    ("ap-southeast-3", "Jakarta"),
    ("ap-southeast-4", "Melbourne"),
    ("ap-southeast-5", "Malaysia"),
    ("ap-southeast-6", "New Zealand"),
    ("ap-southeast-7", "Thailand"),
    ("ca-central-1", "Central Canada"),
    ("ca-west-1", "Calgary"),
    ("eu-central-1", "Frankfurt"),
    ("eu-central-2", "Zurich"),
    ("eu-north-1", "Stockholm"),
    ("eu-south-1", "Milan"),
    ("eu-south-2", "Spain"),
    ("eu-west-1", "Ireland"),
    ("eu-west-2", "London"),
    ("eu-west-3", "Paris"),
    ("il-central-1", "Tel Aviv"),
    ("me-central-1", "UAE"),
    ("me-south-1", "Bahrain"),
    ("mx-central-1", "Mexico"),
    ("sa-east-1", "São Paulo"),
    ("us-gov-east-1", "GovCloud East"),
    ("us-gov-west-1", "GovCloud West"),
    ("cn-north-1", "Beijing"),
    ("cn-northwest-1", "Ningxia"),
];

#[derive(Clone, PartialEq)]
struct Keys {
    id: String,
    secret: Secret,
    session: Option<Secret>,
}

#[derive(Clone, Copy, PartialEq)]
enum Service {
    Metrics,
    Logs,
    Traces,
}

impl Service {
    /// Of the host and of the signature.
    fn name(self) -> &'static str {
        match self {
            Self::Metrics => "monitoring",
            Self::Logs => "logs",
            Self::Traces => "xray",
        }
    }
}

struct Client {
    hosts: Hosts,
    cli: Arc<dyn Cli>,
    keys: Cache<Keys>,
    region: String,
    profile: String,
}

pub struct Aws {
    client: Arc<Client>,
    patience: Duration,
}

/// A Logs Insights query that was started. Dropping it before the end stops the query.
struct Running {
    client: Arc<Client>,
    id: String,
    finished: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let (client, body) = (self.client.clone(), json!({ "queryId": self.id }));
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Err(e) = client.call(Service::Logs, "StopQuery", &body).await {
                    tracing::warn!("a CloudWatch query was not stopped: {e}");
                }
            });
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hmac(key: &[u8], data: &str) -> Result<Zeroizing<Vec<u8>>> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key)
        .map_err(|_| Error::internal("the request could not be signed"))?;
    mac.update(data.as_bytes());
    Ok(Zeroizing::new(mac.finalize().into_bytes().to_vec()))
}

/// Value of `Authorization` for a request without a query. `headers` are in alphabetical order, in
/// lower case, and `date` is one of them (`20150830T123600Z`).
fn signature(
    keys: &Keys,
    scope: (&str, &str),
    date: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Result<String> {
    let canonical: String = headers
        .iter()
        .map(|(k, v)| format!("{k}:{}\n", v.trim()))
        .collect();
    let signed = headers
        .iter()
        .map(|(k, _)| *k)
        .collect::<Vec<_>>()
        .join(";");
    let payload = hex(&Sha256::digest(body));
    let request = format!("{method}\n{path}\n\n{canonical}\n{signed}\n{payload}");
    let day = date.get(..8).unwrap_or_default();
    let (region, service) = scope;
    let scope = format!("{day}/{region}/{service}/aws4_request");
    let text = format!(
        "AWS4-HMAC-SHA256\n{date}\n{scope}\n{}",
        hex(&Sha256::digest(request.as_bytes()))
    );
    let mut key = Zeroizing::new(format!("AWS4{}", keys.secret.expose()).into_bytes());
    for part in [day, region, service, "aws4_request"] {
        key = hmac(&key, part)?;
    }
    Ok(format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={}",
        keys.id,
        hex(&hmac(&key, &text)?)
    ))
}

impl Client {
    async fn load_keys(&self) -> Result<(Keys, u64)> {
        let mut args = vec!["configure", "export-credentials", "--format", "process"];
        if !self.profile.is_empty() {
            args.extend(["--profile", &self.profile]);
        }
        let out = login(self.cli.as_ref(), "aws", &args, LOGIN).await?;
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Exported {
            access_key_id: String,
            secret_access_key: Secret,
            session_token: Option<Secret>,
            expiration: Option<String>,
        }
        let keys: Exported = serde_json::from_str(&out).map_err(|_| {
            Error::new(
                ErrorCode::AuthFailed,
                format!("aws did not give the credentials: run `{LOGIN}`"),
            )
        })?;
        let expires = keys.expiration.as_deref().and_then(parse_ms);
        Ok((
            Keys {
                id: keys.access_key_id,
                secret: keys.secret_access_key,
                session: keys.session_token.filter(|t| !t.expose().is_empty()),
            },
            expires.unwrap_or_else(|| now_ms() + PERMANENT_MS),
        ))
    }

    /// `action` is a path in X-Ray and a header in the others.
    async fn call(&self, service: Service, action: &str, body: &Value) -> Result<Value> {
        if self.region.is_empty() {
            return Err(Error::invalid("choose an AWS region"));
        }
        let suffix = if self.region.starts_with("cn-") {
            ".cn"
        } else {
            ""
        };
        let base = format!(
            "https://{}.{}.amazonaws.com{suffix}",
            service.name(),
            self.region
        );
        let http = self.hosts.get(&base)?;
        let host = match (http.base().host_str().unwrap_or(""), http.base().port()) {
            (host, Some(port)) => format!("{host}:{port}"),
            (host, None) => host.to_owned(),
        };
        let (path, kind, target) = match service {
            Service::Traces => (action, "application/json", String::new()),
            Service::Metrics => (
                "",
                "application/x-amz-json-1.0",
                format!("GraniteServiceVersion20100801.{action}"),
            ),
            Service::Logs => (
                "",
                "application/x-amz-json-1.1",
                format!("Logs_20140328.{action}"),
            ),
        };
        let body = serde_json::to_vec(body)?;
        let mut renewed = false;
        loop {
            let keys = self.keys.get(|| self.load_keys()).await?;
            let date = OffsetDateTime::now_utc()
                .format(format_description!(
                    "[year][month][day]T[hour][minute][second]Z"
                ))
                .map_err(|_| Error::internal("the request could not be signed"))?;
            let session = keys.session.as_ref().map_or("", Secret::expose);
            let mut signed = vec![
                ("content-type", kind),
                ("host", &host),
                ("x-amz-date", &date),
            ];
            if !session.is_empty() {
                signed.push(("x-amz-security-token", session));
            }
            if !target.is_empty() {
                signed.push(("x-amz-target", &target));
            }
            let scope = (self.region.as_str(), service.name());
            let line = signature(
                &keys,
                scope,
                &date,
                "POST",
                &format!("/{path}"),
                &signed,
                &body,
            )?;
            let mut headers = HeaderMap::new();
            // The HTTP client writes the host by itself.
            for (name, value) in signed.iter().filter(|(name, _)| *name != "host") {
                headers.insert(HeaderName::from_static(name), sensitive(value)?);
            }
            headers.insert("authorization", sensitive(&line)?);
            let answer = http
                .send(Method::POST, path, &[], headers, body.clone())
                .await?;
            if answer.status.is_success() {
                return cloud_json(&answer);
            }
            let reported = answer
                .headers
                .get("x-amzn-errortype")
                .and_then(|v| v.to_str().ok());
            let details: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
            let kind = error_kind(reported.or(pick(&details, &["/__type"])).unwrap_or(""));
            if kind.starts_with("ExpiredToken") && !renewed {
                renewed = true;
                self.keys.forget(&keys).await;
                continue;
            }
            return Err(refusal(http.failure(&answer), kind, session));
        }
    }
}

use super::cloud::json as cloud_json;

/// `com.amazon.coral.service#AccessDeniedException:http://...` is `AccessDeniedException`.
fn error_kind(text: &str) -> &str {
    let text = text.rsplit('#').next().unwrap_or(text);
    text.split(':').next().unwrap_or(text)
}

fn refusal(mut error: Error, kind: &str, session: &str) -> Error {
    let has = |words: &[&str]| words.iter().any(|w| kind.contains(w));
    if has(&["Signature", "RequestExpired"]) {
        // The explanation quotes the whole request, with the session token.
        return Error::new(
            ErrorCode::AuthFailed,
            "AWS refused the signature: check the clock of this computer and the credentials",
        );
    }
    if has(&[
        "ExpiredToken",
        "UnrecognizedClient",
        "InvalidClientTokenId",
        "AuthenticationToken",
    ]) {
        error.code = ErrorCode::AuthFailed;
        error.message = format!("{}: run `{LOGIN}`", error.message);
    } else if has(&["AccessDenied", "NotAuthorized", "OptInRequired"]) {
        error.code = ErrorCode::PermissionDenied;
    } else if has(&["Throttl", "LimitExceeded", "TooManyRequests"]) {
        error.code = ErrorCode::RateLimited;
    } else if has(&["ResourceNotFound"]) {
        error.code = ErrorCode::NotFound;
    }
    if !session.is_empty() {
        error.message = error.message.replace(session, "***");
    }
    error
}

/// A Logs Insights query with its log groups apart. No groups means they are in the text.
#[derive(Debug, PartialEq)]
struct LogQuery {
    groups: Vec<String>,
    text: String,
}

/// Rest of the text after a leading `SOURCE`.
fn after_source(text: &str) -> Option<&str> {
    let (word, rest) = text.split_at_checked(6)?;
    let apart = rest.starts_with(|c: char| c.is_whitespace() || c == '\'' || c == '"');
    (word.eq_ignore_ascii_case("source") && apart).then(|| rest.trim_start())
}

impl LogQuery {
    fn parse(expression: &str) -> Result<Self> {
        let how =
            "start with the log groups: SOURCE '/aws/lambda/name' | fields @timestamp, @message";
        let mut rest = expression.trim();
        let mut groups = Vec::new();
        while let Some(mut list) = after_source(rest) {
            if !list.starts_with(['\'', '"']) {
                if groups.is_empty() {
                    return Ok(Self {
                        groups,
                        text: expression.trim().to_owned(),
                    });
                }
                return Err(Error::invalid(how));
            }
            loop {
                let quote = list
                    .chars()
                    .next()
                    .filter(|c| matches!(c, '\'' | '"'))
                    .ok_or_else(|| Error::invalid(how))?;
                let (group, after) = list[1..]
                    .split_once(quote)
                    .ok_or_else(|| Error::invalid(how))?;
                groups.push(log_group(group)?.to_owned());
                list = after.trim_start();
                match list.strip_prefix(',') {
                    Some(next) => list = next.trim_start(),
                    None => break,
                }
            }
            rest = list.strip_prefix('|').unwrap_or(list).trim_start();
        }
        if groups.is_empty() || groups.len() > 50 {
            return Err(Error::invalid(how));
        }
        Ok(Self {
            groups,
            text: if rest.is_empty() {
                "fields @timestamp, @message, @logStream, @log | sort @timestamp desc".into()
            } else {
                rest.to_owned()
            },
        })
    }

    fn from_filters(f: &QueryFilters) -> Result<Self> {
        if f.service.is_empty() {
            // Without it every log group would be read, and AWS charges by the data read.
            return Err(Error::invalid("choose a log group"));
        }
        let mut text = "fields @timestamp, @message, @logStream, @log".to_owned();
        if f.only_errors {
            text += &format!(" | filter {ERROR_WORDS}");
        }
        if !f.text.is_empty() {
            text += &format!(" | filter @message like /(?i){}/", regex(&f.text));
        }
        if !f.trace_id.is_empty() {
            let plain = regex(&w3c_id(&f.trace_id));
            text += &match xray_id(&f.trace_id) {
                Ok(id) => format!(" | filter @message like /{plain}|{}/", regex(&id)),
                Err(_) => format!(" | filter @message like /{plain}/"),
            };
        }
        if !f.environment.is_empty() {
            let value = regex(&f.environment);
            text += &format!(" | filter environment like /^{value}$/ or env like /^{value}$/");
        }
        Ok(Self {
            groups: vec![log_group(&f.service)?.to_owned()],
            text: text + " | sort @timestamp desc",
        })
    }

    fn filter(&self, condition: &str) -> String {
        format!("{} | filter {condition} | sort @timestamp desc", self.text)
    }
}

/// Name or ARN.
fn log_group(name: &str) -> Result<&str> {
    let valid = |c: char| c.is_ascii_alphanumeric() || "_#+=/:,.@-".contains(c);
    if name.is_empty() || name.len() > 2048 || !name.chars().all(valid) {
        return Err(Error::invalid("invalid log group name"));
    }
    Ok(name)
}

/// Text that matches itself inside `/.../`, where it cannot close the expression.
fn regex(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_control() {
            out.push('.');
            continue;
        }
        if c.is_ascii_punctuation() && c != '_' {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `1-58406520-a006649127e371903a2de979`, also from the 32 digits of W3C.
fn xray_id(id: &str) -> Result<String> {
    let id = id.trim().to_ascii_lowercase();
    let plain = w3c_id(&id);
    if plain.len() != 32 || !plain.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::invalid("invalid X-Ray trace id"));
    }
    Ok(format!("1-{}-{}", &plain[..8], &plain[8..]))
}

fn w3c_id(id: &str) -> String {
    let id = id.trim();
    id.strip_prefix("1-").unwrap_or(id).replace('-', "")
}

type Fields = Vec<(String, String)>;

fn field<'a>(row: &'a Fields, name: &str) -> Option<&'a str> {
    row.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// `2023-11-14 22:13:20.000`, always UTC, to RFC 3339.
fn insights_time(text: &str) -> Option<String> {
    let text = format!("{}Z", text.replacen(' ', "T", 1));
    parse_ms(&text).map(|_| text)
}

/// `@log` is `account:group`.
fn group_of(row: &Fields) -> Option<String> {
    let log = field(row, "@log")?;
    Some(
        log.split_once(':')
            .map_or(log, |(_, group)| group)
            .to_owned(),
    )
}

/// JSON of a line, also after the prefix Lambda writes.
fn payload(message: &str) -> Option<Value> {
    let start = message.find('{')?;
    let value: Value = serde_json::from_str(message[start..].trim_end()).ok()?;
    value.is_object().then_some(value)
}

fn trace_of(message: &str, json: Option<&Value>) -> Option<String> {
    let names = [
        "/trace_id",
        "/traceId",
        "/xray_trace_id",
        "/xrayTraceId",
        "/trace",
    ];
    if let Some(id) = json.and_then(|j| pick(j, &names)) {
        return Some(id.to_owned());
    }
    message
        .split(|c: char| !(c.is_ascii_hexdigit() || c == '-'))
        .find(|word| word.len() == 35 && word.starts_with("1-") && xray_id(word).is_ok())
        .map(str::to_owned)
}

fn log_line(row: &Fields) -> LogLine {
    let raw = field(row, "@message").unwrap_or("").trim_end();
    let json = payload(raw);
    let mut attributes = BTreeMap::new();
    for (name, value) in row {
        if !matches!(name.as_str(), "@timestamp" | "@message" | "@ptr") {
            attributes.insert(name.clone(), clip(value));
        }
    }
    if let Some(json) = &json {
        flatten(&mut attributes, "", json);
    }
    let named = json
        .as_ref()
        .and_then(|j| pick(j, &["/level", "/severity", "/log_level"]));
    // `[ERROR]`, `ERROR` or `ERROR:` among the first words.
    let written = || {
        raw.split_whitespace()
            .take(5)
            .find_map(|w| level(w.trim_matches(|c: char| !c.is_ascii_alphabetic())))
    };
    let whole = raw.starts_with('{');
    let message = json
        .as_ref()
        .filter(|_| whole)
        .and_then(|j| pick(j, &["/message", "/msg"]));
    LogLine {
        at_ms: field(row, "@timestamp")
            .and_then(insights_time)
            .and_then(|t| parse_ms(&t))
            .unwrap_or(0),
        level: named.and_then(level).or_else(written),
        message: message.unwrap_or(raw).to_owned(),
        service: group_of(row),
        trace_id: trace_of(raw, json.as_ref()),
        attributes,
    }
}

/// Type and message of the error in a log line.
fn error_of(message: &str) -> (String, String) {
    if let Some(json) = payload(message) {
        let kind = pick(
            &json,
            &[
                "/errorType",
                "/error/type",
                "/error/name",
                "/exception/type",
            ],
        );
        let text = pick(
            &json,
            &[
                "/errorMessage",
                "/error/message",
                "/exception/message",
                "/message",
                "/msg",
                "/error",
            ],
        );
        if let Some(text) = text {
            let (guessed, rest) = headline(text);
            return match kind {
                Some(kind) => (kind.to_owned(), clip(text)),
                None => (guessed, rest),
            };
        }
    }
    // `[ERROR] KeyError: 'x'` in the Python of Lambda.
    let text = message.trim_start();
    let text = text.strip_prefix("[ERROR]").map_or(text, str::trim_start);
    headline(text)
}

/// Same for messages that only differ in numbers and ids.
fn fingerprint(kind: &str, message: &str) -> String {
    let words = message.split_whitespace().map(|word| {
        if word.contains(|c: char| c.is_ascii_digit()) {
            "#"
        } else {
            word
        }
    });
    let text = words.collect::<Vec<_>>().join(" ");
    format!("{kind}: {text}").chars().take(200).collect()
}

/// Longest plain part of the message, which the log line surely has.
fn needle(kind: &str, message: &str) -> String {
    if kind != "Error" {
        return kind.to_owned();
    }
    message
        .split(|c: char| !(c.is_ascii_alphabetic() || " _.-".contains(c)))
        .map(str::trim)
        .max_by_key(|part| part.len())
        .unwrap_or("")
        .chars()
        .take(80)
        .collect()
}

/// Seconds between points: the detail CloudWatch keeps depends on the age.
fn metric_period(range: TimeRange, max_points: u32) -> u64 {
    let unit = match now_ms().saturating_sub(range.from_ms) / DAY_MS {
        0..15 => 60,
        15..63 => 300,
        _ => 3600,
    };
    range.step_secs(max_points).div_ceil(unit) * unit
}

fn metric_queries(expression: &str, period: u64) -> Result<Vec<Value>> {
    if !expression.starts_with('[') {
        return Ok(vec![
            json!({ "Id": "q1", "Expression": expression, "Period": period }),
        ]);
    }
    let mut queries: Vec<Value> = serde_json::from_str(expression)
        .map_err(|e| Error::invalid(format!("invalid list of MetricDataQueries: {e}")))?;
    for query in &mut queries {
        let place = if query.get("MetricStat").is_some() {
            &mut query["MetricStat"]
        } else {
            query
        };
        let place = place
            .as_object_mut()
            .ok_or_else(|| Error::invalid("each MetricDataQuery is an object"))?;
        place.entry("Period").or_insert_with(|| period.into());
    }
    Ok(queries)
}

/// Expression that draws the metric for every value of its dimensions.
fn search_expression(namespace: &str, name: &str, dimensions: &[&str]) -> String {
    let plain = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || c == '/');
    let schema = std::iter::once(&namespace)
        .chain(dimensions)
        .map(|s| {
            if plain(s) {
                (*s).to_owned()
            } else {
                format!("\"{s}\"")
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    let mut exact = String::new();
    for c in name.chars() {
        if "\"\\()".contains(c) {
            exact.push('\\');
        }
        exact.push(c);
    }
    format!("SEARCH('{{{schema}}} MetricName=\"{exact}\"', 'Average')")
}

fn metric_catalog(metrics: &[Value], text: &str) -> Vec<CatalogItem> {
    let mut found = BTreeMap::new();
    for metric in metrics {
        let namespace = pick(metric, &["/Namespace"]).unwrap_or("");
        let name = pick(metric, &["/MetricName"]).unwrap_or("");
        let dimensions: Vec<_> = items(metric, "Dimensions")
            .iter()
            .filter_map(|d| pick(d, &["/Name"]))
            .collect();
        // A single quote would end the expression, and has no documented escape.
        if [namespace, name]
            .iter()
            .chain(&dimensions)
            .any(|s| s.contains('\''))
        {
            continue;
        }
        let by = match dimensions.as_slice() {
            [] => String::new(),
            names => format!(" by {}", names.join(", ")),
        };
        let item = CatalogItem {
            id: search_expression(namespace, name, &dimensions),
            name: name.to_owned(),
            detail: format!("{namespace}{by}"),
            signal: Some(Signal::Metrics),
        };
        if text.is_empty() || matches(text, &item) {
            found.insert(item.id.clone(), item);
        }
    }
    found.into_values().take(MAX_METRICS).collect()
}

fn alert(alarm: &Value, region: &str) -> Alert {
    let name = pick(alarm, &["/AlarmName"]).unwrap_or("");
    let mut labels = BTreeMap::new();
    for (label, key) in [
        ("namespace", "/Namespace"),
        ("metric", "/MetricName"),
        ("rule", "/AlarmRule"),
    ] {
        if let Some(value) = pick(alarm, &[key]) {
            labels.insert(label.to_owned(), value.to_owned());
        }
    }
    for dimension in items(alarm, "Dimensions") {
        if let (Some(k), Some(v)) = (pick(dimension, &["/Name"]), pick(dimension, &["/Value"])) {
            labels.insert(k.to_owned(), v.to_owned());
        }
    }
    let since = ["StateTransitionedTimestamp", "StateUpdatedTimestamp"];
    Alert {
        name: name.to_owned(),
        // CloudWatch has no severity.
        severity: Severity::Warning,
        since_ms: since
            .iter()
            .find_map(|k| alarm.get(*k)?.as_f64())
            .map(|secs| (secs * 1000.0) as u64),
        summary: pick(alarm, &["/AlarmDescription", "/StateReason"])
            .unwrap_or("")
            .to_owned(),
        silenced: alarm.get("ActionsEnabled").and_then(Value::as_bool) == Some(false)
            || pick(alarm, &["/ActionsSuppressedBy"]).is_some(),
        labels,
        url: Some(format!(
            "https://{region}.console.aws.amazon.com/cloudwatch/home?region={region}#alarmsV2:alarm/{}",
            segment(name)
        )),
    }
}

fn trace_expression(query: &ObserveQuery) -> Result<String> {
    if !query.expression.trim().is_empty() {
        return Ok(query.expression.trim().to_owned());
    }
    let f = &query.filters;
    let text = |value: &str| {
        // The documentation has no escape for them.
        if value.contains(['"', '\\']) {
            return Err(Error::invalid(
                "X-Ray filters do not accept quotes or backslashes",
            ));
        }
        Ok(format!("\"{value}\""))
    };
    let mut parts = Vec::new();
    if !f.service.is_empty() {
        // The service may be the log group of a Lambda function.
        let name = f.service.strip_prefix("/aws/lambda/").unwrap_or(&f.service);
        parts.push(format!("service({})", text(name)?));
    }
    if !f.environment.is_empty() {
        parts.push(format!(
            "annotation[environment] = {}",
            text(&f.environment)?
        ));
    }
    if !f.text.is_empty() {
        parts.push(format!("http.url CONTAINS {}", text(&f.text)?));
    }
    if f.only_errors {
        parts.push("ok = false".into());
    }
    Ok(parts.join(" AND "))
}

fn trace_summary(value: &Value) -> Option<TraceSummary> {
    let id = pick(value, &["/Id"])?;
    let service = pick(value, &["/EntryPoint/Name", "/ServiceIds/0/Name"]);
    let request = pick(value, &["/Http/HttpURL"]).map(|address| {
        let path =
            url::Url::parse(address).map_or_else(|_| address.to_owned(), |u| u.path().to_owned());
        format!(
            "{} {path}",
            pick(value, &["/Http/HttpMethod"]).unwrap_or("")
        )
        .trim()
        .to_owned()
    });
    // Without `StartTime`, the id has the second it started.
    let written = || {
        id.split('-')
            .nth(1)
            .and_then(|s| u32::from_str_radix(s, 16).ok())
    };
    let start = value.get("StartTime").and_then(Value::as_f64);
    let start = start.or_else(|| written().map(f64::from)).unwrap_or(0.0);
    let flag = |key: &str| value.get(key).and_then(Value::as_bool) == Some(true);
    Some(TraceSummary {
        trace_id: id.to_owned(),
        name: request
            .or(service.map(str::to_owned))
            .unwrap_or_else(|| id.to_owned()),
        service: service.map(str::to_owned),
        start_ms: (start * 1000.0) as u64,
        duration_ms: value.get("Duration").and_then(Value::as_f64).unwrap_or(0.0) * 1000.0,
        error: flag("HasFault") || flag("HasError"),
        spans: None,
    })
}

/// A segment or subsegment, and the ones inside it. `inside` is the segment and its id.
fn read_segment(out: &mut Vec<Span>, segment: &Value, inside: Option<(&str, &str)>) {
    let id = pick(segment, &["/id"]).unwrap_or("");
    let name = pick(segment, &["/name"]).unwrap_or("");
    let secs = |key: &str| segment.get(key).and_then(Value::as_f64);
    let start = secs("start_time").unwrap_or(0.0);
    let flag = |key: &str| segment.get(key).and_then(Value::as_bool) == Some(true);
    let mut attributes = BTreeMap::new();
    for key in [
        "namespace",
        "origin",
        "in_progress",
        "http",
        "sql",
        "annotations",
        "aws",
        "user",
        "cause",
        "throttle",
    ] {
        flatten(&mut attributes, key, &segment[key]);
    }
    // A subsegment sent apart does not say which service it is from: filled in later.
    let loose = pick(segment, &["/type"]) == Some("subsegment");
    let service = match inside {
        Some((service, _)) => service,
        None if loose => "",
        None => name,
    };
    out.push(Span {
        id: id.to_owned(),
        parent_id: inside
            .map(|(_, parent)| parent)
            .or(pick(segment, &["/parent_id"]))
            .map(str::to_owned),
        name: name.to_owned(),
        service: service.to_owned(),
        start_ms: start * 1000.0,
        duration_ms: secs("end_time").map_or(0.0, |end| ((end - start) * 1000.0).max(0.0)),
        error: flag("fault") || flag("error"),
        attributes,
    });
    for child in items(segment, "subsegments") {
        read_segment(out, child, Some((service, id)));
    }
}

/// Gives the subsegments sent apart the service of the nearest parent that has one.
fn fill_services(spans: &mut [Span]) {
    let known: BTreeMap<String, (String, Option<String>)> = spans
        .iter()
        .map(|s| (s.id.clone(), (s.service.clone(), s.parent_id.clone())))
        .collect();
    for span in spans.iter_mut().filter(|s| s.service.is_empty()) {
        let mut parent = span.parent_id.clone();
        for _ in 0..32 {
            let Some((service, next)) = parent.as_ref().and_then(|p| known.get(p)) else {
                break;
            };
            if !service.is_empty() {
                span.service = service.clone();
                break;
            }
            parent = next.clone();
        }
        if span.service.is_empty() {
            span.service = span.name.clone();
        }
    }
}

impl Aws {
    pub fn new(config: SourceConfig) -> Result<Self> {
        Self::build(config, None, system_cli())
    }

    fn build(config: SourceConfig, base: Option<String>, cli: Arc<dyn Cli>) -> Result<Self> {
        let o = &config.source.options;
        let (region, profile) = (o.region.clone(), o.profile.clone());
        if !region.is_empty() {
            checked("region", &region, "-")?;
        }
        if !profile.is_empty() {
            checked("profile", &profile, "-_.@/+:")?;
        }
        Ok(Self {
            client: Arc::new(Client {
                hosts: Hosts::new(config, base),
                cli,
                keys: Cache::default(),
                region,
                profile,
            }),
            patience: PATIENCE,
        })
    }

    /// Items of `key`, following the pages while `more` wants them.
    async fn pages(
        &self,
        service: Service,
        action: &str,
        mut body: Value,
        keys: &[&str],
        more: impl Fn(&[Value]) -> bool + Send,
    ) -> Result<Vec<Value>> {
        let mut found = Vec::new();
        for _ in 0..MAX_PAGES {
            let page = self.client.call(service, action, &body).await?;
            for key in keys {
                found.extend_from_slice(items(&page, key));
            }
            match pick(&page, &["/NextToken"]) {
                Some(token) if more(&found) => body["NextToken"] = token.into(),
                _ => break,
            }
        }
        Ok(found)
    }

    async fn insights(
        &self,
        query: &LogQuery,
        text: &str,
        range: TimeRange,
        limit: u32,
    ) -> Result<Vec<Fields>> {
        let mut body = json!({
            "queryString": text,
            "startTime": range.from_ms / 1000,
            "endTime": range.to_ms / 1000,
            "limit": limit.clamp(1, 10_000),
        });
        if !query.groups.is_empty() {
            body["logGroupIdentifiers"] = json!(query.groups);
        }
        // In a task, so that a request cancelled while it starts still gets the id and is stopped.
        let client = self.client.clone();
        let start = tokio::spawn(async move {
            let answer = client.call(Service::Logs, "StartQuery", &body).await?;
            let id = pick(&answer, &["/queryId"])
                .ok_or_else(|| {
                    Error::new(ErrorCode::Network, "CloudWatch did not start the query")
                })?
                .to_owned();
            Ok::<_, Error>(Running {
                client,
                id,
                finished: false,
            })
        });
        let mut running = start
            .await
            .map_err(|_| Error::internal("the query could not be started"))??;
        let deadline = Instant::now() + self.patience;
        let mut wait = Duration::from_millis(300);
        let body = json!({ "queryId": running.id, "maxItems": 10_000 });
        loop {
            let answer = self
                .client
                .call(Service::Logs, "GetQueryResults", &body)
                .await?;
            match pick(&answer, &["/status"]).unwrap_or("") {
                "Complete" => {
                    running.finished = true;
                    return Ok(items(&answer, "results").iter().map(read_fields).collect());
                }
                "Scheduled" | "Running" | "Unknown" => {}
                other => {
                    running.finished = true;
                    return Err(Error::invalid(format!(
                        "the CloudWatch query ended as {}",
                        other.to_lowercase()
                    )));
                }
            }
            if Instant::now() + wait > deadline {
                return Err(Error::new(
                    ErrorCode::Timeout,
                    "the CloudWatch query took too long and was stopped: shorten the period",
                ));
            }
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(Duration::from_secs(2));
        }
    }

    async fn metrics(
        &self,
        expression: &str,
        range: TimeRange,
        max_points: u32,
    ) -> Result<QueryResult> {
        if expression.is_empty() {
            return Err(Error::invalid("write a CloudWatch expression"));
        }
        let mut body = json!({
            "StartTime": range.from_ms / 1000,
            "EndTime": range.to_ms.div_ceil(1000),
            "ScanBy": "TimestampAscending",
            "MetricDataQueries": metric_queries(expression, metric_period(range, max_points))?,
        });
        // A long answer comes in pages, each with a part of the points of the same series.
        let mut series: Vec<(String, Series)> = Vec::new();
        for _ in 0..MAX_PAGES {
            let page = self
                .client
                .call(Service::Metrics, "GetMetricData", &body)
                .await?;
            for result in items(&page, "MetricDataResults") {
                let status = pick(result, &["/StatusCode"]).unwrap_or("");
                if matches!(status, "InternalError" | "Forbidden") {
                    let reason = pick(result, &["/Messages/0/Value"]).unwrap_or(status);
                    return Err(Error::invalid(format!(
                        "the metric failed: {}",
                        clip(reason)
                    )));
                }
                let name = pick(result, &["/Label", "/Id"]).unwrap_or("");
                let key = format!("{} {name}", pick(result, &["/Id"]).unwrap_or(""));
                let points = items(result, "Timestamps")
                    .iter()
                    .zip(items(result, "Values"));
                let points =
                    points.filter_map(|(at, v)| Some(((at.as_f64()? * 1000.0) as u64, v.as_f64())));
                match series.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, known)) => known.points.extend(points),
                    None => series.push((
                        key,
                        Series {
                            name: name.to_owned(),
                            points: points.collect(),
                            ..Series::default()
                        },
                    )),
                }
            }
            if let (true, Some(reason)) = (series.is_empty(), pick(&page, &["/Messages/0/Value"])) {
                return Err(Error::invalid(format!(
                    "the query failed: {}",
                    clip(reason)
                )));
            }
            match pick(&page, &["/NextToken"]) {
                Some(token) => body["NextToken"] = token.into(),
                None => break,
            }
        }
        let series = series.into_iter().map(|(_, mut s)| {
            s.points.sort_by_key(|p| p.0);
            s
        });
        Ok(QueryResult::Series {
            series: series.collect(),
        })
    }

    fn error_source(query: &ObserveQuery) -> Result<LogQuery> {
        if !query.expression.trim().is_empty() {
            return LogQuery::parse(&query.expression);
        }
        let filters = QueryFilters {
            only_errors: true,
            ..query.filters.clone()
        };
        LogQuery::from_filters(&filters)
    }

    async fn errors(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        limit: u32,
    ) -> Result<QueryResult> {
        let source = Self::error_source(query)?;
        let rows = self
            .insights(&source, &source.text, range, ERROR_SAMPLE)
            .await?;
        let mut groups: BTreeMap<String, ErrorGroup> = BTreeMap::new();
        for row in &rows {
            let raw = field(row, "@message").unwrap_or("");
            let (kind, message) = error_of(raw);
            let at = field(row, "@timestamp")
                .and_then(insights_time)
                .and_then(|t| parse_ms(&t));
            let service = group_of(row).or_else(|| source.groups.first().cloned());
            let key = fingerprint(&kind, &message);
            let entry = groups
                .entry(format!("{} {key}", service.as_deref().unwrap_or("")))
                .or_insert_with(|| ErrorGroup {
                    id: json!([source.groups, source.text, key, needle(&kind, &message)])
                        .to_string(),
                    kind,
                    message,
                    service,
                    count: 0,
                    first_ms: at,
                    last_ms: at,
                });
            entry.count += 1;
            entry.first_ms = entry.first_ms.min(at).or(at);
            entry.last_ms = entry.last_ms.max(at);
        }
        let mut groups: Vec<_> = groups.into_values().collect();
        groups.sort_by_key(|g| std::cmp::Reverse((g.count, g.last_ms)));
        groups.truncate(limit.max(1) as usize);
        Ok(QueryResult::Errors { groups })
    }

    async fn traces(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        limit: u32,
    ) -> Result<QueryResult> {
        if query.expression.trim().is_empty() && !query.filters.trace_id.is_empty() {
            let trace = self.trace(&query.filters.trace_id, range).await?;
            let root = trace.spans.iter().find(|s| s.parent_id.is_none());
            let traces = root.map(|root| TraceSummary {
                trace_id: trace.trace_id.clone(),
                name: root.name.clone(),
                service: Some(root.service.clone()),
                start_ms: root.start_ms as u64,
                duration_ms: root.duration_ms,
                error: trace.spans.iter().any(|s| s.error),
                spans: u32::try_from(trace.spans.len()).ok(),
            });
            return Ok(QueryResult::Traces {
                traces: traces.into_iter().collect(),
            });
        }
        let filter = trace_expression(query)?;
        let limit = limit.clamp(1, 1000) as usize;
        let mut found: Vec<TraceSummary> = Vec::new();
        let mut end = range.to_ms;
        // X-Ray refuses a period longer than a day: goes back one day at a time.
        while end > range.from_ms && found.len() < limit {
            let start = range.from_ms.max(end.saturating_sub(DAY_MS));
            let mut body = json!({
                "StartTime": start as f64 / 1000.0,
                "EndTime": end as f64 / 1000.0,
            });
            if !filter.is_empty() {
                body["FilterExpression"] = filter.as_str().into();
            }
            let wanted = limit - found.len();
            let page = self
                .pages(
                    Service::Traces,
                    "TraceSummaries",
                    body,
                    &["TraceSummaries"],
                    |f| f.len() < wanted,
                )
                .await?;
            found.extend(page.iter().filter_map(trace_summary));
            end = start;
        }
        found.sort_by_key(|t| std::cmp::Reverse(t.start_ms));
        found.truncate(limit);
        Ok(QueryResult::Traces { traces: found })
    }

    /// One page: the text filters in the server.
    async fn log_groups(&self, text: &str) -> Result<Vec<String>> {
        let valid = |c: char| c.is_ascii_alphanumeric() || "._-/#".contains(c);
        // No log group has another character.
        if !text.chars().all(valid) {
            return Ok(Vec::new());
        }
        let mut body = json!({ "limit": 50 });
        if !text.is_empty() {
            body["logGroupNamePattern"] = text.into();
        }
        let answer = self
            .client
            .call(Service::Logs, "DescribeLogGroups", &body)
            .await?;
        let names = items(&answer, "logGroups").iter();
        Ok(names
            .filter_map(|g| pick(g, &["/logGroupName"]).map(str::to_owned))
            .collect())
    }
}

fn read_fields(row: &Value) -> Fields {
    row.as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            Some((
                pick(f, &["/field"])?.to_owned(),
                f.get("value")?.as_str()?.to_owned(),
            ))
        })
        .filter(|(name, _)| name != "@ptr")
        .collect()
}

/// Columns in the order they appear, because a row leaves out the ones without a value.
fn as_table(rows: &[Fields]) -> (Vec<String>, Vec<Row>) {
    let mut columns: Vec<String> = Vec::new();
    for (name, _) in rows.iter().flatten() {
        if !columns.contains(name) {
            columns.push(name.clone());
        }
    }
    let rows = rows
        .iter()
        .map(|row| {
            columns
                .iter()
                .map(|c| field(row, c).map(str::to_owned))
                .collect()
        })
        .collect();
    (columns, rows)
}

fn as_series(columns: &[String], rows: &[Row]) -> Option<Vec<Series>> {
    let time = columns
        .iter()
        .position(|c| c.starts_with("bin(") || c == "@timestamp")?;
    let mut rows = rows.to_vec();
    for row in &mut rows {
        row[time] = row[time].as_deref().and_then(insights_time);
    }
    let numbers: Vec<usize> = (0..columns.len())
        .filter(|i| *i != time)
        .filter(|i| {
            let mut values = rows.iter().filter_map(|r| r[*i].as_deref()).peekable();
            values.peek().is_some() && values.all(|v| v.parse::<f64>().is_ok())
        })
        .collect();
    (!numbers.is_empty()).then(|| pivot(columns, &rows, time, &numbers))
}

#[async_trait]
impl TelemetrySource for Aws {
    async fn test(&self) -> Result<SourceInfo> {
        let body = json!({ "MaxRecords": 1 });
        self.client
            .call(Service::Metrics, "DescribeAlarms", &body)
            .await?;
        let profile = match self.client.profile.as_str() {
            "" => String::new(),
            name => format!(" ({name})"),
        };
        Ok(SourceInfo {
            description: format!("AWS {}{profile}", self.client.region),
        })
    }

    async fn query(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        max_points: u32,
        limit: u32,
    ) -> Result<QueryResult> {
        let expression = query.expression.trim();
        match query.signal {
            Signal::Metrics if after_source(expression).is_none() => {
                self.metrics(expression, range, max_points).await
            }
            Signal::Metrics | Signal::Logs => {
                let source = if expression.is_empty() {
                    LogQuery::from_filters(&query.filters)?
                } else {
                    LogQuery::parse(expression)?
                };
                let rows = self.insights(&source, &source.text, range, limit).await?;
                let has = |name| !rows.is_empty() && rows.iter().all(|r| field(r, name).is_some());
                if query.signal == Signal::Logs
                    && (rows.is_empty() || (has("@timestamp") && has("@message")))
                {
                    return Ok(QueryResult::Logs {
                        lines: rows.iter().map(log_line).collect(),
                    });
                }
                let truncated = rows.len() >= limit as usize;
                let (columns, rows) = as_table(&rows);
                if query.signal == Signal::Metrics
                    && let Some(series) = as_series(&columns, &rows)
                {
                    return Ok(QueryResult::Series { series });
                }
                Ok(QueryResult::Table {
                    columns,
                    rows,
                    truncated,
                })
            }
            Signal::Errors => self.errors(query, range, limit).await,
            Signal::Traces => self.traces(query, range, limit).await,
            Signal::Alerts => {
                let body = json!({
                    "StateValue": "ALARM",
                    "AlarmTypes": ["MetricAlarm", "CompositeAlarm", "LogAlarm"],
                    "MaxRecords": 100,
                });
                let limit = limit.max(1) as usize;
                let keys = ["CompositeAlarms", "MetricAlarms", "LogAlarms"];
                let found = self
                    .pages(Service::Metrics, "DescribeAlarms", body, &keys, |f| {
                        f.len() < limit
                    })
                    .await?;
                let alerts = found
                    .iter()
                    .take(limit)
                    .map(|a| alert(a, &self.client.region));
                Ok(QueryResult::Alerts {
                    alerts: alerts.collect(),
                })
            }
        }
    }

    async fn catalog(&self, request: &CatalogRequest) -> Result<Vec<CatalogItem>> {
        let text = request.text.trim();
        let simple = |id: &str, detail: &str| CatalogItem {
            id: id.to_owned(),
            name: id.to_owned(),
            detail: detail.to_owned(),
            signal: None,
        };
        let mut found = match request.kind {
            CatalogKind::Accounts => {
                let args = ["configure", "list-profiles"];
                let out = login(self.client.cli.as_ref(), "aws", &args, LOGIN).await?;
                out.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(|name| simple(name, ""))
                    .collect()
            }
            CatalogKind::Regions => REGIONS.iter().map(|(id, name)| simple(id, name)).collect(),
            CatalogKind::Services => {
                let groups = self.log_groups(text).await?;
                groups
                    .iter()
                    .map(|name| simple(name, "CloudWatch Logs"))
                    .collect()
            }
            CatalogKind::Metrics => {
                // Only the ones with data in the last three hours.
                let body = json!({ "RecentlyActive": "PT3H" });
                let found = self
                    .pages(Service::Metrics, "ListMetrics", body, &["Metrics"], |_| {
                        true
                    })
                    .await?;
                metric_catalog(&found, text)
            }
            _ => Vec::new(),
        };
        found.retain(|item| matches(text, item));
        Ok(found)
    }

    fn searches_by_text(&self) -> bool {
        true
    }

    async fn resources(&self, text: &str) -> Result<Vec<Resource>> {
        let region = &self.client.region;
        let groups = self.log_groups(text.trim()).await?;
        Ok(groups
            .into_iter()
            .map(|name| Resource {
                id: name.clone(),
                name,
                kind: ResourceKind::Resource,
                detail: format!("CloudWatch Logs {region}"),
                ..Resource::default()
            })
            .collect())
    }

    async fn error(&self, id: &str, range: TimeRange) -> Result<ErrorDetail> {
        let (groups, text, key, needle): (Vec<String>, String, String, String) =
            serde_json::from_str(id).map_err(|_| Error::invalid("invalid error id"))?;
        let source = LogQuery { groups, text };
        let text = if needle.is_empty() {
            source.text.clone()
        } else {
            source.filter(&format!("@message like /{}/", regex(&needle)))
        };
        let rows = self.insights(&source, &text, range, 200).await?;
        let found = rows
            .iter()
            .filter_map(|row| {
                let raw = field(row, "@message")?;
                let (kind, message) = error_of(raw);
                (fingerprint(&kind, &message) == key).then(|| (log_line(row), kind, message, raw))
            })
            .max_by_key(|(line, ..)| line.at_ms);
        let (line, kind, message, raw) =
            found.ok_or_else(|| Error::not_found("an occurrence of the error in the period"))?;
        let frames = payload(raw).and_then(|json| {
            let stack = ["stack", "stackTrace", "stack_trace"]
                .iter()
                .find_map(|k| json.get(*k))?;
            Some(match stack {
                Value::Array(lines) => {
                    let lines: Vec<_> = lines.iter().filter_map(Value::as_str).collect();
                    lines.join("\n")
                }
                Value::String(text) => text.clone(),
                other => other.to_string(),
            })
        });
        let raw = raw.trim();
        Ok(ErrorDetail {
            at_ms: line.at_ms,
            kind,
            message,
            service: line.service.or_else(|| source.groups.first().cloned()),
            stack: frames.or_else(|| raw.contains('\n').then(|| raw.to_owned())),
            trace_id: line.trace_id,
            attributes: line.attributes,
            url: None,
        })
    }

    async fn trace(&self, trace_id: &str, _range: TimeRange) -> Result<Trace> {
        let id = xray_id(trace_id)?;
        let body = json!({ "TraceIds": [id] });
        let pages = self
            .pages(Service::Traces, "Traces", body, &["Traces"], |_| true)
            .await?;
        let mut spans = Vec::new();
        for segment in pages.iter().flat_map(|t| items(t, "Segments")) {
            let document = pick(segment, &["/Document"]).unwrap_or("");
            if let Ok(document) = serde_json::from_str(document) {
                read_segment(&mut spans, &document, None);
            }
        }
        if spans.is_empty() {
            return Err(Error::not_found("the trace in X-Ray"));
        }
        fill_services(&mut spans);
        let cut = pages.iter().any(|t| t["LimitExceeded"] == true);
        let region = &self.client.region;
        let url = format!(
            "https://{region}.console.aws.amazon.com/cloudwatch/home?region={region}#xray:traces/{id}"
        );
        Ok(trace(&id, spans, cut, Some(url)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::cloud::testing::*;
    use super::*;
    use crate::testing::Server;

    const RANGE: TimeRange = TimeRange {
        from_ms: 1_700_000_000_000,
        to_ms: 1_700_003_600_000,
    };

    fn source(server: &Server, cli: Arc<FakeCli>) -> Aws {
        let options = SourceOptions {
            region: "us-east-1".into(),
            profile: "org/Read".into(),
            ..SourceOptions::default()
        };
        let config = server.config(SourceKind::Aws, options);
        Aws::build(config, Some(server.url()), cli).unwrap()
    }

    fn logged_in() -> Arc<FakeCli> {
        let keys = r#"{"Version":1,"AccessKeyId":"AKIDEXAMPLE","SecretAccessKey":"s3cr3t","SessionToken":"sess-tok","Expiration":"2099-01-01T00:00:00+00:00"}"#;
        FakeCli::new(vec![
            (
                "aws configure export-credentials --format process --profile org/Read",
                Ok(keys.into()),
            ),
            (
                "aws configure list-profiles",
                Ok("default\norg/Read\n".into()),
            ),
        ])
    }

    fn actions(server: &Server) -> Vec<String> {
        let requests = server.requests();
        requests
            .iter()
            .map(|r| {
                r.header("x-amz-target")
                    .unwrap_or(&r.target)
                    .rsplit('.')
                    .next()
                    .unwrap()
                    .to_owned()
            })
            .collect()
    }

    /// Vectors of the suite AWS publishes in `awslabs/aws-c-auth`: get-vanilla,
    /// post-x-www-form-urlencoded and post-sts-header-before.
    #[test]
    fn signs_like_the_official_vectors() {
        let date = "20150830T123600Z";
        let host = ("host", "example.amazonaws.com");
        let mut keys = Keys {
            id: "AKIDEXAMPLE".into(),
            secret: Secret::new("wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY"),
            session: None,
        };
        let sign = |keys: &Keys, method: &str, headers: &[(&str, &str)], body: &str| {
            let scope = ("us-east-1", "service");
            signature(keys, scope, date, method, "/", headers, body.as_bytes()).unwrap()
        };
        assert_eq!(
            sign(&keys, "GET", &[host, ("x-amz-date", date)], ""),
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, \
             SignedHeaders=host;x-amz-date, \
             Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"
        );
        let form = [
            ("content-length", "13"),
            ("content-type", "application/x-www-form-urlencoded"),
            host,
            (
                "x-amz-content-sha256",
                "9095672bbd1f56dfc5b65f3e153adc8731a4a654192329106275f4c7b24d0b6e",
            ),
            ("x-amz-date", date),
        ];
        assert!(
            sign(&keys, "POST", &form, "Param1=value1")
                .ends_with("d3875051da38690788ef43de4db0d8f280229d82040bfac253562e56c3f20e0b")
        );
        let session = "AQoDYXdzEPT//////////wEXAMPLEtc764bNrC9SAPBSM22wDOk4x4HIZ8j4FZTwdQWLWsKWHGBuFqwAeMicRXmxfpSPfIeoIYRqTflfKD8YUuwthAx7mSEI/qkPpKPi/kMcGdQrmGdeehM4IC1NtBmUpp2wUE8phUZampKsburEDy0KPkyQDYwT7WZ0wq5VSXDvp75YU9HFvlRd8Tx6q6fE8YQcHNVXAkiY9q6d+xo0rKwT38xVqr7ZD0u0iPPkUL64lIZbqBAz+scqKmlzm8FDrypNC9Yjc8fPOLn9FX9KSYvKTr4rvx3iSIlTJabIQwj2ICCR/oLxBA==";
        keys.session = Some(Secret::new(session));
        let headers = [
            host,
            ("x-amz-date", date),
            ("x-amz-security-token", session),
        ];
        assert!(
            sign(&keys, "POST", &headers, "")
                .ends_with("85d96828115b5dc0cfc3bd16ad9e210dd772bbebba041836c64533a82be05ead")
        );
    }

    #[tokio::test]
    async fn metrics_become_series_and_the_request_is_signed() {
        let answer = r#"{"Messages":[],"MetricDataResults":[{"Id":"q1","Label":"i-1","StatusCode":"Complete",
          "Timestamps":[1700000300,1700000000],"Values":[2.5,1]}]}"#;
        let server = Server::start([("POST / | MetricDataQueries", 200, answer)]).await;
        let cli = logged_in();
        let aws = source(&server, cli.clone());
        let expression = "SELECT AVG(CPUUtilization) FROM \"AWS/EC2\" GROUP BY InstanceId";
        for _ in 0..2 {
            let result = aws
                .query(&query(Signal::Metrics, expression), RANGE, 60, 10)
                .await
                .unwrap();
            let QueryResult::Series { series } = result else {
                panic!()
            };
            assert_eq!(series[0].name, "i-1");
            assert_eq!(
                series[0].points,
                [
                    (1_700_000_000_000, Some(1.0)),
                    (1_700_000_300_000, Some(2.5))
                ]
            );
        }
        assert_eq!(cli.ran().len(), 1);
        let request = &server.requests()[0];
        assert_eq!(
            request.header("content-type"),
            Some("application/x-amz-json-1.0")
        );
        assert_eq!(request.header("x-amz-security-token"), Some("sess-tok"));
        // The server signs what it received and compares.
        let keys = Keys {
            id: "AKIDEXAMPLE".into(),
            secret: Secret::new("s3cr3t"),
            session: None,
        };
        let names = [
            "content-type",
            "host",
            "x-amz-date",
            "x-amz-security-token",
            "x-amz-target",
        ];
        let headers = names.map(|n| (n, request.header(n).unwrap()));
        let date = request.header("x-amz-date").unwrap();
        let scope = ("us-east-1", "monitoring");
        let expected = signature(
            &keys,
            scope,
            date,
            "POST",
            &request.target,
            &headers,
            request.body.as_bytes(),
        )
        .unwrap();
        assert_eq!(request.header("authorization"), Some(expected.as_str()));
    }

    #[test]
    fn metric_queries_take_an_expression_or_a_list() {
        let one = metric_queries("SEARCH('x', 'Sum')", 300).unwrap();
        assert_eq!(
            one,
            [json!({"Id": "q1", "Expression": "SEARCH('x', 'Sum')", "Period": 300})]
        );
        let list = r#"[{"Id":"e","Expression":"m*2","Period":60},{"Id":"m","MetricStat":{"Stat":"Sum"},"ReturnData":false}]"#;
        let two = metric_queries(list, 300).unwrap();
        assert_eq!(
            (&two[0]["Period"], &two[1]["MetricStat"]["Period"]),
            (&json!(60), &json!(300))
        );
        assert!(metric_queries("[1]", 60).is_err() && metric_queries("[", 60).is_err());
    }

    #[test]
    fn log_groups_come_from_the_source_lines() {
        let q = LogQuery::parse("source '/aws/a', \"b\"\n| SOURCE 'c' | fields @message").unwrap();
        assert_eq!(q.groups, ["/aws/a", "b", "c"]);
        assert_eq!(q.text, "fields @message");
        let native = "SOURCE logGroups(namePrefix: ['x']) | fields @message";
        let q = LogQuery::parse(native).unwrap();
        assert!(q.groups.is_empty());
        assert_eq!(q.text, native);
        for bad in [
            "fields @message",
            "SOURCE 'a",
            "SOURCE 'a',",
            "SOURCE 'a b'",
            "SOURCE 'a' | SOURCE x()",
            "é",
        ] {
            assert!(LogQuery::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(regex("a/b.c|(d)\n"), r"a\/b\.c\|\(d\).");
    }

    #[tokio::test]
    async fn runs_a_log_query_until_it_completes() {
        let results = r#"{"status":"Complete","results":[
          [{"field":"@timestamp","value":"2023-11-14 22:20:00.500"},{"field":"@message","value":"[ERROR] KeyError: 'x' 1-58406520-a006649127e371903a2de979\n"},
           {"field":"@log","value":"123:/aws/lambda/a"},{"field":"@ptr","value":"zzz"}],
          [{"field":"@timestamp","value":"2023-11-14 22:19:00.000"},{"field":"@message","value":"{\"level\":\"warn\",\"msg\":\"slow\",\"ms\":7}"}]]}"#;
        let server = Server::start([
            ("POST / | queryString", 200, r#"{"queryId":"q-1"}"#),
            ("POST / | maxItems", 200, results),
        ])
        .await;
        let aws = source(&server, logged_in());
        let filters = QueryFilters {
            service: "/aws/lambda/a".into(),
            text: "x/ | y".into(),
            ..QueryFilters::default()
        };
        let result = aws
            .query(&filtered(Signal::Logs, filters), RANGE, 60, 50)
            .await
            .unwrap();
        let QueryResult::Logs { lines } = result else {
            panic!()
        };
        assert_eq!(
            (lines[0].at_ms, lines[0].level),
            (1_700_000_400_500, Some(LogLevel::Error))
        );
        assert_eq!(lines[0].service.as_deref(), Some("/aws/lambda/a"));
        assert_eq!(
            lines[0].trace_id.as_deref(),
            Some("1-58406520-a006649127e371903a2de979")
        );
        assert_eq!(
            (lines[1].message.as_str(), lines[1].level),
            ("slow", Some(LogLevel::Warn))
        );
        assert_eq!(lines[1].attributes["ms"], "7");
        assert_eq!(actions(&server), ["StartQuery", "GetQueryResults"]);
        let body: Value = serde_json::from_str(&server.requests()[0].body).unwrap();
        assert_eq!(body["logGroupIdentifiers"], json!(["/aws/lambda/a"]));
        assert_eq!(
            (&body["startTime"], &body["limit"]),
            (&json!(1_700_000_000), &json!(50))
        );
        assert!(
            body["queryString"]
                .as_str()
                .unwrap()
                .contains(r"like /(?i)x\/ \| y/")
        );
        assert!(
            aws.query(&query(Signal::Logs, ""), RANGE, 60, 50)
                .await
                .is_err()
        );
    }

    async fn wait_for_stop(server: &Server) {
        for _ in 0..200 {
            if actions(server).iter().any(|a| a == "StopQuery") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the query was not stopped: {:?}", actions(server));
    }

    #[tokio::test]
    async fn a_query_that_is_slow_or_cancelled_is_stopped() {
        for cancelled in [false, true] {
            let server = Server::start([
                ("POST / | queryString", 200, r#"{"queryId":"q-1"}"#),
                (
                    "POST / | maxItems",
                    200,
                    r#"{"status":"Running","results":[]}"#,
                ),
                ("POST / | queryId", 200, r#"{"success":true}"#),
            ])
            .await;
            let mut aws = source(&server, logged_in());
            let q = query(Signal::Logs, "SOURCE 'a'");
            if cancelled {
                let run = aws.query(&q, RANGE, 60, 50);
                assert!(
                    tokio::time::timeout(Duration::from_millis(250), run)
                        .await
                        .is_err()
                );
            } else {
                aws.patience = Duration::ZERO;
                let e = aws.query(&q, RANGE, 60, 50).await.unwrap_err();
                assert_eq!(e.code, ErrorCode::Timeout);
            }
            wait_for_stop(&server).await;
        }
    }

    #[tokio::test]
    async fn statistics_become_series_or_a_table() {
        let results = r#"{"status":"Complete","results":[
          [{"field":"bin(5m)","value":"2023-11-14 22:20:00.000"},{"field":"n","value":"3"},{"field":"svc","value":"a"}],
          [{"field":"bin(5m)","value":"2023-11-14 22:15:00.000"},{"field":"n","value":"1"},{"field":"svc","value":"a"}]]}"#;
        let server = Server::start([
            ("POST / | queryString", 200, r#"{"queryId":"q-1"}"#),
            ("POST / | maxItems", 200, results),
        ])
        .await;
        let aws = source(&server, logged_in());
        let expression = "SOURCE 'a' | stats count(*) as n by bin(5m), svc";
        let result = aws
            .query(&query(Signal::Metrics, expression), RANGE, 60, 50)
            .await
            .unwrap();
        let QueryResult::Series { series } = result else {
            panic!()
        };
        assert_eq!(series.len(), 1);
        assert_eq!(
            series[0].points,
            [
                (1_700_000_100_000, Some(1.0)),
                (1_700_000_400_000, Some(3.0))
            ]
        );
        let result = aws
            .query(&query(Signal::Logs, expression), RANGE, 60, 50)
            .await
            .unwrap();
        assert!(matches!(result, QueryResult::Table { .. }));
    }

    #[tokio::test]
    async fn groups_the_errors_of_the_logs() {
        let results = r#"{"status":"Complete","results":[
          [{"field":"@timestamp","value":"2023-11-14 22:20:00.000"},{"field":"@message","value":"[ERROR] KeyError: user 42\nTraceback\n  at x"}],
          [{"field":"@timestamp","value":"2023-11-14 22:19:00.000"},{"field":"@message","value":"[ERROR] KeyError: user 7"}],
          [{"field":"@timestamp","value":"2023-11-14 22:18:00.000"},{"field":"@message","value":"2023\tid\tERROR\tInvoke Error\t{\"errorType\":\"TypeError\",\"errorMessage\":\"bad\",\"stack\":[\"TypeError: bad\",\" at y\"]}"}]]}"#;
        let server = Server::start([
            ("POST / | queryString", 200, r#"{"queryId":"q-1"}"#),
            ("POST / | maxItems", 200, results),
        ])
        .await;
        let aws = source(&server, logged_in());
        let filters = QueryFilters {
            service: "a".into(),
            ..QueryFilters::default()
        };
        let result = aws
            .query(&filtered(Signal::Errors, filters), RANGE, 60, 50)
            .await
            .unwrap();
        let QueryResult::Errors { groups } = result else {
            panic!()
        };
        assert_eq!(groups.len(), 2);
        assert_eq!((groups[0].kind.as_str(), groups[0].count), ("KeyError", 2));
        assert_eq!(groups[0].first_ms, Some(1_700_000_340_000));
        assert_eq!(groups[0].last_ms, Some(1_700_000_400_000));
        let detail = aws.error(&groups[0].id, RANGE).await.unwrap();
        assert_eq!(detail.message, "user 42");
        assert!(detail.stack.unwrap().contains("at x"));
        let detail = aws.error(&groups[1].id, RANGE).await.unwrap();
        assert_eq!(detail.stack.as_deref(), Some("TypeError: bad\n at y"));
        assert!(server.requests().last().is_some());
        assert!(aws.error("[]", RANGE).await.is_err());
    }

    #[tokio::test]
    async fn reads_the_alarms() {
        let answer = r#"{"MetricAlarms":[{"AlarmName":"High CPU","StateValue":"ALARM","StateReason":"over","ActionsEnabled":false,
            "StateTransitionedTimestamp":1700000000.5,"Namespace":"AWS/EC2","MetricName":"CPU","Dimensions":[{"Name":"InstanceId","Value":"i-1"}]}],
          "CompositeAlarms":[{"AlarmName":"All","AlarmDescription":"d","ActionsEnabled":true}]}"#;
        let server = Server::start([("POST / | StateValue", 200, answer)]).await;
        let result = source(&server, logged_in())
            .query(&query(Signal::Alerts, ""), RANGE, 60, 50)
            .await;
        let QueryResult::Alerts { alerts } = result.unwrap() else {
            panic!()
        };
        assert_eq!(
            (alerts[0].name.as_str(), alerts[0].silenced),
            ("All", false)
        );
        assert_eq!(
            (alerts[1].summary.as_str(), alerts[1].silenced),
            ("over", true)
        );
        assert_eq!(alerts[1].since_ms, Some(1_700_000_000_500));
        assert_eq!(alerts[1].labels["InstanceId"], "i-1");
        assert!(
            alerts[1]
                .url
                .as_ref()
                .unwrap()
                .ends_with("alarm/High%20CPU")
        );
    }

    #[tokio::test]
    async fn lists_and_opens_traces() {
        let id = "1-5759e988-bd862e3fe1be46a994272793";
        let list = format!(
            r#"{{"TraceSummaries":[{{"Id":"{id}","Duration":0.029,"HasFault":true,"EntryPoint":{{"Name":"web"}},
              "Http":{{"HttpMethod":"GET","HttpURL":"https://www.example.com/health?x=1"}}}}]}}"#
        );
        let segment = json!({
            "id": "defdfd9912dc5a56", "name": "web", "start_time": 1461096053.37518, "end_time": 1461096053.4042,
            "http": {"response": {"status": 500}}, "fault": true,
            "subsegments": [{"id": "53995c3f42cd8ad8", "name": "api", "start_time": 1461096053.37769, "end_time": 1461096053.40379}]
        });
        let loose = json!({
            "id": "aa", "name": "late", "type": "subsegment", "parent_id": "53995c3f42cd8ad8", "start_time": 1461096053.38, "in_progress": true
        });
        let traces = json!({"Traces": [{"Id": id, "Segments": [
            {"Id": "aa", "Document": loose.to_string()},
            {"Id": "defdfd9912dc5a56", "Document": segment.to_string()}
        ]}], "UnprocessedTraceIds": []})
        .to_string();
        let server = Server::start([
            ("POST /TraceSummaries", 200, list.as_str()),
            ("POST /Traces", 200, traces.as_str()),
        ])
        .await;
        let aws = source(&server, logged_in());
        let days = TimeRange {
            from_ms: RANGE.from_ms - DAY_MS,
            to_ms: RANGE.to_ms,
        };
        let filters = QueryFilters {
            service: "/aws/lambda/web".into(),
            only_errors: true,
            ..QueryFilters::default()
        };
        let result = aws
            .query(&filtered(Signal::Traces, filters), days, 60, 50)
            .await
            .unwrap();
        let QueryResult::Traces { traces } = result else {
            panic!()
        };
        // One request for each day.
        assert_eq!(traces.len(), 2);
        assert_eq!(
            (traces[0].name.as_str(), traces[0].start_ms),
            ("GET /health", 0x5759_e988 * 1000)
        );
        let body: Value = serde_json::from_str(&server.requests()[0].body).unwrap();
        assert_eq!(body["FilterExpression"], r#"service("web") AND ok = false"#);
        let trace = aws
            .trace("5759e988bd862e3fe1be46a994272793", RANGE)
            .await
            .unwrap();
        assert_eq!((trace.trace_id.as_str(), trace.spans.len()), (id, 3));
        assert!(trace.spans.iter().all(|s| s.service == "web"));
        assert_eq!(
            trace.spans[1].parent_id.as_deref(),
            Some("defdfd9912dc5a56")
        );
        assert_eq!(trace.spans[0].attributes["http.response.status"], "500");
        assert!(aws.trace("nope", RANGE).await.is_err());
    }

    #[tokio::test]
    async fn refusals_have_the_right_code_and_no_token() {
        let cases = [
            (
                r#"{"__type":"com.amazon#AccessDeniedException","message":"no sess-tok"}"#,
                ErrorCode::PermissionDenied,
                1,
            ),
            (
                r#"{"__type":"ThrottlingException","message":"slow down"}"#,
                ErrorCode::RateLimited,
                1,
            ),
            (
                r#"{"__type":"ExpiredTokenException","message":"expired"}"#,
                ErrorCode::AuthFailed,
                2,
            ),
            (
                r#"{"__type":"InvalidSignatureException","message":"canonical sess-tok"}"#,
                ErrorCode::AuthFailed,
                1,
            ),
        ];
        for (answer, code, times) in cases {
            let server = Server::start([("POST /", 400, answer)]).await;
            let cli = logged_in();
            let e = source(&server, cli.clone()).test().await.unwrap_err();
            assert_eq!(e.code, code);
            assert!(!e.message.contains("sess-tok"), "{}", e.message);
            assert_eq!((server.requests().len(), cli.ran().len()), (times, times));
        }
    }

    #[tokio::test]
    async fn no_cli_and_no_login_are_different() {
        let server = Server::start([]).await;
        for code in [ErrorCode::Unsupported, ErrorCode::AuthFailed] {
            let e = source(&server, FakeCli::new(vec![("aws", Err(code))]))
                .test()
                .await
                .unwrap_err();
            assert_eq!(e.code, code);
        }
    }

    #[tokio::test]
    async fn fills_the_pickers_and_the_palette() {
        let metrics = r#"{"Metrics":[
          {"Namespace":"AWS/EC2","MetricName":"CPUUtilization","Dimensions":[{"Name":"InstanceId","Value":"i-1"}]},
          {"Namespace":"AWS/EC2","MetricName":"CPUUtilization","Dimensions":[{"Name":"InstanceId","Value":"i-2"}]},
          {"Namespace":"My App","MetricName":"a(b)","Dimensions":[]}]}"#;
        let groups = r#"{"logGroups":[{"logGroupName":"/aws/lambda/a","arn":"arn:aws:logs:us-east-1:1:log-group:/aws/lambda/a:*"}]}"#;
        let server = Server::start([
            ("POST / | RecentlyActive", 200, metrics),
            ("POST / | \"limit\":50", 200, groups),
        ])
        .await;
        let aws = source(&server, logged_in());
        let ask = async |kind, text: &str| {
            let request = CatalogRequest {
                kind,
                text: text.into(),
                data_source: String::new(),
            };
            let found = aws.catalog(&request).await.unwrap();
            found.into_iter().map(|i| i.id).collect::<Vec<_>>()
        };
        assert_eq!(
            ask(CatalogKind::Accounts, "").await,
            ["default", "org/Read"]
        );
        assert_eq!(ask(CatalogKind::Regions, "paulo").await, ["sa-east-1"]);
        assert_eq!(
            ask(CatalogKind::Metrics, "").await,
            [
                r#"SEARCH('{"My App"} MetricName="a\(b\)"', 'Average')"#,
                r#"SEARCH('{AWS/EC2,InstanceId} MetricName="CPUUtilization"', 'Average')"#,
            ]
        );
        assert!(aws.searches_by_text());
        assert_eq!(
            aws.resources("lambda").await.unwrap()[0].id,
            "/aws/lambda/a"
        );
        assert!(aws.resources("a b").await.unwrap().is_empty());
        let body = server.requests().last().unwrap().body.clone();
        assert!(body.contains(r#""logGroupNamePattern":"lambda""#));
    }
}
