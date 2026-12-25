//! Grafana: forwards the queries to the data sources configured there. A Viewer token is enough.
use super::alertmanager::{filter_alerts, parse_alerts};
use super::loki::{self, Labels, Stamped, nanos};
use super::prometheus::{
    get, literal, metric_names, name_series, open, outcome, plain, quote, required, step_secs,
    text_map, with_gaps,
};
use crate::http::{Http, segment};
use crate::source::unsupported;
use crate::{SourceConfig, TelemetrySource};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hostdeck_core::observe::*;
use hostdeck_core::{Error, ErrorCode, Result};
use reqwest::Method;
use reqwest::header::{HeaderMap, HeaderValue};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// How long the list of data sources is kept.
const FRESH: Duration = Duration::from_secs(60);
const MAX_SPANS: usize = 5000;
/// Around the period, because a trace may start before it.
const TRACE_MARGIN_MS: u64 = 3_600_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Engine {
    Prometheus,
    Loki,
    Tempo,
    Sql,
    Other,
}

#[derive(Debug, Clone)]
struct DataSource {
    uid: String,
    name: String,
    kind: String,
    default: bool,
}

impl DataSource {
    fn engine(&self) -> Engine {
        match self.kind.as_str() {
            "prometheus"
            | "grafana-amazonprometheus-datasource"
            | "grafana-azureprometheus-datasource" => Engine::Prometheus,
            "loki" => Engine::Loki,
            "tempo" => Engine::Tempo,
            "mysql" | "postgres" | "grafana-postgresql-datasource" | "mssql" => Engine::Sql,
            _ => Engine::Other,
        }
    }
}

type Kept = Option<(Instant, Arc<Vec<DataSource>>)>;

pub struct Grafana {
    http: Http,
    sources: Mutex<Kept>,
}

impl Grafana {
    pub fn new(config: SourceConfig) -> Result<Self> {
        Ok(Self {
            http: open(&config)?.with_header("x-grafana-org-id", &config.source.options.org_id)?,
            sources: Mutex::new(None),
        })
    }

    async fn sources(&self) -> Result<Arc<Vec<DataSource>>> {
        let kept = |slot: &Mutex<Kept>| slot.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some((at, sources)) = kept(&self.sources)
            && at.elapsed() < FRESH
        {
            return Ok(sources);
        }
        let sources = match get(&self.http, "api/datasources", &[]).await {
            Ok(list) => parse_sources(list.as_array().into_iter().flatten()),
            // Some versions and roles hide the list, but not what the interface itself needs.
            Err(e) if e.code == ErrorCode::PermissionDenied => {
                let settings = get(&self.http, "api/frontend/settings", &[]).await?;
                parse_sources(
                    settings["datasources"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .map(|(_, v)| v),
                )
            }
            Err(e) => return Err(e),
        };
        let sources = Arc::new(sources);
        *self.sources.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((Instant::now(), sources.clone()));
        Ok(sources)
    }

    /// The one with this uid or, without it, the first that answers this signal.
    async fn source(&self, uid: &str, signal: Signal) -> Result<DataSource> {
        let sources = self.sources().await?;
        if !uid.is_empty() {
            return sources
                .iter()
                .find(|s| s.uid == uid)
                .cloned()
                .ok_or_else(|| Error::not_found("the data source in Grafana"));
        }
        let engine = match signal {
            Signal::Logs => Engine::Loki,
            Signal::Traces => Engine::Tempo,
            _ => Engine::Prometheus,
        };
        let suited = || sources.iter().filter(|s| s.engine() == engine);
        suited()
            .find(|s| s.default)
            .or_else(|| suited().next())
            .cloned()
            .ok_or_else(|| Error::invalid("choose a data source of Grafana"))
    }

    /// Runs the queries, each a model of its data source without `refId`.
    async fn frames(&self, models: Vec<Value>, range: TimeRange) -> Result<Vec<Frame>> {
        let queries: Vec<Value> = models
            .into_iter()
            .enumerate()
            .map(|(at, mut model)| {
                model["refId"] = format!("Q{at}").into();
                model
            })
            .collect();
        let body = json!({
            "from": range.from_ms.to_string(),
            "to": range.to_ms.to_string(),
            "queries": queries,
        });
        let mut headers = HeaderMap::new();
        headers.insert("content-type", HeaderValue::from_static("application/json"));
        let answer = self
            .http
            .send(
                Method::POST,
                "api/ds/query",
                &[],
                headers,
                serde_json::to_vec(&body)?,
            )
            .await?;
        // A query that failed is explained inside, whatever the status is.
        let results = serde_json::from_slice::<Value>(&answer.body)
            .ok()
            .and_then(|mut v| Some(std::mem::take(v.get_mut("results")?.as_object_mut()?)));
        let Some(results) = results else {
            outcome(&self.http, answer)?;
            return Err(Error::new(
                ErrorCode::Network,
                "Grafana answered without results",
            ));
        };
        let mut frames = Vec::new();
        for result in results.values() {
            if let Some(message) = result["error"].as_str().filter(|m| !m.is_empty()) {
                let code = match result["status"].as_u64() {
                    Some(401) => ErrorCode::AuthFailed,
                    Some(403) => ErrorCode::PermissionDenied,
                    Some(429) => ErrorCode::RateLimited,
                    Some(502 | 503) => ErrorCode::Network,
                    Some(408 | 504) => ErrorCode::Timeout,
                    _ => ErrorCode::InvalidInput,
                };
                return Err(Error::new(code, self.http.redact(message)));
            }
            frames.extend(
                result["frames"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(Frame::read),
            );
        }
        Ok(frames)
    }

    async fn metrics(
        &self,
        source: &DataSource,
        query: &ObserveQuery,
        range: TimeRange,
        max_points: u32,
        limit: u32,
    ) -> Result<QueryResult> {
        let step = step_secs(range, max_points);
        let mut fallback = query.expression.trim().to_owned();
        let models = match source.engine() {
            Engine::Prometheus => {
                required(&query.expression, "PromQL")?;
                vec![json!({
                    "expr": fallback, "range": true, "instant": false, "format": "time_series",
                    "interval": format!("{step}s"),
                })]
            }
            Engine::Loki => {
                let expressions = self.logql(source, query, range, step).await?;
                fallback = expressions.first().cloned().unwrap_or_default();
                expressions
                    .into_iter()
                    .map(|e| json!({"expr": e, "queryType": "range", "step": format!("{step}s")}))
                    .collect()
            }
            Engine::Tempo => {
                required(&query.expression, "TraceQL")?;
                vec![json!({"query": fallback, "queryType": "traceql", "step": format!("{step}s")})]
            }
            Engine::Sql => vec![sql_model(&query.expression)?],
            Engine::Other => return Err(unknown(source)),
        };
        let models = complete(models, source, step, max_points);
        if models.is_empty() {
            return Ok(QueryResult::Series { series: Vec::new() });
        }
        let frames = self.frames(models, range).await?;
        let mut series: Vec<Series> = frames.iter().flat_map(Frame::series).collect();
        if series.is_empty() {
            // Rows without a moment, or none at all.
            if source.engine() == Engine::Sql {
                return Ok(table(&frames, limit));
            }
            if source.engine() == Engine::Loki && frames.iter().any(|f| !f.lines().is_empty()) {
                return Err(loki::not_a_metric());
            }
        }
        name_series(&mut series, &fallback);
        Ok(QueryResult::Series { series })
    }

    async fn logs(
        &self,
        source: &DataSource,
        query: &ObserveQuery,
        range: TimeRange,
        max_points: u32,
        limit: u32,
    ) -> Result<QueryResult> {
        let step = step_secs(range, max_points);
        let models = match source.engine() {
            Engine::Loki => self
                .logql(source, query, range, step)
                .await?
                .into_iter()
                .map(|e| {
                    json!({
                        "expr": e, "queryType": "range", "direction": "backward",
                        "maxLines": limit.max(1), "step": format!("{step}s"),
                    })
                })
                .collect(),
            Engine::Sql => vec![sql_model(&query.expression)?],
            Engine::Prometheus | Engine::Tempo => return Err(unsupported()),
            Engine::Other => return Err(unknown(source)),
        };
        let models = complete(models, source, step, max_points);
        if models.is_empty() {
            return Ok(QueryResult::Logs { lines: Vec::new() });
        }
        let frames = self.frames(models, range).await?;
        let lines: Vec<Stamped> = frames.iter().flat_map(Frame::lines).collect();
        if lines.is_empty() && source.engine() == Engine::Sql {
            return Ok(table(&frames, limit));
        }
        if lines.is_empty() {
            let mut series: Vec<Series> = frames.iter().flat_map(Frame::series).collect();
            if !series.is_empty() {
                name_series(&mut series, query.expression.trim());
                return Ok(QueryResult::Series { series });
            }
        }
        Ok(QueryResult::Logs {
            lines: loki::newest(lines, query, limit),
        })
    }

    async fn logql(
        &self,
        source: &DataSource,
        query: &ObserveQuery,
        range: TimeRange,
        step: u64,
    ) -> Result<Vec<String>> {
        let written = query.expression.trim();
        if !written.is_empty() {
            return Ok(vec![written.to_owned()]);
        }
        let labels = get(
            &self.http,
            &format!(
                "api/datasources/uid/{}/resources/labels",
                segment(&source.uid)
            ),
            &[
                ("start", &nanos(range.from_ms)),
                ("end", &nanos(range.to_ms)),
            ],
        )
        .await?;
        loki::expressions(query, &Labels::find(&labels["data"]), step)
    }

    async fn traces(
        &self,
        source: &DataSource,
        query: &ObserveQuery,
        range: TimeRange,
        limit: u32,
    ) -> Result<QueryResult> {
        match source.engine() {
            Engine::Tempo => {}
            Engine::Other => return Err(unknown(source)),
            _ => return Err(unsupported()),
        }
        let filters = &query.filters;
        if query.expression.trim().is_empty() && !filters.trace_id.is_empty() {
            let traces = match self.tempo_trace(source, &filters.trace_id, range).await {
                Ok(trace) => summary(&trace).into_iter().collect(),
                Err(e) if e.code == ErrorCode::NotFound => Vec::new(),
                Err(e) => return Err(e),
            };
            return Ok(QueryResult::Traces { traces });
        }
        let traceql = match query.expression.trim() {
            "" => traceql(filters),
            written => written.to_owned(),
        };
        let answer = get(
            &self.http,
            &proxy(source, "api/search"),
            &[
                ("q", &traceql),
                ("limit", &limit.max(1).to_string()),
                ("start", &(range.from_ms / 1000).to_string()),
                ("end", &range.to_ms.div_ceil(1000).to_string()),
            ],
        )
        .await?;
        let mut traces: Vec<TraceSummary> = answer["traces"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| found_trace(t, filters.only_errors && query.expression.trim().is_empty()))
            .collect();
        traces.sort_by_key(|t| std::cmp::Reverse(t.start_ms));
        traces.truncate(limit as usize);
        Ok(QueryResult::Traces { traces })
    }

    async fn tempo_trace(&self, source: &DataSource, id: &str, range: TimeRange) -> Result<Trace> {
        let id = id.trim();
        if id.is_empty() || id.len() > 32 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(Error::invalid("the trace id must be hexadecimal"));
        }
        let path = proxy(source, &format!("api/traces/{id}"));
        let start = (range.from_ms.saturating_sub(TRACE_MARGIN_MS) / 1000).to_string();
        let end = ((range.to_ms + TRACE_MARGIN_MS) / 1000).to_string();
        let near = [("start", start.as_str()), ("end", end.as_str())];
        let answer = match get(&self.http, &path, &near).await {
            // Searching everything costs more.
            Err(e) if e.code == ErrorCode::NotFound => get(&self.http, &path, &[]).await?,
            other => other?,
        };
        let mut trace = parse_trace(&answer, id);
        if trace.spans.is_empty() {
            return Err(Error::not_found("trace"));
        }
        trace.url = self.explore(source, id, range);
        Ok(trace)
    }

    fn explore(&self, source: &DataSource, id: &str, range: TimeRange) -> Option<String> {
        let model = json!({"type": "tempo", "uid": source.uid});
        let panes = json!({"a": {
            "datasource": source.uid,
            "queries": [{"refId": "A", "datasource": model, "queryType": "traceql", "query": id}],
            "range": {"from": range.from_ms.to_string(), "to": range.to_ms.to_string()},
        }});
        let mut url = self.http.base().join("explore").ok()?;
        url.query_pairs_mut()
            .append_pair("schemaVersion", "1")
            .append_pair("panes", &panes.to_string());
        Some(url.into())
    }

    /// Grafana already includes its own subpath in the addresses, if it knows about it.
    fn page(&self, path: &str) -> Option<String> {
        let base = self.http.base();
        let path = if path.starts_with(base.path()) {
            path
        } else {
            path.trim_start_matches('/')
        };
        let url = base.join(path).ok()?;
        (url.origin() == base.origin()).then(|| url.into())
    }

    async fn alerts(&self, filters: &QueryFilters, limit: u32) -> Result<QueryResult> {
        let answer = get(&self.http, "api/alertmanager/grafana/api/v2/alerts", &[]).await?;
        let mut alerts = parse_alerts(&answer);
        for alert in &mut alerts {
            // The address of the answer is the one Grafana believes to have.
            if let Some(rule) = alert.labels.get("__alert_rule_uid__") {
                alert.url = self.page(&format!("/alerting/grafana/{}/view", segment(rule)));
            }
            alert.labels.retain(|name, _| !name.starts_with("__"));
        }
        Ok(QueryResult::Alerts {
            alerts: filter_alerts(alerts, filters, limit),
        })
    }
}

#[async_trait]
impl TelemetrySource for Grafana {
    async fn test(&self) -> Result<SourceInfo> {
        // `api/health` answers without a token, so it does not prove anything.
        let organization = get(&self.http, "api/org", &[]).await?;
        let health = get(&self.http, "api/health", &[]).await.unwrap_or_default();
        let version = health["version"].as_str().unwrap_or_default();
        let name = organization["name"].as_str().unwrap_or_default();
        let product = format!("Grafana {version}").trim_end().to_owned();
        Ok(SourceInfo {
            description: match name {
                "" => product,
                name => format!("{product} · {name}"),
            },
        })
    }

    async fn query(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        max_points: u32,
        limit: u32,
    ) -> Result<QueryResult> {
        match query.signal {
            Signal::Alerts => return self.alerts(&query.filters, limit).await,
            Signal::Errors => return Err(unsupported()),
            _ => {}
        }
        let source = self.source(&query.data_source, query.signal).await?;
        match query.signal {
            Signal::Logs => self.logs(&source, query, range, max_points, limit).await,
            Signal::Traces => self.traces(&source, query, range, limit).await,
            _ => self.metrics(&source, query, range, max_points, limit).await,
        }
    }

    async fn catalog(&self, request: &CatalogRequest) -> Result<Vec<CatalogItem>> {
        match request.kind {
            CatalogKind::DataSources => {
                let text = request.text.trim().to_lowercase();
                let sources = self.sources().await?;
                Ok(sources
                    .iter()
                    .filter(|s| s.name.to_lowercase().contains(&text) || s.kind.contains(&text))
                    .map(|s| CatalogItem {
                        id: s.uid.clone(),
                        name: s.name.clone(),
                        detail: s.kind.clone(),
                        signal: None,
                    })
                    .collect())
            }
            CatalogKind::Metrics => {
                let source = self.source(&request.data_source, Signal::Metrics).await?;
                if source.engine() != Engine::Prometheus {
                    return Ok(Vec::new());
                }
                let path = format!(
                    "api/datasources/uid/{}/resources/api/v1/label/__name__/values",
                    segment(&source.uid)
                );
                metric_names(&self.http, &path, &request.text).await
            }
            _ => Ok(Vec::new()),
        }
    }

    async fn resources(&self, _text: &str) -> Result<Vec<Resource>> {
        let query = [("type", "dash-db"), ("limit", "5000")];
        let answer = get(&self.http, "api/search", &query).await?;
        Ok(answer
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| {
                Some(Resource {
                    id: d["uid"].as_str()?.to_owned(),
                    name: d["title"].as_str()?.to_owned(),
                    kind: ResourceKind::Dashboard,
                    detail: d["folderTitle"].as_str().unwrap_or_default().to_owned(),
                    environment: String::new(),
                    url: d["url"].as_str().and_then(|path| self.page(path)),
                })
            })
            .collect())
    }

    async fn trace(&self, trace_id: &str, range: TimeRange) -> Result<Trace> {
        let sources = self.sources().await?;
        let mut last = Error::new(
            ErrorCode::Unsupported,
            "Grafana has no Tempo data source to open traces",
        );
        // The default one first; the id does not say which one has it.
        let mut tempos: Vec<_> = sources
            .iter()
            .filter(|s| s.engine() == Engine::Tempo)
            .collect();
        tempos.sort_by_key(|s| !s.default);
        let mut failed = None;
        for source in tempos {
            match self.tempo_trace(source, trace_id, range).await {
                Ok(trace) => return Ok(trace),
                Err(e) if e.code == ErrorCode::NotFound => last = e,
                // One that is down must not hide the trace of another, nor pass for "not found".
                Err(e) => failed = failed.or(Some(e)),
            }
        }
        Err(failed.unwrap_or(last))
    }
}

fn parse_sources<'a>(list: impl Iterator<Item = &'a Value>) -> Vec<DataSource> {
    let mut sources: Vec<DataSource> = list
        // The built-in ones, such as "-- Mixed --", only make sense inside Grafana.
        .filter(|s| s["meta"]["builtIn"] != true)
        .filter_map(|s| {
            Some(DataSource {
                uid: s["uid"].as_str().filter(|uid| !uid.is_empty())?.to_owned(),
                name: s["name"].as_str()?.to_owned(),
                kind: s["type"].as_str()?.to_owned(),
                default: s["isDefault"] == true,
            })
        })
        .collect();
    sources.sort_by_key(|s| s.name.to_lowercase());
    sources
}

fn unknown(source: &DataSource) -> Error {
    Error::new(
        ErrorCode::Unsupported,
        format!("data sources of the type {} are not supported", source.kind),
    )
}

fn proxy(source: &DataSource, path: &str) -> String {
    format!("api/datasources/proxy/uid/{}/{path}", segment(&source.uid))
}

/// What every model has.
fn complete(models: Vec<Value>, source: &DataSource, step: u64, points: u32) -> Vec<Value> {
    models
        .into_iter()
        .map(|mut model| {
            model["datasource"] = json!({"uid": source.uid, "type": source.kind});
            model["intervalMs"] = (step * 1000).into();
            model["maxDataPoints"] = points.max(1).into();
            model
        })
        .collect()
}

/// As a table: the `time_series` format refuses rows without a moment, and the frame says enough.
fn sql_model(expression: &str) -> Result<Value> {
    let sql = required(expression, "SQL")?;
    if !only_reads(sql) {
        return Err(Error::new(
            ErrorCode::ReadOnly,
            "only a single query that reads can be sent",
        ));
    }
    Ok(json!({"rawSql": sql, "rawQuery": true, "format": "table"}))
}

/// Stops a statement that writes by mistake. The real limit is the account Grafana uses.
fn only_reads(sql: &str) -> bool {
    // Whether `\'` closes a text depends on the database, so both readings have to pass.
    [false, true].iter().all(|escapes| {
        let code = code_only(sql, *escapes);
        let code = code.trim().trim_end_matches(';');
        let words: Vec<String> = code
            .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
            .filter(|w| !w.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        let starts = [
            "select", "with", "show", "explain", "describe", "desc", "table", "values",
        ];
        let writes = [
            "insert", "update", "delete", "merge", "into", "drop", "alter", "create", "truncate",
            "grant", "revoke", "call", "exec", "execute", "copy", "lock", "set",
        ];
        words.first().is_some_and(|w| starts.contains(&w.as_str()))
            && !words.iter().any(|w| writes.contains(&w.as_str()))
            && !code.contains(';')
    })
}

/// The statement without texts, quoted names and comments. MySQL and
/// MariaDB run what is inside `/*! */` and `/*M! */`.
fn code_only(sql: &str, escapes: bool) -> String {
    let mut out = String::new();
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' | '`' => {
                while let Some(inside) = chars.next() {
                    if inside == '\\' && escapes && c != '`' {
                        chars.next();
                    } else if inside == c {
                        break;
                    }
                }
                out.push(' ');
            }
            '-' if chars.peek() == Some(&'-') => {
                for inside in chars.by_ref() {
                    if inside == '\n' {
                        break;
                    }
                }
                out.push(' ');
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                if matches!(chars.peek(), Some('!' | 'M')) {
                    // Refused as if it wrote: the content is not looked at.
                    out.push_str(" into ");
                }
                let mut last = ' ';
                for inside in chars.by_ref() {
                    if last == '*' && inside == '/' {
                        break;
                    }
                    last = inside;
                }
                out.push(' ');
            }
            c => out.push(c),
        }
    }
    out
}

fn traceql(filters: &QueryFilters) -> String {
    let mut conditions = Vec::new();
    if !filters.service.is_empty() {
        conditions.push(format!(
            "resource.service.name = {}",
            quote(&filters.service)
        ));
    }
    if !filters.environment.is_empty() {
        let value = quote(&filters.environment);
        conditions.push(format!(
            "(resource.deployment.environment.name = {value} || resource.deployment.environment = {value})"
        ));
    }
    if !filters.text.is_empty() {
        let pattern = quote(&format!("(?i).*{}.*", literal(&filters.text)));
        conditions.push(format!("name =~ {pattern}"));
    }
    if filters.only_errors {
        conditions.push("status = error".into());
    }
    format!("{{ {} }}", conditions.join(" && "))
}

fn integer(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn found_trace(trace: &Value, errors: bool) -> TraceSummary {
    let text = |key: &str| trace[key].as_str().unwrap_or_default().to_owned();
    // Old versions do not count the spans.
    let stats = trace["serviceStats"].as_object();
    let total = |key: &str| stats.map(|s| s.values().filter_map(|v| integer(&v[key])).sum::<u64>());
    TraceSummary {
        trace_id: text("traceID"),
        name: text("rootTraceName"),
        service: Some(text("rootServiceName")).filter(|s| !s.is_empty()),
        start_ms: integer(&trace["startTimeUnixNano"]).unwrap_or_default() / 1_000_000,
        duration_ms: trace["durationMs"].as_f64().unwrap_or_default(),
        error: errors || total("errorCount").is_some_and(|n| n > 0),
        spans: total("spanCount").and_then(|n| u32::try_from(n).ok()),
    }
}

/// OTLP in JSON, as Tempo writes it: `batches` in v1, `trace.resourceSpans` in v2.
pub(crate) fn parse_trace(answer: &Value, trace_id: &str) -> Trace {
    let root = answer.get("trace").unwrap_or(answer);
    let batches = ["batches", "resourceSpans"]
        .iter()
        .find_map(|key| root[*key].as_array());
    let mut spans = Vec::new();
    for batch in batches.into_iter().flatten() {
        let resource = attributes(&batch["resource"]["attributes"]);
        let service = resource.get("service.name").cloned().unwrap_or_default();
        let scopes = ["scopeSpans", "instrumentationLibrarySpans"]
            .iter()
            .find_map(|key| batch[*key].as_array());
        for scope in scopes.into_iter().flatten() {
            for span in scope["spans"].as_array().into_iter().flatten() {
                spans.push(parse_span(span, &service, &resource));
            }
        }
    }
    spans.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    let truncated = spans.len() > MAX_SPANS;
    spans.truncate(MAX_SPANS);
    Trace {
        trace_id: trace_id.to_owned(),
        spans,
        truncated,
        url: None,
    }
}

fn parse_span(span: &Value, service: &str, resource: &BTreeMap<String, String>) -> Span {
    let start = integer(&span["startTimeUnixNano"]).unwrap_or_default();
    let end = integer(&span["endTimeUnixNano"]).unwrap_or_default();
    let status = &span["status"];
    let mut all = resource.clone();
    all.extend(attributes(&span["attributes"]));
    if let Some(message) = status["message"].as_str().filter(|m| !m.is_empty()) {
        all.insert("status.message".into(), message.to_owned());
    }
    for event in span["events"].as_array().into_iter().flatten() {
        if event["name"] == "exception" {
            all.extend(attributes(&event["attributes"]));
        }
    }
    Span {
        id: hexadecimal(&span["spanId"]).unwrap_or_default(),
        parent_id: hexadecimal(&span["parentSpanId"]),
        name: span["name"].as_str().unwrap_or_default().to_owned(),
        service: service.to_owned(),
        start_ms: start as f64 / 1e6,
        duration_ms: end.saturating_sub(start) as f64 / 1e6,
        error: status["code"] == 2 || status["code"] == "STATUS_CODE_ERROR",
        attributes: all,
    }
}

/// Tempo writes the ids in base64; OTLP says hexadecimal. The 8 bytes of a span tell them apart.
fn hexadecimal(id: &Value) -> Option<String> {
    let id = id.as_str().filter(|id| !id.is_empty())?;
    if id.len() == 16 && id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(id.to_ascii_lowercase());
    }
    let bytes = STANDARD.decode(id).ok()?;
    // No parent, in some libraries.
    bytes
        .iter()
        .any(|b| *b != 0)
        .then(|| bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn attributes(list: &Value) -> BTreeMap<String, String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            // {"stringValue": "x"}, {"intValue": "5"}...
            let value = a["value"].as_object()?.values().next()?;
            Some((a["key"].as_str()?.to_owned(), plain(value)))
        })
        .collect()
}

fn summary(trace: &Trace) -> Option<TraceSummary> {
    let root = trace
        .spans
        .iter()
        .find(|s| s.parent_id.is_none())
        .or_else(|| trace.spans.first())?;
    let start = trace.spans.first()?.start_ms;
    let end = trace
        .spans
        .iter()
        .map(|s| s.start_ms + s.duration_ms)
        .fold(start, f64::max);
    Some(TraceSummary {
        trace_id: trace.trace_id.clone(),
        name: root.name.clone(),
        service: Some(root.service.clone()).filter(|s| !s.is_empty()),
        start_ms: start as u64,
        duration_ms: end - start,
        error: trace.spans.iter().any(|s| s.error),
        spans: u32::try_from(trace.spans.len()).ok(),
    })
}

type Points = Vec<(u64, Option<f64>)>;

struct Field {
    name: String,
    kind: String,
    labels: BTreeMap<String, String>,
    /// Interval of the points in milliseconds, 0 if it does not say.
    interval: u64,
    values: Vec<Value>,
}

/// A data frame: columns with a name and a type.
struct Frame {
    fields: Vec<Field>,
}

impl Frame {
    fn read(frame: &Value) -> Self {
        let columns = &frame["data"]["values"];
        let fields = frame["schema"]["fields"].as_array().into_iter().flatten();
        Self {
            fields: fields
                .enumerate()
                .map(|(at, field)| Field {
                    name: field["name"].as_str().unwrap_or_default().to_owned(),
                    kind: field["type"].as_str().unwrap_or_default().to_owned(),
                    labels: text_map(&field["labels"]),
                    interval: field["config"]["interval"].as_f64().unwrap_or(0.0) as u64,
                    values: columns[at].as_array().cloned().unwrap_or_default(),
                })
                .collect(),
        }
    }

    fn of(&self, kind: &'static str) -> impl Iterator<Item = &Field> {
        self.fields.iter().filter(move |f| f.kind == kind)
    }

    /// One series per column of numbers and per combination of the columns of text. NaN and the
    /// infinities already come as `null`.
    fn series(&self) -> Vec<Series> {
        let Some(time) = self.of("time").next() else {
            return Vec::new();
        };
        let texts: Vec<&Field> = self.of("string").collect();
        let mut all = Vec::new();
        for field in self.of("number") {
            let mut groups: BTreeMap<Vec<Option<&str>>, Points> = BTreeMap::new();
            for (row, at) in time.values.iter().enumerate() {
                let Some(at) = at.as_f64().filter(|at| *at >= 0.0) else {
                    continue;
                };
                let key = texts
                    .iter()
                    .map(|t| t.values.get(row).and_then(Value::as_str))
                    .collect();
                let value = field.values.get(row).and_then(Value::as_f64);
                groups.entry(key).or_default().push((at as u64, value));
            }
            for (key, mut points) in groups {
                points.sort_by_key(|(at, _)| *at);
                let mut labels = field.labels.clone();
                labels.extend(
                    texts
                        .iter()
                        .zip(key)
                        .filter_map(|(t, value)| Some((t.name.clone(), value?.to_owned()))),
                );
                if !field.name.is_empty() && !field.name.eq_ignore_ascii_case("value") {
                    labels
                        .entry("__name__".into())
                        .or_insert_with(|| field.name.clone());
                }
                all.push(Series {
                    labels,
                    points: with_gaps(points, time.interval.max(field.interval)),
                    ..Series::default()
                });
            }
        }
        all
    }

    fn lines(&self) -> Vec<Stamped> {
        let named = |names: &[&str]| {
            self.of("string")
                .find(|f| names.contains(&f.name.to_ascii_lowercase().as_str()))
        };
        let Some(time) = self.of("time").next() else {
            return Vec::new();
        };
        let Some(body) =
            named(&["line", "body", "message", "msg", "log"]).or_else(|| self.of("string").next())
        else {
            return Vec::new();
        };
        let exact = named(&["tsns"]);
        let labels = self
            .of("other")
            .find(|f| matches!(f.name.as_str(), "labels" | "attributes"));
        // Internal columns of the Loki data source.
        let extra: Vec<&Field> = self
            .of("string")
            .filter(|f| !std::ptr::eq(*f, body) && !matches!(f.name.as_str(), "tsNs" | "id"))
            .collect();
        let at = |field: &Field, row: usize| field.values.get(row).cloned().unwrap_or_default();
        (0..time.values.len())
            .filter_map(|row| {
                let nanos = exact
                    .and_then(|f| integer(&at(f, row)))
                    .or_else(|| Some((at(time, row).as_f64()? as u64).saturating_mul(1_000_000)))?;
                let mut all = labels.map(|f| text_map(&at(f, row))).unwrap_or_default();
                all.extend(
                    extra
                        .iter()
                        .filter_map(|f| Some((f.name.clone(), at(f, row).as_str()?.to_owned()))),
                );
                Some(loki::log_line(nanos, at(body, row).as_str()?, all))
            })
            .collect()
    }
}

fn table(frames: &[Frame], limit: u32) -> QueryResult {
    // A SQL query is a single frame.
    let fields = frames
        .iter()
        .map(|f| f.fields.as_slice())
        .find(|f| !f.is_empty())
        .unwrap_or_default();
    let total = fields.iter().map(|f| f.values.len()).max().unwrap_or(0);
    let shown = total.min(limit as usize);
    QueryResult::Table {
        columns: fields.iter().map(|f| f.name.clone()).collect(),
        rows: (0..shown)
            .map(|row| {
                fields
                    .iter()
                    .map(|f| cell(f.values.get(row)?, f.kind == "time"))
                    .collect()
            })
            .collect(),
        truncated: total > shown,
    }
}

fn cell(value: &Value, time: bool) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Number(ms) if time => {
            let nanos = i128::from(ms.as_i64()?) * 1_000_000;
            let at = OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()?;
            at.format(&Rfc3339).ok()
        }
        other => Some(plain(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Server;

    const RANGE: TimeRange = TimeRange {
        from_ms: 1_000_000,
        to_ms: 1_060_000,
    };
    const SOURCES: &str = r#"[
      {"uid":"lk","name":"Logs","type":"loki"},
      {"uid":"p2","name":"Another","type":"prometheus"},
      {"uid":"pr","name":"Main","type":"prometheus","isDefault":true},
      {"uid":"tp","name":"Traces","type":"tempo"},
      {"uid":"my","name":"Shop","type":"mysql"},
      {"uid":"es","name":"Search","type":"elasticsearch"}]"#;
    const LIST: (&str, u16, &str) = ("GET /api/datasources", 200, SOURCES);

    fn source(server: &Server) -> Grafana {
        let options = SourceOptions {
            org_id: "3".into(),
            ..SourceOptions::default()
        };
        Grafana::new(server.config(SourceKind::Grafana, options)).unwrap()
    }

    fn ask(signal: Signal, data_source: &str, expression: &str) -> ObserveQuery {
        ObserveQuery {
            signal,
            data_source: data_source.into(),
            expression: expression.into(),
            ..ObserveQuery::default()
        }
    }

    fn sent(server: &Server) -> Value {
        let last = server.requests().pop().unwrap();
        serde_json::from_str(&last.body).unwrap()
    }

    #[tokio::test]
    async fn prometheus_frames_become_series() {
        let server = Server::start([
            (
                "POST /api/ds/query",
                200,
                r#"{"results":{"Q0":{"status":200,"frames":[
                  {"schema":{"fields":[{"name":"Time","type":"time","config":{"interval":10000}},
                    {"name":"Value","type":"number","labels":{"job":"a"}}]},
                   "data":{"values":[[1000000,1010000,1040000],[1,null,3]],"entities":[null,{"NaN":[1]}]}},
                  {"schema":{"fields":[{"name":"Time","type":"time"},
                    {"name":"Value","type":"number","labels":{"job":"b"}}]},
                   "data":{"values":[[1000000],[2.5]]}}]}}}"#,
            ),
            LIST,
        ])
        .await;
        let source = source(&server);
        let query = ask(Signal::Metrics, "", "up");
        let result = source.query(&query, RANGE, 6, 10).await.unwrap();
        let QueryResult::Series { series } = result else {
            panic!("not series")
        };
        assert_eq!(
            (series[0].name.as_str(), series[1].name.as_str()),
            ("a", "b")
        );
        assert_eq!(
            series[0].points,
            [
                (1_000_000, Some(1.0)),
                (1_010_000, None),
                (1_020_000, None),
                (1_040_000, Some(3.0))
            ]
        );
        let body = sent(&server);
        let model = &body["queries"][0];
        assert_eq!(body["from"], "1000000");
        assert_eq!(model["datasource"]["uid"], "pr");
        assert_eq!(
            (&model["expr"], &model["intervalMs"]),
            (&json!("up"), &json!(10000))
        );
        let requests = server.requests();
        assert_eq!(requests[0].header("x-grafana-org-id"), Some("3"));
        source.query(&query, RANGE, 6, 10).await.unwrap();
        // The list of data sources is kept.
        assert_eq!(server.requests().len(), 3);
    }

    #[tokio::test]
    async fn errors_of_a_query_and_of_grafana() {
        let server = Server::start([
            LIST,
            (
                "POST /api/ds/query | bad{",
                400,
                r#"{"results":{"Q0":{"error":"parse error for test-token","status":400,"frames":[]}}}"#,
            ),
            ("POST /api/ds/query | denied", 403, r#"{"message":"no access"}"#),
            ("POST /api/ds/query", 200, r#"{"results":{"Q0":{"frames":[{"schema":{"fields":[]},"data":{"values":[]}}]}}}"#),
        ])
        .await;
        let source = source(&server);
        let run = |uid: &'static str, text: &'static str| {
            let query = ask(Signal::Metrics, uid, text);
            let source = &source;
            async move { source.query(&query, RANGE, 6, 10).await }
        };
        let e = run("pr", "bad{").await.unwrap_err();
        assert_eq!(
            (e.code, e.message.as_str()),
            (ErrorCode::InvalidInput, "parse error for ***")
        );
        let e = run("pr", "denied").await.unwrap_err();
        assert_eq!(e.code, ErrorCode::PermissionDenied);
        assert!(e.message.contains("no access"));
        let empty = run("pr", "none").await.unwrap();
        assert_eq!(empty, QueryResult::Series { series: Vec::new() });
        let e = run("es", "x").await.unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported);
        assert!(e.message.contains("elasticsearch"));
        assert_eq!(
            run("gone", "x").await.unwrap_err().code,
            ErrorCode::NotFound
        );
        assert_eq!(
            run("my", "DROP TABLE x").await.unwrap_err().code,
            ErrorCode::ReadOnly
        );
    }

    #[tokio::test]
    async fn sql_is_a_table_or_series() {
        let server = Server::start([
            LIST,
            (
                "POST /api/ds/query | total",
                200,
                r#"{"results":{"Q0":{"frames":[{"schema":{"fields":[
                  {"name":"at","type":"time"},{"name":"shop","type":"string"},{"name":"total","type":"number"}]},
                 "data":{"values":[[2000,1000,1000],["a","a","b"],[2,1,5]]}}]}}}"#,
            ),
            (
                "POST /api/ds/query",
                200,
                r#"{"results":{"Q0":{"frames":[{"schema":{"fields":[
                  {"name":"id","type":"number"},{"name":"ok","type":"boolean"},{"name":"note","type":"string"}]},
                 "data":{"values":[[12345678901234567,2],[true,false],[null,"x"]]}}]}}}"#,
            ),
        ])
        .await;
        let source = source(&server);
        let query = ask(Signal::Metrics, "my", "SELECT at, shop, total FROM t");
        let QueryResult::Series { series } = source.query(&query, RANGE, 6, 1).await.unwrap()
        else {
            panic!("not series")
        };
        assert_eq!(series[0].name, "a");
        assert_eq!(series[0].points, [(1000, Some(1.0)), (2000, Some(2.0))]);
        assert_eq!(sent(&server)["queries"][0]["format"], "table");
        let query = ask(Signal::Metrics, "my", "SELECT id, ok, note FROM t");
        let result = source.query(&query, RANGE, 6, 1).await.unwrap();
        assert_eq!(
            result,
            QueryResult::Table {
                columns: vec!["id".into(), "ok".into(), "note".into()],
                rows: vec![vec![
                    Some("12345678901234567".into()),
                    Some("true".into()),
                    None
                ]],
                truncated: true,
            }
        );
        let time = cell(&json!(1000), true);
        assert_eq!(time.as_deref(), Some("1970-01-01T00:00:01Z"));
    }

    #[test]
    fn sql_that_writes_is_refused() {
        for ok in [
            "SELECT 'delete; it''s' AS \"update\" FROM t WHERE $__timeFilter(at);",
            "with x as (select 1) select * from x -- drop",
            "show tables",
        ] {
            assert!(only_reads(ok), "{ok}");
        }
        for bad in [
            "",
            "DELETE FROM t",
            "select 1; drop table t",
            "with x as (delete from t returning *) select * from x",
            "select * into y from x",
            r"select '\'; drop table t; --'",
            r"select 'a\'; drop table t; -- '",
            "select 1 /*! into outfile 'x' */",
            "select 1 /*M!100000 x */",
        ] {
            assert!(!only_reads(bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn loki_lines_from_filters() {
        let server = Server::start([
            (
                "GET /api/datasources/uid/lk/resources/labels",
                200,
                r#"{"status":"success","data":["service_name"]}"#,
            ),
            LIST,
            (
                "POST /api/ds/query",
                200,
                r#"{"results":{"Q0":{"frames":[{"schema":{"fields":[
                  {"name":"labels","type":"other"},{"name":"Time","type":"time"},{"name":"Line","type":"string"},
                  {"name":"tsNs","type":"string"},{"name":"id","type":"string"}]},
                 "data":{"values":[[{"service_name":"api","trace_id":"t1","detected_level":"error"},{}],
                  [1000,2000],["boom","later"],["1000000001","2000000001"],["a","b"]]}}]}}}"#,
            ),
        ])
        .await;
        let query = ObserveQuery {
            filters: QueryFilters {
                service: "a\"b".into(),
                ..QueryFilters::default()
            },
            ..ask(Signal::Logs, "", "")
        };
        let result = source(&server).query(&query, RANGE, 6, 10).await.unwrap();
        let QueryResult::Logs { lines } = result else {
            panic!("not logs")
        };
        assert_eq!(lines[0].message, "later");
        assert_eq!(lines[1].level, Some(LogLevel::Error));
        assert_eq!(lines[1].trace_id.as_deref(), Some("t1"));
        assert!(!lines[1].attributes.contains_key("tsNs"));
        assert_eq!(
            sent(&server)["queries"][0]["expr"],
            r#"{service_name="a\"b"}"#
        );
    }

    #[tokio::test]
    async fn searches_and_opens_traces() {
        let server = Server::start([
            (
                "GET /api/datasources/proxy/uid/tp/api/search",
                200,
                r#"{"traces":[{"traceID":"ab","rootServiceName":"api","rootTraceName":"GET /x",
                  "startTimeUnixNano":"1000000000","durationMs":12,
                  "serviceStats":{"api":{"spanCount":2,"errorCount":1},"db":{"spanCount":1}}}]}"#,
            ),
            (
                "GET /api/datasources/proxy/uid/tp/api/traces/ab",
                200,
                r#"{"batches":[{"resource":{"attributes":[{"key":"service.name","value":{"stringValue":"api"}}]},
                  "scopeSpans":[{"spans":[
                   {"spanId":"7uGbfsPBsXU=","parentSpanId":"7uGbfsPBsXQ=","name":"db","startTimeUnixNano":"1001500000",
                    "endTimeUnixNano":"1002000000","status":{"code":"STATUS_CODE_ERROR","message":"boom"},
                    "attributes":[{"key":"n","value":{"intValue":"5"}}]},
                   {"spanId":"eee19b7ec3c1b174","name":"GET /x","startTimeUnixNano":"1000000000",
                    "endTimeUnixNano":"1003000000","status":{}}]}]}]}"#,
            ),
            // The other routes start with the same path.
            LIST,
        ])
        .await;
        let source = source(&server);
        let mut query = ObserveQuery {
            filters: QueryFilters {
                service: "a\"} || {".into(),
                text: "x.y".into(),
                only_errors: true,
                ..QueryFilters::default()
            },
            ..ask(Signal::Traces, "", "")
        };
        let result = source.query(&query, RANGE, 6, 10).await.unwrap();
        let QueryResult::Traces { traces } = result else {
            panic!("not traces")
        };
        assert_eq!(
            (traces[0].spans, traces[0].error, traces[0].start_ms),
            (Some(3), true, 1000)
        );
        let target = server.requests().pop().unwrap().target;
        let url = url::Url::parse(&format!("http://x{target}")).unwrap();
        assert_eq!(
            url.query_pairs().next().unwrap().1,
            r#"{ resource.service.name = "a\"} || {" && name =~ "(?i).*x\\.y.*" && status = error }"#
        );

        let trace = source.trace("ab", RANGE).await.unwrap();
        assert_eq!(trace.spans[0].id, "eee19b7ec3c1b174");
        let child = &trace.spans[1];
        assert_eq!(child.parent_id.as_deref(), Some("eee19b7ec3c1b174"));
        assert_eq!((child.start_ms, child.duration_ms), (1001.5, 0.5));
        assert!(child.error);
        assert_eq!(child.attributes["status.message"], "boom");
        assert!(trace.url.unwrap().contains("/explore?schemaVersion=1"));

        query.filters.trace_id = "ab".into();
        let result = source.query(&query, RANGE, 6, 10).await.unwrap();
        let QueryResult::Traces { traces } = result else {
            panic!("not traces")
        };
        assert_eq!((traces[0].duration_ms, traces[0].spans), (3.0, Some(2)));
        let gone = source.trace("cd", RANGE).await.unwrap_err();
        assert_eq!(gone.code, ErrorCode::NotFound);
        let e = source.trace("../../admin", RANGE).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidInput);
    }

    #[tokio::test]
    async fn a_trace_source_that_fails_does_not_hide_the_others() {
        const TEMPOS: &str = r#"[{"uid":"t1","name":"A","type":"tempo","isDefault":true},
          {"uid":"t2","name":"B","type":"tempo"}]"#;
        let server = Server::start([
            ("GET /api/datasources/proxy/uid/t1/", 500, "{}"),
            (
                "GET /api/datasources/proxy/uid/t2/api/traces/ab",
                200,
                r#"{"batches":[{"scopeSpans":[{"spans":[{"spanId":"eee19b7ec3c1b174","name":"GET /x",
                  "startTimeUnixNano":"1000000000","endTimeUnixNano":"1003000000"}]}]}]}"#,
            ),
            ("GET /api/datasources/proxy/uid/t2/", 404, "{}"),
            ("GET /api/datasources", 200, TEMPOS),
        ])
        .await;
        let source = source(&server);
        let trace = source.trace("ab", RANGE).await.unwrap();
        assert_eq!(trace.spans.len(), 1);
        // It may be in the one that failed, so this is not "not found".
        let e = source.trace("cd", RANGE).await.unwrap_err();
        assert_ne!(e.code, ErrorCode::NotFound);
    }

    #[tokio::test]
    async fn catalog_dashboards_and_alerts() {
        let server = Server::start([
            (
                "GET /api/datasources/uid/pr/resources/api/v1/label/__name__/values",
                200,
                r#"{"status":"success","data":["up"]}"#,
            ),
            ("GET /api/datasources", 403, r#"{"message":"denied"}"#),
            (
                "GET /api/frontend/settings",
                200,
                r#"{"datasources":{"-- Grafana --":{"uid":"grafana","name":"-- Grafana --","type":"datasource","meta":{"builtIn":true}},
                  "Main":{"uid":"pr","name":"Main","type":"prometheus","isDefault":true}}}"#,
            ),
            (
                "GET /api/search?type=dash-db",
                200,
                r#"[{"uid":"d1","title":"Shop","url":"/d/d1/shop","folderTitle":"Team"}]"#,
            ),
            (
                "GET /api/alertmanager/grafana/api/v2/alerts",
                200,
                r#"[{"labels":{"alertname":"Down","__alert_rule_uid__":"r1"},"status":{"state":"active"},
                  "generatorURL":"http://localhost:3000/x"}]"#,
            ),
            ("GET /api/org", 200, r#"{"name":"Main Org."}"#),
            ("GET /api/health", 200, r#"{"version":"13.4.1"}"#),
        ])
        .await;
        let source = source(&server);
        let list = |kind| CatalogRequest {
            kind,
            text: String::new(),
            data_source: String::new(),
        };
        let items = source
            .catalog(&list(CatalogKind::DataSources))
            .await
            .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(
            (items[0].id.as_str(), items[0].detail.as_str()),
            ("pr", "prometheus")
        );
        let metrics = source.catalog(&list(CatalogKind::Metrics)).await.unwrap();
        assert_eq!(metrics[0].id, "up");
        let dashboards = source.resources("").await.unwrap();
        assert_eq!(
            dashboards[0].url,
            Some(format!("{}/d/d1/shop", server.url()))
        );
        assert_eq!(dashboards[0].detail, "Team");
        let result = source
            .query(&ask(Signal::Alerts, "", ""), RANGE, 6, 10)
            .await
            .unwrap();
        let QueryResult::Alerts { alerts } = result else {
            panic!("not alerts")
        };
        let page = format!("{}/alerting/grafana/r1/view", server.url());
        assert_eq!(alerts[0].url.as_deref(), Some(page.as_str()));
        assert_eq!(alerts[0].labels.len(), 1);
        let info = source.test().await.unwrap();
        assert_eq!(info.description, "Grafana 13.4.1 · Main Org.");
    }

    #[test]
    fn pages_respect_a_subpath() {
        let options =
            crate::http::HttpOptions::new("https://x.example/grafana", crate::http::Auth::None);
        let grafana = Grafana {
            http: Http::new(options).unwrap(),
            sources: Mutex::new(None),
        };
        let page = Some("https://x.example/grafana/d/1".to_owned());
        assert_eq!(grafana.page("/grafana/d/1"), page);
        assert_eq!(grafana.page("/d/1"), page);
        assert_eq!(grafana.page("https://evil.example/d"), None);
    }
}
