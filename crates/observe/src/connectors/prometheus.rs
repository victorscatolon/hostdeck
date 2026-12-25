//! Prometheus and what speaks its API: Mimir, Thanos, VictoriaMetrics. Also the parsers and the
//! escaping that Loki, Grafana and Google Cloud share with it.
use super::alertmanager::{self, filter_alerts};
use crate::http::{Answer, Auth, Http, HttpOptions};
use crate::source::unsupported;
use crate::{SourceConfig, TelemetrySource};
use async_trait::async_trait;
use hostdeck_core::observe::*;
use hostdeck_core::{Error, ErrorCode, Result};
use reqwest::Method;
use reqwest::header::{HeaderMap, HeaderValue};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The server refuses more than 11,000 points per series.
const MAX_POINTS: u32 = 10_999;
/// Items of a picker; the text narrows them down.
pub(crate) const MAX_CATALOG: usize = 500;

pub struct Prometheus {
    http: Http,
}

impl Prometheus {
    pub fn new(config: SourceConfig) -> Result<Self> {
        Ok(Self {
            http: open(&config)?.with_header("x-scope-orgid", &config.source.options.org_id)?,
        })
    }

    async fn metrics(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        points: u32,
    ) -> Result<QueryResult> {
        let expression = required(&query.expression, "PromQL")?;
        let step = step_secs(range, points);
        // Points at multiples of the step do not move at each refresh.
        let start = (range.from_ms / 1000 / step * step).to_string();
        let (end, step_text) = (seconds(range.to_ms), step.to_string());
        let form = [
            ("query", expression),
            ("start", &start),
            ("end", &end),
            ("step", &step_text),
        ];
        let answer = post_form(&self.http, "api/v1/query_range", &form).await?;
        Ok(QueryResult::Series {
            series: parse_matrix(&answer["data"], step, expression)?,
        })
    }

    async fn alerts(&self, filters: &QueryFilters, limit: u32) -> Result<QueryResult> {
        let answer = get(&self.http, "api/v1/alerts", &[]).await?;
        let url = self.http.base().join("alerts").ok().map(String::from);
        let alerts = answer["data"]["alerts"]
            .as_array()
            .into_iter()
            .flatten()
            // A pending one has not lasted long enough to be an alert.
            .filter(|a| a["state"] == "firing")
            .map(|a| Alert {
                url: url.clone(),
                ..alertmanager::parse_alert(a, "activeAt")
            })
            .collect();
        Ok(QueryResult::Alerts {
            alerts: filter_alerts(alerts, filters, limit),
        })
    }
}

#[async_trait]
impl TelemetrySource for Prometheus {
    async fn test(&self) -> Result<SourceInfo> {
        // Every compatible server evaluates this; not all of them say their version.
        post_form(&self.http, "api/v1/query", &[("query", "vector(1)")]).await?;
        let info = get(&self.http, "api/v1/status/buildinfo", &[])
            .await
            .unwrap_or_default();
        let data = &info["data"];
        let product = data["application"].as_str().unwrap_or("Prometheus");
        Ok(SourceInfo {
            description: match data["version"].as_str().filter(|v| !v.is_empty()) {
                Some(version) => format!("{product} {version}"),
                None => "Prometheus API".into(),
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
            Signal::Metrics => self.metrics(query, range, max_points).await,
            Signal::Alerts => self.alerts(&query.filters, limit).await,
            _ => Err(unsupported()),
        }
    }

    async fn catalog(&self, request: &CatalogRequest) -> Result<Vec<CatalogItem>> {
        match request.kind {
            CatalogKind::Metrics => {
                metric_names(&self.http, "api/v1/label/__name__/values", &request.text).await
            }
            _ => Ok(Vec::new()),
        }
    }
}

/// Client with the usual authentication of the self-hosted tools.
pub(crate) fn open(config: &SourceConfig) -> Result<Http> {
    let auth = Auth::from_source(&config.source.username, config.secret.clone());
    Http::new(HttpOptions::from_config(config, &config.source.url, auth))
}

pub(crate) async fn get(http: &Http, path: &str, query: &[(&str, &str)]) -> Result<Value> {
    let answer = http
        .send(Method::GET, path, query, HeaderMap::new(), Vec::new())
        .await?;
    outcome(http, answer)
}

async fn post_form(http: &Http, path: &str, form: &[(&str, &str)]) -> Result<Value> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form)
        .finish();
    let mut headers = HeaderMap::new();
    headers.insert(
        "content-type",
        HeaderValue::from_static("application/x-www-form-urlencoded"),
    );
    let answer = http
        .send(Method::POST, path, &[], headers, body.into_bytes())
        .await?;
    outcome(http, answer)
}

/// The JSON of the answer, or the message of the server, which may be plain text (Loki, Tempo) or a
/// JSON string (Alertmanager).
pub(crate) fn outcome(http: &Http, mut answer: Answer) -> Result<Value> {
    let value = serde_json::from_slice::<Value>(&answer.body);
    if !answer.status.is_success() {
        let text = match &value {
            Ok(Value::String(text)) => text.clone(),
            Ok(_) => String::new(),
            Err(_) => String::from_utf8_lossy(&answer.body).trim().to_owned(),
        };
        if !text.is_empty() && !text.starts_with('<') {
            answer.body = json!({ "message": text }).to_string().into();
        }
        let mut error = http.failure(&answer);
        // Prometheus gives up on a slow query with a 503.
        if value.is_ok_and(|v| v["errorType"] == "timeout") {
            error.code = ErrorCode::Timeout;
        }
        return Err(error);
    }
    let value = value.map_err(|_| {
        Error::new(
            ErrorCode::Network,
            "the answer is not JSON: check the address of the source",
        )
    })?;
    if value["status"] == "error" {
        let message = value["error"].as_str().unwrap_or("the query failed");
        return Err(Error::invalid(http.redact(message)));
    }
    Ok(value)
}

pub(crate) fn required<'a>(expression: &'a str, language: &str) -> Result<&'a str> {
    match expression.trim() {
        "" => Err(Error::invalid(format!("write a query in {language}"))),
        text => Ok(text),
    }
}

pub(crate) fn step_secs(range: TimeRange, max_points: u32) -> u64 {
    range.step_secs(max_points.min(MAX_POINTS))
}

fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// `data` of a range query: `{"resultType": "matrix", "result": [...]}`. The points the server left
/// out become a gap. `fallback` names a series without labels.
pub(crate) fn parse_matrix(data: &Value, step_secs: u64, fallback: &str) -> Result<Vec<Series>> {
    if data["resultType"].as_str().is_some_and(|t| t != "matrix") {
        return Err(Error::new(
            ErrorCode::Unsupported,
            "the answer has no values over time",
        ));
    }
    let mut series = Vec::new();
    let mut histograms = false;
    for item in data["result"].as_array().into_iter().flatten() {
        let Some(values) = item["values"].as_array() else {
            histograms |= item["histograms"].is_array();
            continue;
        };
        let points = values
            .iter()
            .filter_map(|pair| Some((millis(&pair[0])?, number(&pair[1]))))
            .collect();
        series.push(Series {
            labels: text_map(&item["metric"]),
            points: with_gaps(points, step_secs * 1000),
            ..Series::default()
        });
    }
    if series.is_empty() && histograms {
        return Err(Error::new(
            ErrorCode::Unsupported,
            "native histograms need a function such as histogram_quantile",
        ));
    }
    name_series(&mut series, fallback);
    Ok(series)
}

fn millis(value: &Value) -> Option<u64> {
    let seconds = value.as_f64().or_else(|| value.as_str()?.parse().ok())?;
    Some((seconds * 1000.0).round() as u64)
}

/// `None` for NaN and the infinities, which arrive as text.
fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
}

pub(crate) fn text_map(value: &Value) -> BTreeMap<String, String> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), plain(v)))
        .collect()
}

/// Text without quotes; the rest as JSON.
pub(crate) fn plain(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// Marks with a `None` each place where points at this interval are missing.
pub(crate) fn with_gaps(points: Vec<(u64, Option<f64>)>, step_ms: u64) -> Vec<(u64, Option<f64>)> {
    if step_ms == 0 {
        return points;
    }
    let mut out: Vec<(u64, Option<f64>)> = Vec::with_capacity(points.len());
    for (at, value) in points {
        if let Some((last, _)) = out.last().copied()
            && at.saturating_sub(last) > step_ms + step_ms / 2
        {
            out.push((last + step_ms, None));
        }
        out.push((at, value));
    }
    out
}

/// Names by what tells the series apart: the labels all of them share are left out.
pub(crate) fn name_series(series: &mut [Series], fallback: &str) {
    const METRIC: &str = "__name__";
    let keys: BTreeSet<String> = series
        .iter()
        .flat_map(|s| s.labels.keys().cloned())
        .collect();
    let differs = |key: &str| {
        let first = series.first().and_then(|s| s.labels.get(key));
        series.iter().any(|s| s.labels.get(key) != first)
    };
    let several_metrics = differs(METRIC);
    let telling: Vec<String> = keys
        .into_iter()
        .filter(|k| k != METRIC && (series.len() == 1 || differs(k)))
        .collect();
    let alone = series.len() == 1;
    for item in series {
        let metric = item.labels.get(METRIC);
        let labels = match telling.as_slice() {
            [only] if !alone => item.labels.get(only).cloned().unwrap_or_default(),
            _ => telling
                .iter()
                .filter_map(|k| Some(format!("{k}={}", item.labels.get(k)?)))
                .collect::<Vec<_>>()
                .join(", "),
        };
        item.name = match metric {
            Some(metric) if alone || labels.is_empty() => metric.clone(),
            Some(metric) if several_metrics => format!("{metric} {labels}"),
            _ if labels.is_empty() => fallback.to_owned(),
            _ => labels,
        };
    }
}

/// Text between double quotes for PromQL, LogQL and TraceQL, which follow the strings of Go.
pub(crate) fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Text taken literally inside a regular expression (RE2).
pub(crate) fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if r"\.+*?()|[]{}^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Names of metrics from the endpoint of the values of `__name__`. The id is a query by itself.
pub(crate) async fn metric_names(http: &Http, path: &str, text: &str) -> Result<Vec<CatalogItem>> {
    let text = text.trim();
    let matcher = format!(
        "{{__name__=~{}}}",
        quote(&format!("(?i).*{}.*", literal(text)))
    );
    let limit = MAX_CATALOG.to_string();
    let mut query = vec![("limit", limit.as_str())];
    if !text.is_empty() {
        query.push(("match[]", &matcher));
    }
    let answer = get(http, path, &query).await?;
    let mut items = catalog_items(&answer["data"], text);
    for item in &mut items {
        item.id = metric_query(&item.name);
    }
    Ok(items)
}

/// Texts of a list that have `text`, up to the limit.
pub(crate) fn catalog_items(list: &Value, text: &str) -> Vec<CatalogItem> {
    let text = text.trim().to_lowercase();
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| name.to_lowercase().contains(&text))
        .take(MAX_CATALOG)
        .map(|name| CatalogItem {
            id: name.to_owned(),
            name: name.to_owned(),
            ..CatalogItem::default()
        })
        .collect()
}

fn metric_query(name: &str) -> String {
    let mut chars = name.chars();
    let bare = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '_' | ':'))
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':'))
        // Numbers in PromQL.
        && !["inf", "nan"].contains(&name.to_ascii_lowercase().as_str());
    if bare {
        name.to_owned()
    } else {
        format!("{{__name__={}}}", quote(name))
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

    fn source(server: &Server) -> Prometheus {
        let options = SourceOptions {
            org_id: "team-a".into(),
            ..SourceOptions::default()
        };
        Prometheus::new(server.config(SourceKind::Prometheus, options)).unwrap()
    }

    fn promql(expression: &str) -> ObserveQuery {
        ObserveQuery {
            expression: expression.into(),
            ..ObserveQuery::default()
        }
    }

    fn series(result: QueryResult) -> Vec<Series> {
        match result {
            QueryResult::Series { series } => series,
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn reads_a_matrix_with_gaps() {
        let server = Server::start([(
            "POST /api/v1/query_range",
            200,
            r#"{"status":"success","data":{"resultType":"matrix","result":[
              {"metric":{"__name__":"up","job":"a","zone":"x"},"values":[[1000,"1"],[1010,"NaN"],[1040.5,"2.5"]]},
              {"metric":{"__name__":"up","job":"b","zone":"x"},"values":[[1000,"+Inf"],[1010,"-Inf"]]}]}}"#,
        )])
        .await;
        let result = source(&server).query(&promql(" up "), RANGE, 6, 10).await;
        let all = series(result.unwrap());
        assert_eq!(all[0].name, "a");
        assert_eq!(all[1].name, "b");
        assert_eq!(all[0].labels["zone"], "x");
        assert_eq!(
            all[0].points,
            [
                (1_000_000, Some(1.0)),
                (1_010_000, None),
                (1_020_000, None),
                (1_040_500, Some(2.5))
            ]
        );
        assert_eq!(all[1].points, [(1_000_000, None), (1_010_000, None)]);
        let request = &server.requests()[0];
        assert_eq!(request.body, "query=up&start=1000&end=1060.000&step=10");
        assert_eq!(request.header("x-scope-orgid"), Some("team-a"));
        assert_eq!(request.header("authorization"), Some("Bearer test-token"));
    }

    #[tokio::test]
    async fn shows_the_message_of_the_server() {
        let server = Server::start([
            (
                "POST /api/v1/query_range | bad",
                400,
                r#"{"status":"error","errorType":"bad_data","error":"parse error: near test-token"}"#,
            ),
            (
                "POST /api/v1/query_range | odd",
                200,
                r#"{"status":"error","errorType":"execution","error":"found duplicate series"}"#,
            ),
            (
                "POST /api/v1/query_range | slow",
                503,
                r#"{"status":"error","errorType":"timeout","error":"query timed out"}"#,
            ),
            ("POST /api/v1/query_range | text", 502, "no upstream"),
            ("POST /api/v1/query_range | page", 200, "<html>"),
        ])
        .await;
        let source = source(&server);
        let cases = [
            ("bad", ErrorCode::InvalidInput, "near ***"),
            ("odd", ErrorCode::InvalidInput, "duplicate"),
            ("slow", ErrorCode::Timeout, "timed out"),
            ("text", ErrorCode::Network, "no upstream"),
            ("page", ErrorCode::Network, "not JSON"),
            ("", ErrorCode::InvalidInput, "PromQL"),
        ];
        for (query, code, text) in cases {
            let e = source
                .query(&promql(query), RANGE, 6, 10)
                .await
                .unwrap_err();
            assert_eq!(e.code, code, "{query}");
            assert!(e.message.contains(text), "{}", e.message);
        }
        let logs = ObserveQuery {
            signal: Signal::Logs,
            ..promql("up")
        };
        let e = source.query(&logs, RANGE, 6, 10).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported);
    }

    #[test]
    fn empty_and_histogram_answers() {
        let empty = json!({"resultType": "matrix", "result": []});
        assert!(parse_matrix(&empty, 10, "x").unwrap().is_empty());
        let native = json!({"resultType": "matrix", "result": [{"metric": {}, "histograms": []}]});
        let e = parse_matrix(&native, 10, "x").unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported);
    }

    #[test]
    fn names_say_what_differs() {
        let names = |all: &[&[(&str, &str)]]| {
            let mut series: Vec<Series> = all
                .iter()
                .map(|labels| Series {
                    labels: labels
                        .iter()
                        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                        .collect(),
                    ..Series::default()
                })
                .collect();
            name_series(&mut series, "sum(x)");
            series.into_iter().map(|s| s.name).collect::<Vec<_>>()
        };
        assert_eq!(names(&[&[]]), ["sum(x)"]);
        assert_eq!(names(&[&[("__name__", "up"), ("a", "1")]]), ["up"]);
        assert_eq!(names(&[&[("a", "1"), ("b", "2")]]), ["a=1, b=2"]);
        assert_eq!(
            names(&[&[("a", "1"), ("b", "2")], &[("a", "3")]]),
            ["a=1, b=2", "a=3"]
        );
        assert_eq!(
            names(&[
                &[("__name__", "x"), ("a", "1")],
                &[("__name__", "y"), ("a", "2")]
            ]),
            ["x 1", "y 2"]
        );
    }

    #[tokio::test]
    async fn only_firing_alerts() {
        let server = Server::start([(
            "GET /api/v1/alerts",
            200,
            r#"{"status":"success","data":{"alerts":[
              {"labels":{"alertname":"Down","severity":"page"},"annotations":{"summary":"gone"},
               "state":"firing","activeAt":"2026-01-01T00:00:00.5Z","value":"1"},
              {"labels":{"alertname":"Soon"},"annotations":{},"state":"pending"}]}}"#,
        )])
        .await;
        let query = ObserveQuery {
            signal: Signal::Alerts,
            ..ObserveQuery::default()
        };
        let QueryResult::Alerts { alerts } =
            source(&server).query(&query, RANGE, 6, 10).await.unwrap()
        else {
            panic!("not alerts")
        };
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].severity, Severity::Critical);
        assert_eq!(alerts[0].since_ms, Some(1_767_225_600_500));
        assert_eq!(alerts[0].url, Some(format!("{}/alerts", server.url())));
    }

    #[tokio::test]
    async fn catalog_ids_are_queries_and_the_text_is_escaped() {
        let server = Server::start([(
            "GET /api/v1/label/__name__/values",
            200,
            r#"{"status":"success","data":["a.\"b","A.\"B_total","other"]}"#,
        )])
        .await;
        let request = CatalogRequest {
            kind: CatalogKind::Metrics,
            text: r#"a."b"#.into(),
            data_source: String::new(),
        };
        let items = source(&server).catalog(&request).await.unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, r#"a."b"#);
        assert_eq!(items[0].id, r#"{__name__="a.\"b"}"#);
        let target = server.requests()[0].target.clone();
        let url = url::Url::parse(&format!("http://x{target}")).unwrap();
        let matcher = url.query_pairs().find(|(k, _)| k == "match[]").unwrap().1;
        assert_eq!(matcher, r#"{__name__=~"(?i).*a\\.\"b.*"}"#);
        assert_eq!(metric_query("job:up:sum"), "job:up:sum");
        assert_eq!(metric_query("NaN"), r#"{__name__="NaN"}"#);
        assert_eq!(metric_query("9x"), r#"{__name__="9x"}"#);
    }

    #[tokio::test]
    async fn the_test_needs_only_the_query_api() {
        let ok = r#"{"status":"success","data":{"resultType":"vector","result":[]}}"#;
        let full = Server::start([
            ("POST /api/v1/query", 200, ok),
            (
                "GET /api/v1/status/buildinfo",
                200,
                r#"{"status":"success","data":{"application":"Grafana Mimir","version":"3.0.0"}}"#,
            ),
        ])
        .await;
        let info = source(&full).test().await.unwrap();
        assert_eq!(info.description, "Grafana Mimir 3.0.0");
        let compatible = Server::start([("POST /api/v1/query", 200, ok)]).await;
        let info = source(&compatible).test().await.unwrap();
        assert_eq!(info.description, "Prometheus API");
        let closed = Server::start([("POST /api/v1/query", 401, "Unauthorized")]).await;
        let e = source(&closed).test().await.unwrap_err();
        assert_eq!(e.code, ErrorCode::AuthFailed);
    }
}
