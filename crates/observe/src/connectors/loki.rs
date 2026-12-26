//! Loki. What builds the queries and reads the lines also serves the Loki sources of Grafana.
use super::prometheus::{
    catalog_items, get, literal, open, parse_matrix, quote, step_secs, text_map,
};
use crate::http::Http;
use crate::source::unsupported;
use crate::{SourceConfig, TelemetrySource};
use async_trait::async_trait;
use futures::future::try_join_all;
use portopus_core::observe::*;
use portopus_core::{Error, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

/// `max_entries_limit_per_query` of a server that was not configured.
const MAX_LINES: u32 = 5000;
const DAY_MS: u64 = 86_400_000;

/// In order of preference: Loki 3 fills in the first by itself.
const SERVICE: [&str; 4] = ["service_name", "service", "app", "job"];
const ENVIRONMENT: [&str; 4] = [
    "deployment_environment_name",
    "deployment_environment",
    "environment",
    "env",
];
const LEVEL: [&str; 6] = [
    "detected_level",
    "level",
    "severity",
    "severity_text",
    "lvl",
    "loglevel",
];
const TRACE: [&str; 5] = ["trace_id", "traceID", "traceId", "traceid", "trace.id"];

pub struct Loki {
    http: Http,
}

impl Loki {
    pub fn new(config: SourceConfig) -> Result<Self> {
        Ok(Self {
            http: open(&config)?.with_header("x-scope-orgid", &config.source.options.org_id)?,
        })
    }

    async fn labels(&self, range: TimeRange) -> Result<Labels> {
        let answer = get(
            &self.http,
            "loki/api/v1/labels",
            &[
                ("start", &nanos(range.from_ms)),
                ("end", &nanos(range.to_ms)),
            ],
        )
        .await?;
        Ok(Labels::find(&answer["data"]))
    }

    async fn run(
        &self,
        expression: &str,
        range: TimeRange,
        step: u64,
        limit: u32,
    ) -> Result<Value> {
        let mut answer = get(
            &self.http,
            "loki/api/v1/query_range",
            &[
                ("query", expression),
                ("start", &nanos(range.from_ms)),
                ("end", &nanos(range.to_ms)),
                ("step", &step.to_string()),
                ("limit", &limit.clamp(1, MAX_LINES).to_string()),
                ("direction", "backward"),
            ],
        )
        .await?;
        Ok(answer["data"].take())
    }
}

#[async_trait]
impl TelemetrySource for Loki {
    async fn test(&self) -> Result<SourceInfo> {
        self.labels(last_day()).await?;
        let info = get(&self.http, "loki/api/v1/status/buildinfo", &[])
            .await
            .unwrap_or_default();
        let version = info["version"].as_str().unwrap_or_default();
        Ok(SourceInfo {
            description: format!("Loki {version}").trim_end().to_owned(),
        })
    }

    async fn query(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        max_points: u32,
        limit: u32,
    ) -> Result<QueryResult> {
        let step = step_secs(range, max_points);
        let expressions = match (query.signal, query.expression.trim()) {
            (Signal::Metrics | Signal::Logs, "") => {
                expressions(query, &self.labels(range).await?, step)?
            }
            (Signal::Metrics | Signal::Logs, written) => vec![written.to_owned()],
            _ => return Err(unsupported()),
        };
        let runs = expressions.iter().map(|e| self.run(e, range, step, limit));
        let answers = try_join_all(runs).await?;
        if let Some(matrix) = answers.iter().find(|a| a["resultType"] == "matrix") {
            let fallback = expressions.first().map_or("", String::as_str);
            return Ok(QueryResult::Series {
                series: parse_matrix(matrix, step, fallback)?,
            });
        }
        if query.signal == Signal::Metrics && !answers.is_empty() {
            return Err(not_a_metric());
        }
        if query.signal == Signal::Metrics {
            return Ok(QueryResult::Series { series: Vec::new() });
        }
        let lines = answers.iter().flat_map(parse_streams).collect();
        Ok(QueryResult::Logs {
            lines: newest(lines, query, limit),
        })
    }

    async fn catalog(&self, request: &CatalogRequest) -> Result<Vec<CatalogItem>> {
        let wanted: fn(Labels) -> Option<String> = match request.kind {
            CatalogKind::Services => |labels| labels.service,
            CatalogKind::Environments => |labels| labels.environment,
            _ => return Ok(Vec::new()),
        };
        let range = last_day();
        let Some(label) = wanted(self.labels(range).await?) else {
            return Ok(Vec::new());
        };
        let answer = get(
            &self.http,
            &format!("loki/api/v1/label/{label}/values"),
            &[
                ("start", &nanos(range.from_ms)),
                ("end", &nanos(range.to_ms)),
            ],
        )
        .await?;
        Ok(catalog_items(&answer["data"], &request.text))
    }
}

pub(crate) fn not_a_metric() -> Error {
    Error::invalid("the query returns lines: use a metric query, such as count_over_time")
}

pub(crate) fn nanos(ms: u64) -> String {
    format!("{ms}000000")
}

fn last_day() -> TimeRange {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    TimeRange {
        from_ms: now.saturating_sub(DAY_MS),
        to_ms: now,
    }
}

/// Which labels of the streams have a known meaning.
#[derive(Debug, Default)]
pub(crate) struct Labels {
    service: Option<String>,
    environment: Option<String>,
    /// Any label, because a query needs at least one.
    any: Option<String>,
}

impl Labels {
    pub(crate) fn find(names: &Value) -> Self {
        let names: Vec<&str> = names
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let first = |wanted: &[&str]| {
            wanted
                .iter()
                .find(|w| names.contains(w))
                .map(|w| (*w).to_owned())
        };
        Self {
            service: first(&SERVICE),
            environment: first(&ENVIRONMENT),
            any: names
                .iter()
                .find(|n| !n.starts_with("__"))
                .map(|n| (*n).to_owned()),
        }
    }
}

/// LogQL of a query without an expression. Several queries add up, because a condition on the line
/// and another on a label cannot be alternatives in a single one. Empty when there are no streams.
pub(crate) fn expressions(query: &ObserveQuery, labels: &Labels, step: u64) -> Result<Vec<String>> {
    let filters = &query.filters;
    let mut selector = Vec::new();
    let mut stages = String::new();
    if !filters.service.is_empty() {
        let Some(label) = &labels.service else {
            return if labels.any.is_none() {
                Ok(Vec::new())
            } else {
                Err(Error::invalid(
                    "no label of the logs names the service: write the query",
                ))
            };
        };
        selector.push(format!("{label}={}", quote(&filters.service)));
    }
    if !filters.environment.is_empty() {
        let value = quote(&filters.environment);
        match &labels.environment {
            Some(label) => selector.push(format!("{label}={value}")),
            // It may still be in the structured metadata.
            None => stages = format!(" | {}", either(&ENVIRONMENT, "=", &value)),
        }
    }
    if selector.is_empty() {
        let Some(label) = labels.service.as_ref().or(labels.any.as_ref()) else {
            return Ok(Vec::new());
        };
        selector.push(format!("{label}=~\".+\""));
    }
    let mut base = format!("{{{}}}", selector.join(", "));
    if !filters.text.is_empty() {
        let pattern = format!("(?i){}", literal(&filters.text));
        base.push_str(&format!(" |~ {}", quote(&pattern)));
    }
    let trace = quote(&filters.trace_id);
    let mut all = if !filters.trace_id.is_empty() {
        // `only_errors` is applied to the lines: there are few in a trace.
        vec![
            format!("{base} | {}{stages}", either(&TRACE[..4], "=", &trace)),
            format!("{base} |= {trace}{stages}"),
        ]
    } else if filters.only_errors {
        let words = quote("(?i)(error|err|severe|fatal|critical|crit|panic|alert|emerg|emergency)");
        let line = quote(
            r#"\b(ERROR|ERR|SEVERE|FATAL|CRITICAL|PANIC)\b|(?i)(level|lvl|severity)"?\s*[=:]\s*"?(err|severe|fatal|crit|panic|alert|emerg|50|60)"#,
        );
        vec![
            format!("{base} | {}{stages}", either(&LEVEL[..4], "=~", &words)),
            format!("{base} |~ {line}{stages}"),
        ]
    } else {
        vec![format!("{base}{stages}")]
    };
    if query.signal == Signal::Metrics {
        // Counts cannot be added without repeating lines, so only what is labelled counts.
        all.truncate(1);
        for expression in &mut all {
            *expression =
                format!("sum by (detected_level) (count_over_time({expression} [{step}s]))");
        }
    }
    Ok(all)
}

fn either(labels: &[&str], operator: &str, value: &str) -> String {
    labels
        .iter()
        .map(|label| format!("{label}{operator}{value}"))
        .collect::<Vec<_>>()
        .join(" or ")
}

/// Line with its moment in nanoseconds.
pub(crate) type Stamped = (u64, LogLine);

fn parse_streams(data: &Value) -> Vec<Stamped> {
    let mut lines = Vec::new();
    for stream in data["result"].as_array().into_iter().flatten() {
        // The structured metadata comes among the labels of the stream.
        let labels = text_map(&stream["stream"]);
        for entry in stream["values"].as_array().into_iter().flatten() {
            let (Some(at), Some(text)) = (
                entry[0].as_str().and_then(|t| t.parse().ok()),
                entry[1].as_str(),
            ) else {
                continue;
            };
            lines.push(log_line(at, text, labels.clone()));
        }
    }
    lines
}

pub(crate) fn log_line(at_ns: u64, text: &str, labels: BTreeMap<String, String>) -> Stamped {
    let fields = Some(text.trim_start())
        .filter(|t| t.starts_with('{'))
        .and_then(|t| serde_json::from_str::<Value>(t).ok());
    let labelled = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| labels.get(*key))
            .filter(|v| !v.is_empty())
            .cloned()
    };
    let field = |keys: &[&str]| {
        let fields = fields.as_ref()?;
        keys.iter().find_map(|key| match &fields[*key] {
            Value::String(text) if !text.is_empty() => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
    };
    let level = LEVEL
        .iter()
        .filter_map(|key| labels.get(*key))
        .find_map(|text| level_named(text))
        .or_else(|| level_named(&field(&LEVEL)?))
        .or_else(|| level_written(text));
    let line = LogLine {
        at_ms: at_ns / 1_000_000,
        level,
        message: text.to_owned(),
        service: labelled(&SERVICE).filter(|name| name != "unknown_service"),
        trace_id: labelled(&TRACE)
            .or_else(|| field(&TRACE))
            .or_else(|| trace_written(text)),
        attributes: labels,
    };
    (at_ns, line)
}

fn level_named(text: &str) -> Option<LogLevel> {
    Some(match text.trim().to_ascii_lowercase().as_str() {
        "trace" | "trc" | "10" => LogLevel::Trace,
        "debug" | "dbg" | "20" => LogLevel::Debug,
        "info" | "inf" | "information" | "notice" | "30" => LogLevel::Info,
        "warn" | "wrn" | "warning" | "40" => LogLevel::Warn,
        "error" | "err" | "severe" | "50" => LogLevel::Error,
        "fatal" | "critical" | "crit" | "panic" | "alert" | "emerg" | "emergency" | "60" => {
            LogLevel::Fatal
        }
        _ => return None,
    })
}

/// Level at the start of the line: in capitals, or after `level=`. A word in the middle of a
/// sentence does not count.
fn level_written(text: &str) -> Option<LogLevel> {
    let start: String = text.chars().take(160).collect();
    let mut named = false;
    for word in start.split(|c: char| !c.is_ascii_alphanumeric()) {
        if word.is_empty() {
            continue;
        }
        let capitals = word.len() > 2 && word.chars().all(|c| c.is_ascii_uppercase());
        if (named || capitals)
            && let Some(level) = level_named(word)
        {
            return Some(level);
        }
        named = ["level", "lvl", "severity"].contains(&word.to_ascii_lowercase().as_str());
    }
    None
}

/// `trace_id=...` in a line of text.
fn trace_written(text: &str) -> Option<String> {
    let words =
        || text.split(|c: char| c.is_whitespace() || matches!(c, ',' | '[' | ']' | '(' | ')'));
    words()
        .filter_map(|word| word.split_once('='))
        .find(|(key, _)| TRACE.contains(key))
        .map(|(_, id)| id.trim_matches('"'))
        .filter(|id| id.len() >= 8 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'))
        .map(str::to_owned)
}

/// Lines of one or more queries, without repeating, from the most recent.
pub(crate) fn newest(mut lines: Vec<Stamped>, query: &ObserveQuery, limit: u32) -> Vec<LogLine> {
    if query.filters.only_errors && query.expression.trim().is_empty() {
        lines.retain(|(_, line)| line.level.is_some_and(|l| l >= LogLevel::Error));
    }
    lines.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let mut seen = HashSet::new();
    lines.retain(|(at, line)| {
        let labels: Vec<_> = line.attributes.clone().into_iter().collect();
        seen.insert((*at, line.message.clone(), labels))
    });
    lines.truncate(limit as usize);
    lines.into_iter().map(|(_, line)| line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Request, Server};
    use portopus_core::ErrorCode;

    const RANGE: TimeRange = TimeRange {
        from_ms: 1_000_000,
        to_ms: 1_060_000,
    };
    const LABELS: &str = r#"{"status":"success","data":["app","env","filename"]}"#;
    const NOTHING: &str = r#"{"status":"success","data":{"resultType":"streams","result":[]}}"#;

    fn source(server: &Server) -> Loki {
        Loki::new(server.config(SourceKind::Loki, SourceOptions::default())).unwrap()
    }

    fn logs(expression: &str, filters: QueryFilters) -> ObserveQuery {
        ObserveQuery {
            signal: Signal::Logs,
            expression: expression.into(),
            filters,
            ..ObserveQuery::default()
        }
    }

    fn parameter(request: &Request, name: &str) -> String {
        let url = url::Url::parse(&format!("http://x{}", request.target)).unwrap();
        let found = url.query_pairs().find(|(k, _)| k == name);
        found.map(|(_, v)| v.into_owned()).unwrap_or_default()
    }

    #[tokio::test]
    async fn lines_come_newest_first_with_level_and_trace() {
        let server = Server::start([(
            "GET /loki/api/v1/query_range",
            200,
            r#"{"status":"success","data":{"resultType":"streams","result":[
              {"stream":{"app":"api","detected_level":"warn","trace_id":"abc"},"values":[["1000000002","slow"]]},
              {"stream":{"service_name":"web","detected_level":"unknown"},"values":[
                ["3000000000","{\"level\":50,\"traceId\":\"def\"}"],
                ["1000000001","no error here"],
                ["1000000003","2026-01-01 ERROR trace_id=0123456789abcdef boom"]]}]}}"#,
        )])
        .await;
        let query = logs("{app=\"api\"}", QueryFilters::default());
        let result = source(&server).query(&query, RANGE, 6, 3).await.unwrap();
        let QueryResult::Logs { lines } = result else {
            panic!("not logs")
        };
        let seen: Vec<_> = lines
            .iter()
            .map(|l| {
                (
                    l.at_ms,
                    l.level,
                    l.trace_id.as_deref(),
                    l.service.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (3000, Some(LogLevel::Error), Some("def"), Some("web")),
                (
                    1000,
                    Some(LogLevel::Error),
                    Some("0123456789abcdef"),
                    Some("web")
                ),
                (1000, Some(LogLevel::Warn), Some("abc"), Some("api")),
            ]
        );
        let request = &server.requests()[0];
        assert_eq!(parameter(request, "start"), "1000000000000");
        assert_eq!(parameter(request, "direction"), "backward");
        assert_eq!(level_written("no error here"), None);
        assert_eq!(level_written("t=1 level=warn x"), Some(LogLevel::Warn));
    }

    #[tokio::test]
    async fn filters_cannot_break_out_of_the_query() {
        let server = Server::start([
            ("GET /loki/api/v1/labels", 200, LABELS),
            ("GET /loki/api/v1/query_range", 200, NOTHING),
        ])
        .await;
        let filters = QueryFilters {
            service: r#"a"} or {x="\"#.into(),
            environment: "prod".into(),
            text: "50% (\"x\")\n`".into(),
            ..QueryFilters::default()
        };
        let result = source(&server)
            .query(&logs("", filters), RANGE, 6, 10)
            .await;
        assert_eq!(result.unwrap(), QueryResult::Logs { lines: Vec::new() });
        assert_eq!(
            parameter(&server.requests()[1], "query"),
            r#"{app="a\"} or {x=\"\\", env="prod"} |~ "(?i)50% \\(\"x\"\\)\u000a`""#
        );
    }

    #[test]
    fn builds_from_the_labels_there_are() {
        let build = |labels: Value, signal, filters: QueryFilters| {
            let query = ObserveQuery {
                signal,
                filters,
                ..ObserveQuery::default()
            };
            expressions(&query, &Labels::find(&labels), 30)
        };
        let json = serde_json::json!(["filename", "job"]);
        let none = QueryFilters::default();
        assert_eq!(
            build(json.clone(), Signal::Logs, none.clone()).unwrap(),
            [r#"{job=~".+"}"#]
        );
        assert_eq!(
            build(json.clone(), Signal::Metrics, none.clone()).unwrap(),
            [r#"sum by (detected_level) (count_over_time({job=~".+"} [30s]))"#]
        );
        assert!(build(Value::Null, Signal::Logs, none).unwrap().is_empty());
        let trace = QueryFilters {
            trace_id: "ab\"c".into(),
            environment: "prod".into(),
            ..QueryFilters::default()
        };
        let both = build(json, Signal::Logs, trace).unwrap();
        assert!(both[0].contains(r#"| trace_id="ab\"c" or "#), "{}", both[0]);
        assert!(
            both[1].starts_with(r#"{job=~".+"} |= "ab\"c" | "#),
            "{}",
            both[1]
        );
        assert!(both[1].ends_with(r#" or env="prod""#), "{}", both[1]);
        let service = QueryFilters {
            service: "api".into(),
            ..QueryFilters::default()
        };
        let e = build(serde_json::json!(["pod"]), Signal::Logs, service).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidInput);
    }

    #[tokio::test]
    async fn only_errors_joins_labelled_and_written_levels() {
        let server = Server::start([
            ("GET /loki/api/v1/labels", 200, LABELS),
            (
                "GET /loki/api/v1/query_range",
                200,
                r#"{"status":"success","data":{"resultType":"streams","result":[
                  {"stream":{"app":"api"},"values":[["2","ERROR a"],["1","level=info msg=\"FATAL\""]]}]}}"#,
            ),
        ])
        .await;
        let filters = QueryFilters {
            only_errors: true,
            ..QueryFilters::default()
        };
        let result = source(&server)
            .query(&logs("", filters), RANGE, 6, 10)
            .await;
        let QueryResult::Logs { lines } = result.unwrap() else {
            panic!("not logs")
        };
        // Both queries bring the same line.
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].message, "ERROR a");
        assert_eq!(server.requests().len(), 3);
    }

    #[tokio::test]
    async fn metric_queries_and_errors() {
        let server = Server::start([
            (
                "GET /loki/api/v1/query_range?query=rate",
                200,
                r#"{"status":"success","data":{"resultType":"matrix","result":[
                  {"metric":{"app":"api"},"values":[[1000,"3"]]}]}}"#,
            ),
            (
                "GET /loki/api/v1/query_range?query=bad",
                400,
                "parse error at line 1, col 4",
            ),
            ("GET /loki/api/v1/query_range", 200, NOTHING),
        ])
        .await;
        let source = source(&server);
        let metric = |expression: &str| ObserveQuery {
            signal: Signal::Metrics,
            ..logs(expression, QueryFilters::default())
        };
        let result = source.query(&metric("rate"), RANGE, 6, 10).await.unwrap();
        let QueryResult::Series { series } = result else {
            panic!("not series")
        };
        assert_eq!(series[0].points, [(1_000_000, Some(3.0))]);
        let e = source
            .query(&metric("bad"), RANGE, 6, 10)
            .await
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidInput);
        assert!(e.message.contains("line 1, col 4"), "{}", e.message);
        let e = source
            .query(&metric("{a=\"b\"}"), RANGE, 6, 10)
            .await
            .unwrap_err();
        assert!(e.message.contains("count_over_time"), "{}", e.message);
    }

    #[tokio::test]
    async fn services_come_from_the_label_found() {
        let server = Server::start([
            ("GET /loki/api/v1/labels", 200, LABELS),
            (
                "GET /loki/api/v1/label/app/values",
                200,
                r#"{"status":"success","data":["api","web"]}"#,
            ),
            (
                "GET /loki/api/v1/status/buildinfo",
                200,
                r#"{"version":"3.6.24"}"#,
            ),
        ])
        .await;
        let source = source(&server);
        let request = CatalogRequest {
            kind: CatalogKind::Services,
            text: "AP".into(),
            data_source: String::new(),
        };
        let items = source.catalog(&request).await.unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "api");
        assert_eq!(source.test().await.unwrap().description, "Loki 3.6.24");
    }
}
