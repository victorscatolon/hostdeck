//! What the three clouds share: the login of their CLIs, one HTTP client per address and small
//! conversions.
use crate::http::{Answer, Auth, Http, HttpOptions};
use crate::{SourceConfig, cli};
use async_trait::async_trait;
use portopus_core::observe::*;
use portopus_core::{Error, ErrorCode, Result, Secret};
use reqwest::header::{HeaderMap, HeaderValue};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use zeroize::Zeroizing;

pub const MAX_SPANS: usize = 2000;
const MAX_ATTRIBUTES: usize = 60;
const MAX_VALUE: usize = 2000;
/// Credentials are renewed this long before they expire.
const MARGIN_MS: u64 = 120_000;

/// Replaced in the tests, which must never touch the real login.
#[async_trait]
pub trait Cli: Send + Sync {
    async fn run(&self, program: &str, args: &[&str]) -> Result<Zeroizing<String>>;
}

pub struct SystemCli;

#[async_trait]
impl Cli for SystemCli {
    async fn run(&self, program: &str, args: &[&str]) -> Result<Zeroizing<String>> {
        cli::run(program, args).await
    }
}

/// Runs the CLI for a credential. `login` is the command that solves a refusal.
pub async fn login(
    cli: &dyn Cli,
    program: &str,
    args: &[&str],
    login: &str,
) -> Result<Zeroizing<String>> {
    cli.run(program, args).await.map_err(|e| match e.code {
        ErrorCode::Unsupported => Error::new(
            e.code,
            format!(
                "the {program} CLI is not installed on this computer: install it and run `{login}`"
            ),
        ),
        ErrorCode::AuthFailed => Error::new(
            e.code,
            format!(
                "the {program} CLI has no valid login: run `{login}` in a terminal ({})",
                e.message
            ),
        ),
        _ => e,
    })
}

/// A value that becomes an argument of a CLI or part of an address. `extra` are the characters
/// allowed besides letters and digits, and never at the start.
pub fn checked<'a>(what: &str, value: &'a str, extra: &str) -> Result<&'a str> {
    let ok = value.len() <= 200
        && value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || extra.contains(c));
    if ok {
        Ok(value)
    } else {
        Err(Error::invalid(format!(
            "the {what} is empty or has characters that are not allowed"
        )))
    }
}

/// Keeps a credential until shortly before it expires. Whoever asks meanwhile waits for the same
/// command.
pub struct Cache<T>(tokio::sync::Mutex<Option<(T, u64)>>);

impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self(tokio::sync::Mutex::new(None))
    }
}

impl<T: Clone + PartialEq> Cache<T> {
    /// `load` also gives the moment of expiry, in milliseconds.
    pub async fn get<Fut>(&self, load: impl FnOnce() -> Fut) -> Result<T>
    where
        Fut: Future<Output = Result<(T, u64)>>,
    {
        let mut slot = self.0.lock().await;
        if let Some((value, expires)) = slot.as_ref()
            && now_ms() + MARGIN_MS < *expires
        {
            return Ok(value.clone());
        }
        *slot = None;
        let loaded = load().await?;
        *slot = Some(loaded.clone());
        Ok(loaded.0)
    }

    /// Forgets a refused credential, unless another request already replaced it.
    pub async fn forget(&self, refused: &T) {
        let mut slot = self.0.lock().await;
        if slot.as_ref().is_some_and(|(value, _)| value == refused) {
            *slot = None;
        }
    }
}

/// One client per address, created when first used.
pub struct Hosts {
    config: SourceConfig,
    /// Replaces every address in the tests.
    base: Option<String>,
    made: Mutex<HashMap<String, Http>>,
}

impl Hosts {
    pub fn new(config: SourceConfig, base: Option<String>) -> Self {
        Self {
            config,
            base,
            made: Mutex::default(),
        }
    }

    /// Without authentication: it goes in the headers of each request, because it changes.
    pub fn get(&self, base: &str) -> Result<Http> {
        let base = self.base.as_deref().unwrap_or(base);
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(http) = made.get(base) {
            return Ok(http.clone());
        }
        let http = Http::new(HttpOptions::from_config(&self.config, base, Auth::None))?;
        made.insert(base.to_owned(), http.clone());
        Ok(http)
    }
}

pub fn sensitive(text: &str) -> Result<HeaderValue> {
    let mut value = HeaderValue::from_str(text)
        .map_err(|_| Error::invalid("the credential has characters that are not allowed"))?;
    value.set_sensitive(true);
    Ok(value)
}

pub fn bearer(token: &Secret) -> Result<HeaderMap> {
    let text = Zeroizing::new(format!("Bearer {}", token.expose()));
    let mut headers = HeaderMap::new();
    headers.insert("authorization", sensitive(&text)?);
    Ok(headers)
}

pub fn json(answer: &Answer) -> Result<Value> {
    serde_json::from_slice(&answer.body)
        .map_err(|_| Error::new(ErrorCode::Network, "the answer of the cloud is not JSON"))
}

/// The answer as JSON, or the reason of the refusal without the token.
pub fn outcome(http: &Http, answer: &Answer, token: &Secret) -> Result<Value> {
    if answer.status.is_success() {
        return json(answer);
    }
    let mut error = http.failure(answer);
    if !token.expose().is_empty() {
        error.message = error.message.replace(token.expose(), "***");
    }
    Err(error)
}

pub fn system_cli() -> Arc<dyn Cli> {
    Arc::new(SystemCli)
}

pub fn now_ms() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

pub fn iso(ms: u64) -> String {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
        .ok()
        .and_then(|t| t.format(&Rfc3339).ok())
        .unwrap_or_default()
}

pub fn parse_ms(text: &str) -> Option<u64> {
    parse_ms_f(text).map(|ms| ms as u64)
}

/// Keeps the fraction of a millisecond.
pub fn parse_ms_f(text: &str) -> Option<f64> {
    let t = OffsetDateTime::parse(text, &Rfc3339).ok()?;
    let micros = t.unix_timestamp_nanos() / 1000;
    (micros >= 0).then_some(micros as f64 / 1000.0)
}

/// Text in double quotes, as KQL and the filters of Google expect.
pub fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// First of the pointers with a text that is not empty.
pub fn pick<'a>(value: &'a Value, pointers: &[&str]) -> Option<&'a str> {
    pointers
        .iter()
        .find_map(|p| value.pointer(p)?.as_str().filter(|s| !s.is_empty()))
}

pub fn items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Integers of 64 bits come as text in the Google APIs.
pub fn count(value: &Value) -> u64 {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .unwrap_or(0)
}

pub fn clip(text: &str) -> String {
    text.chars().take(MAX_VALUE).collect()
}

/// Adds the simple values of an object, with dotted names.
pub fn flatten(out: &mut BTreeMap<String, String>, prefix: &str, value: &Value) {
    if out.len() >= MAX_ATTRIBUTES {
        return;
    }
    match value {
        Value::Null => {}
        Value::Object(map) => {
            for (key, value) in map {
                let name = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(out, &name, value);
            }
        }
        Value::String(text) => {
            out.insert(prefix.to_owned(), clip(text));
        }
        other => {
            out.insert(prefix.to_owned(), clip(&other.to_string()));
        }
    }
}

pub fn level(text: &str) -> Option<LogLevel> {
    Some(match text.to_ascii_lowercase().as_str() {
        "trace" | "verbose" => LogLevel::Trace,
        "debug" => LogLevel::Debug,
        "info" | "information" | "notice" => LogLevel::Info,
        "warn" | "warning" => LogLevel::Warn,
        "error" | "err" => LogLevel::Error,
        "critical" | "fatal" | "panic" | "alert" | "emergency" => LogLevel::Fatal,
        _ => return None,
    })
}

/// Type and message of an exception, from the text with its stack.
pub fn headline(text: &str) -> (String, String) {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    // Python writes the exception after the stack.
    let line = if text.contains("Traceback (most recent call last)") {
        lines.rfind(|l| !l.starts_with(char::is_whitespace))
    } else {
        lines.next()
    };
    let line = line.unwrap_or("").trim();
    match line.split_once(": ") {
        Some((kind, message))
            if !kind.is_empty() && kind.len() <= 120 && !kind.contains(char::is_whitespace) =>
        {
            (kind.to_owned(), clip(message))
        }
        _ => ("Error".to_owned(), clip(line)),
    }
}

/// Spans in order, with a limit; one whose parent did not come becomes a root.
pub fn trace(trace_id: &str, mut spans: Vec<Span>, truncated: bool, url: Option<String>) -> Trace {
    spans.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    let truncated = truncated || spans.len() > MAX_SPANS;
    spans.truncate(MAX_SPANS);
    let ids: std::collections::HashSet<String> = spans.iter().map(|s| s.id.clone()).collect();
    for span in &mut spans {
        span.parent_id = span
            .parent_id
            .take()
            .filter(|p| ids.contains(p) && *p != span.id);
    }
    Trace {
        trace_id: trace_id.to_owned(),
        spans,
        truncated,
        url,
    }
}

pub type Row = Vec<Option<String>>;

/// One series per numeric column and per combination of the other ones.
pub fn pivot(columns: &[String], rows: &[Row], time: usize, numbers: &[usize]) -> Vec<Series> {
    type Key = (BTreeMap<String, String>, usize);
    let mut found: BTreeMap<Key, Vec<(u64, Option<f64>)>> = BTreeMap::new();
    for row in rows {
        let cell = |i: usize| row.get(i).and_then(Option::as_deref);
        let Some(at) = cell(time).and_then(parse_ms) else {
            continue;
        };
        let labels: BTreeMap<String, String> = columns
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != time && !numbers.contains(i))
            .map(|(i, name)| (name.clone(), cell(i).unwrap_or("").to_owned()))
            .collect();
        for &i in numbers {
            let value = cell(i)
                .and_then(|v| v.parse().ok())
                .filter(|v: &f64| v.is_finite());
            found
                .entry((labels.clone(), i))
                .or_default()
                .push((at, value));
        }
    }
    found
        .into_iter()
        .map(|((labels, i), mut points)| {
            points.sort_by_key(|p| p.0);
            let group = labels.values().cloned().collect::<Vec<_>>().join(", ");
            let name = match (group.is_empty(), numbers.len()) {
                (true, _) => columns[i].clone(),
                (false, 1) => group,
                (false, _) => format!("{} {group}", columns[i]),
            };
            Series {
                name,
                labels,
                points,
                ..Series::default()
            }
        })
        .collect()
}

pub fn matches(text: &str, item: &CatalogItem) -> bool {
    let text = text.to_lowercase();
    [&item.id, &item.name, &item.detail]
        .iter()
        .any(|s| s.to_lowercase().contains(&text))
}

#[cfg(test)]
pub mod testing {
    use super::*;

    /// Answers of the CLIs, by the start of the command. Counts the runs.
    pub struct FakeCli {
        answers: Vec<(&'static str, std::result::Result<String, ErrorCode>)>,
        pub ran: Mutex<Vec<String>>,
    }

    impl FakeCli {
        pub fn new(
            answers: Vec<(&'static str, std::result::Result<String, ErrorCode>)>,
        ) -> Arc<Self> {
            Arc::new(Self {
                answers,
                ran: Mutex::default(),
            })
        }
        pub fn ran(&self) -> Vec<String> {
            self.ran.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl Cli for FakeCli {
        async fn run(&self, program: &str, args: &[&str]) -> Result<Zeroizing<String>> {
            let line = format!("{program} {}", args.join(" "));
            self.ran.lock().unwrap().push(line.clone());
            let answer = self
                .answers
                .iter()
                .find(|(start, _)| line.starts_with(start));
            match answer {
                Some((_, Ok(text))) => Ok(Zeroizing::new(text.clone())),
                Some((_, Err(code))) => Err(Error::new(*code, "recorded failure")),
                None => panic!("unexpected command: {line}"),
            }
        }
    }

    pub fn query(signal: Signal, expression: &str) -> ObserveQuery {
        ObserveQuery {
            signal,
            expression: expression.into(),
            ..ObserveQuery::default()
        }
    }

    pub fn filtered(signal: Signal, filters: QueryFilters) -> ObserveQuery {
        ObserveQuery {
            signal,
            filters,
            ..ObserveQuery::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_strict() {
        assert!(checked("profile", "org/Admin-1", "/-").is_ok());
        for bad in [
            "", "--debug", "-p", "a b", "a&calc", "a%PATH%", "a\"b", "/x", "é",
        ] {
            assert!(checked("profile", bad, "/-").is_err(), "{bad}");
        }
    }

    #[test]
    fn quotes_and_times() {
        assert_eq!(quoted("a\"b\\c\nd\0"), r#""a\"b\\c\nd ""#);
        assert_eq!(iso(1_700_000_000_123), "2023-11-14T22:13:20.123Z");
        assert_eq!(
            parse_ms("2023-11-14T22:13:20.123456789Z"),
            Some(1_700_000_000_123)
        );
        assert_eq!(parse_ms("nothing"), None);
    }

    #[test]
    fn finds_the_exception_in_a_stack() {
        let python = "Traceback (most recent call last):\n  File \"a.py\", line 1\nKeyError: 'x'\n";
        assert_eq!(headline(python), ("KeyError".into(), "'x'".into()));
        let js = "TypeError: x is not a function\n    at a.js:1";
        assert_eq!(headline(js).0, "TypeError");
        assert_eq!(
            headline("it broke: badly"),
            ("Error".into(), "it broke: badly".into())
        );
    }

    #[tokio::test]
    async fn an_expired_credential_is_loaded_again() {
        let cache = Cache::default();
        let far = now_ms() + 3_600_000;
        assert_eq!(cache.get(|| async { Ok((1, now_ms())) }).await.unwrap(), 1);
        assert_eq!(cache.get(|| async { Ok((2, far)) }).await.unwrap(), 2);
        assert_eq!(cache.get(|| async { Ok((3, far)) }).await.unwrap(), 2);
        cache.forget(&1).await;
        assert_eq!(cache.get(|| async { Ok((3, far)) }).await.unwrap(), 2);
        cache.forget(&2).await;
        assert_eq!(cache.get(|| async { Ok((3, far)) }).await.unwrap(), 3);
    }
}
