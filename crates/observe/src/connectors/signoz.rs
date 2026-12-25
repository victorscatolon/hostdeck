//! SigNoz, cloud or self-hosted, through the v5 query API (0.92 or newer).
use crate::http::{Auth, Http, HttpOptions, segment};
use crate::{SourceConfig, TelemetrySource};
use async_trait::async_trait;
use hostdeck_core::observe::*;
use hostdeck_core::{Error, ErrorCode, Result};
use reqwest::Method;
use reqwest::header::{HeaderMap, HeaderValue};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{SystemTime, UNIX_EPOCH};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// The API refuses more.
const MAX_ROWS: u32 = 10_000;
const MAX_SPANS: u32 = 5000;
/// Groups read when part of the filter is applied here.
const ERRORS_READ: u32 = 1000;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// Around the period on screen, for a trace that started before it.
const TRACE_MARGIN_MS: u64 = 60 * 60 * 1000;
/// Spans in which a request enters a service; the same ones SigNoz counts.
const ENTRY: &str = "(isRoot = true OR isEntryPoint = true)";
const ENVIRONMENT_KEYS: [&str; 2] = ["deployment.environment", "deployment.environment.name"];
const PRESETS: [(&str, &str); 3] = [
    ("latency", "Latency"),
    ("throughput", "Throughput"),
    ("errorRate", "Error rate"),
];

pub struct Signoz {
    http: Http,
}

impl Signoz {
    pub fn new(config: SourceConfig) -> Result<Self> {
        let auth = match &config.secret {
            Some(key) if !key.expose().trim().is_empty() => {
                Auth::Header("signoz-api-key", key.clone())
            }
            _ => Auth::None,
        };
        let http = Http::new(HttpOptions::from_config(
            &config,
            config.source.url.clone(),
            auth,
        ))?;
        Ok(Self { http })
    }

    /// Results of one query named A.
    async fn run(&self, kind: &str, request: &str, spec: Value, range: TimeRange) -> Result<Value> {
        let mut spec = spec;
        spec["name"] = json!("A");
        let body = json!({
            "schemaVersion": "v1",
            "start": range.from_ms,
            "end": range.to_ms,
            "requestType": request,
            "compositeQuery": { "queries": [{ "type": kind, "spec": spec }] },
        });
        let mut headers = HeaderMap::new();
        headers.insert("content-type", HeaderValue::from_static("application/json"));
        let answer = self
            .http
            .send(
                Method::POST,
                "api/v5/query_range",
                &[],
                headers,
                serde_json::to_vec(&body)?,
            )
            .await?;
        let parsed: Option<Value> = serde_json::from_slice(&answer.body).ok();
        let status = answer.status.as_u16();
        // An older version answers with its own page to a path it does not know.
        if matches!(status, 404 | 405) && parsed.as_ref().is_none_or(|v| v["error"].is_null())
            || answer.status.is_success() && parsed.is_none()
        {
            return Err(too_old());
        }
        if !answer.status.is_success() {
            let mut error = self.http.failure(&answer);
            // What is wrong with the query comes apart from the summary.
            let details: Vec<&str> = parsed
                .iter()
                .flat_map(|v| list(&v["error"]["errors"]))
                .filter_map(|e| e["message"].as_str())
                .collect();
            if !details.is_empty() {
                error.message =
                    self.http
                        .redact(&format!("{}: {}", error.message, details.join("; ")));
            }
            return Err(error);
        }
        let result = parsed
            .as_ref()
            .and_then(|v| v.pointer("/data/data/results"))
            .ok_or_else(unexpected)?;
        // `null` when nothing was found.
        Ok(result.get(0).cloned().unwrap_or_default())
    }

    async fn rows(&self, spec: Value, range: TimeRange) -> Result<Vec<Row>> {
        let result = self.run("builder_query", "raw", spec, range).await?;
        Ok(list(&result["rows"]).iter().map(Row::new).collect())
    }

    /// `GET` of the other endpoints, whose answer comes in `data`.
    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        let answer = self.http.get(path, query).await?;
        answer.get("data").cloned().ok_or_else(unexpected)
    }

    /// Resource attributes in use for the environment: naming one that does not exist is an error
    /// in some versions.
    async fn environment_keys(&self, signal: &str) -> Result<Vec<&'static str>> {
        let query = [("signal", signal), ("searchText", "deployment.environment")];
        let data = self.get("api/v1/fields/keys", &query).await?;
        Ok(ENVIRONMENT_KEYS
            .into_iter()
            .filter(|key| !data["keys"][*key].is_null())
            .collect())
    }

    /// Service and environment in the language of the filters. `None` when nothing can match.
    async fn scope(&self, filters: &QueryFilters, signal: &str) -> Result<Option<Vec<String>>> {
        let mut conditions = Vec::new();
        if let Some(service) = filled(&filters.service) {
            conditions.push(format!("service.name = {}", quote(service)));
        }
        if let Some(environment) = filled(&filters.environment) {
            let keys = self.environment_keys(signal).await?;
            if keys.is_empty() {
                return Ok(None);
            }
            let options: Vec<String> = keys
                .iter()
                .map(|key| format!("{key} = {}", quote(environment)))
                .collect();
            conditions.push(format!("({})", options.join(" OR ")));
        }
        Ok(Some(conditions))
    }

    async fn metrics(
        &self,
        promql: &str,
        range: TimeRange,
        max_points: u32,
    ) -> Result<QueryResult> {
        let spec = json!({ "query": promql, "step": range.step_secs(max_points) });
        let result = self.run("promql", "time_series", spec, range).await?;
        let found = list(&result["aggregations"])
            .iter()
            .flat_map(|bucket| list(&bucket["series"]))
            .map(|series| {
                let mut labels: BTreeMap<String, String> = list(&series["labels"])
                    .iter()
                    .filter_map(|l| {
                        Some((l["key"]["name"].as_str()?.to_owned(), plain(&l["value"])?))
                    })
                    .collect();
                let metric = labels.remove("__name__");
                let pairs: Vec<String> = labels.iter().map(|(k, v)| format!("{k}={v}")).collect();
                let name = match (metric, pairs.is_empty()) {
                    (Some(metric), true) => metric,
                    (Some(metric), false) => format!("{metric} {}", pairs.join(", ")),
                    (None, true) => promql.to_owned(),
                    (None, false) => pairs.join(", "),
                };
                Series {
                    name,
                    labels,
                    unit: Unit::None,
                    points: points(series, |v| v),
                }
            })
            .collect();
        Ok(QueryResult::Series { series: found })
    }

    async fn logs(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        limit: u32,
    ) -> Result<QueryResult> {
        let filters = &query.filters;
        let filter = if let Some(expression) = filled(&query.expression) {
            expression.to_owned()
        } else {
            let Some(mut conditions) = self.scope(filters, "logs").await? else {
                return Ok(QueryResult::Logs { lines: Vec::new() });
            };
            if let Some(text) = filled(&filters.text) {
                conditions.push(format!("body CONTAINS {}", quote(text)));
            }
            if let Some(id) = filled(&filters.trace_id) {
                conditions.push(format!("trace_id = {}", quote(id)));
            }
            if filters.only_errors {
                conditions.push(
                    "(severity_number >= 17 OR severity_text ILIKE 'err%' OR severity_text ILIKE 'crit%' \
                     OR severity_text ILIKE 'fatal%')"
                        .into(),
                );
            }
            conditions.join(" AND ")
        };
        let spec = json!({
            "signal": "logs",
            "filter": { "expression": filter },
            "order": [order("timestamp", "desc"), order("id", "desc")],
            "limit": limit.clamp(1, MAX_ROWS),
        });
        let lines = self.rows(spec, range).await?.iter().map(Row::log).collect();
        Ok(QueryResult::Logs { lines })
    }

    async fn traces(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        limit: u32,
    ) -> Result<QueryResult> {
        let filters = &query.filters;
        let filter = if let Some(expression) = filled(&query.expression) {
            expression.to_owned()
        } else {
            let Some(mut conditions) = self.scope(filters, "traces").await? else {
                return Ok(QueryResult::Traces { traces: Vec::new() });
            };
            if let Some(id) = filled(&filters.trace_id) {
                conditions.push(format!("trace_id = {}", quote(id)));
            } else if filters.service.trim().is_empty() {
                conditions.push("parent_span_id = ''".into());
            } else {
                // The service may be called by another one, and then it does not have the root.
                conditions.push(ENTRY.into());
            }
            if let Some(text) = filled(&filters.text) {
                conditions.push(format!("name CONTAINS {}", quote(text)));
            }
            if filters.only_errors {
                conditions.push("has_error = true".into());
            }
            conditions.join(" AND ")
        };
        let spec = json!({
            "signal": "traces",
            "filter": { "expression": filter },
            "selectFields": span_fields(),
            "order": [order("timestamp", "desc")],
            "limit": limit.clamp(1, MAX_ROWS),
        });
        let mut traces: Vec<TraceSummary> = Vec::new();
        let mut seen: HashMap<String, usize> = HashMap::new();
        for span in self.rows(spec, range).await?.iter().filter_map(Row::span) {
            let trace = TraceSummary {
                trace_id: span.1,
                name: span.0.name,
                service: Some(span.0.service).filter(|s| !s.is_empty()),
                start_ms: span.0.start_ms as u64,
                duration_ms: span.0.duration_ms,
                error: span.0.error,
                spans: None,
            };
            match seen.get(&trace.trace_id) {
                // Several entries of one trace: the first one is the outermost.
                Some(&at) if traces[at].start_ms <= trace.start_ms => {}
                Some(&at) => traces[at] = trace,
                None => {
                    seen.insert(trace.trace_id.clone(), traces.len());
                    traces.push(trace);
                }
            }
        }
        Ok(QueryResult::Traces { traces })
    }

    async fn errors(
        &self,
        filters: &QueryFilters,
        range: TimeRange,
        limit: u32,
    ) -> Result<QueryResult> {
        if filled(&filters.trace_id).is_some() {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "SigNoz does not search exceptions by trace: open the trace instead",
            ));
        }
        let service = filled(&filters.service);
        let text = filters.text.trim().to_lowercase();
        let mut tags = Vec::new();
        if let Some(environment) = filled(&filters.environment) {
            let keys = self.environment_keys("traces").await?;
            // The tags of this endpoint add up, so only one name of the attribute can be asked.
            let Some(key) = keys.first() else {
                return Ok(QueryResult::Errors { groups: Vec::new() });
            };
            tags.push(json!({
                "key": key, "tagType": "ResourceAttribute", "operator": "In",
                "stringValues": [environment], "numberValues": [], "boolValues": [],
            }));
        }
        let limit = limit.clamp(1, MAX_ROWS);
        let here = service.is_some() || !text.is_empty();
        let body = json!({
            "start": nanos(range.from_ms),
            "end": nanos(range.to_ms),
            "limit": if here { limit.max(ERRORS_READ) } else { limit },
            "offset": 0,
            "order": "descending",
            "orderParam": "lastSeen",
            "serviceName": service.unwrap_or_default(),
            "exceptionType": "",
            "tags": tags,
        });
        let answer = self.http.post("api/v1/listErrors", &body).await?;
        // This endpoint is older than the envelope of the others, and `null` is no errors.
        let mut groups: Vec<ErrorGroup> = list(&answer)
            .iter()
            .filter_map(|e| {
                let last = e["lastSeen"].as_str()?;
                Some(ErrorGroup {
                    id: format!("{}:{}", timestamp(last)?, e["groupID"].as_str()?),
                    kind: string(&e["exceptionType"]).unwrap_or_default(),
                    message: string(&e["exceptionMessage"]).unwrap_or_default(),
                    service: string(&e["serviceName"]),
                    count: e["exceptionCount"].as_u64().unwrap_or_default(),
                    first_ms: e["firstSeen"].as_str().and_then(timestamp).map(to_ms),
                    last_ms: timestamp(last).map(to_ms),
                })
            })
            // SigNoz looks for a piece of the name of the service.
            .filter(|g| {
                service.is_none_or(|s| {
                    g.service
                        .as_deref()
                        .is_some_and(|n| n.eq_ignore_ascii_case(s))
                })
            })
            .filter(|g| {
                format!("{}\n{}", g.kind, g.message)
                    .to_lowercase()
                    .contains(&text)
            })
            .collect();
        groups.truncate(limit as usize);
        Ok(QueryResult::Errors { groups })
    }

    async fn alerts(&self, filters: &QueryFilters, limit: u32) -> Result<QueryResult> {
        let data = self.get("api/v1/alerts", &[]).await?;
        let is = |alert: &Alert, wanted: &str, keys: &[&str]| {
            filled(wanted).is_none_or(|wanted| {
                keys.iter()
                    .filter_map(|key| alert.labels.get(*key))
                    .any(|value| value.eq_ignore_ascii_case(wanted))
            })
        };
        let text = filters.text.trim().to_lowercase();
        let mut alerts: Vec<Alert> = list(&data)
            .iter()
            .map(alert)
            .filter(|a| {
                is(
                    a,
                    &filters.service,
                    &["service.name", "service_name", "service"],
                )
            })
            .filter(|a| {
                let keys = [
                    "deployment.environment",
                    "deployment.environment.name",
                    "deployment_environment",
                    "environment",
                    "env",
                ];
                is(a, &filters.environment, &keys)
            })
            .filter(|a| {
                format!("{}\n{}", a.name, a.summary)
                    .to_lowercase()
                    .contains(&text)
            })
            .collect();
        alerts.sort_by_key(|a| std::cmp::Reverse(a.since_ms));
        alerts.truncate(limit.max(1) as usize);
        Ok(QueryResult::Alerts { alerts })
    }

    async fn preset(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        max_points: u32,
    ) -> Result<QueryResult> {
        if !PRESETS.iter().any(|(id, _)| *id == query.preset) {
            return Err(Error::not_found(&query.preset));
        }
        let service = filled(&query.filters.service)
            .ok_or_else(|| Error::invalid("this query needs a service"))?;
        let overview = self.overview(service, range, max_points).await?;
        Ok(QueryResult::Series {
            series: match query.preset.as_str() {
                "latency" => overview.latency,
                "throughput" => overview.throughput,
                _ => overview.error_rate,
            },
        })
    }

    async fn values(&self, signal: &str, name: &str, text: &str) -> Result<Vec<String>> {
        let query = [
            ("signal", signal),
            ("name", name),
            ("searchText", text),
            ("limit", "200"),
        ];
        let data = self.get("api/v1/fields/values", &query).await?;
        Ok(list(&data["values"]["stringValues"])
            .iter()
            .filter_map(string)
            .collect())
    }

    fn page(&self, path: &str) -> Option<String> {
        self.http.base().join(path).ok().map(String::from)
    }
}

#[async_trait]
impl TelemetrySource for Signoz {
    async fn test(&self) -> Result<SourceInfo> {
        // The version is public: only a query proves the key and the v5 API.
        let spec = json!({ "signal": "traces", "filter": { "expression": "" }, "limit": 1,
            "selectFields": span_fields(), "order": [order("timestamp", "desc")] });
        let now = now_ms();
        let range = TimeRange {
            from_ms: now.saturating_sub(5 * 60 * 1000),
            to_ms: now,
        };
        self.run("builder_query", "raw", spec, range).await?;
        let version = self.http.get("api/v1/version", &[]).await.ok();
        let version =
            version.and_then(|v| string(&v["version"]).or_else(|| string(&v["data"]["version"])));
        Ok(SourceInfo {
            description: format!("SigNoz {}", version.unwrap_or_default())
                .trim()
                .to_owned(),
        })
    }

    async fn query(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        max_points: u32,
        limit: u32,
    ) -> Result<QueryResult> {
        let expression = filled(&query.expression);
        if expression.is_none() && !query.preset.is_empty() {
            return self.preset(query, range, max_points).await;
        }
        match (query.signal, expression) {
            (Signal::Metrics, Some(promql)) => self.metrics(promql, range, max_points).await,
            (Signal::Metrics, None) => Err(Error::invalid("write a PromQL query")),
            // Here the expression is a filter of SigNoz, such as `http.route = '/pay'`.
            (Signal::Logs, _) => self.logs(query, range, limit).await,
            (Signal::Traces, _) => self.traces(query, range, limit).await,
            (Signal::Errors | Signal::Alerts, Some(_)) => Err(Error::invalid(
                "SigNoz has no query language for errors and alerts: use the filters",
            )),
            (Signal::Errors, None) => self.errors(&query.filters, range, limit).await,
            (Signal::Alerts, None) => self.alerts(&query.filters, limit).await,
        }
    }

    async fn catalog(&self, request: &CatalogRequest) -> Result<Vec<CatalogItem>> {
        let text = request.text.trim();
        let named = |names: BTreeSet<String>| {
            let item = |name: String| CatalogItem {
                id: name.clone(),
                name,
                ..CatalogItem::default()
            };
            names.into_iter().map(item).collect()
        };
        Ok(match request.kind {
            CatalogKind::Services => named(
                self.values("traces", "service.name", text)
                    .await?
                    .into_iter()
                    .collect(),
            ),
            CatalogKind::Environments => {
                let mut names = BTreeSet::new();
                for key in self.environment_keys("traces").await? {
                    names.extend(self.values("traces", key, text).await?);
                }
                named(names)
            }
            CatalogKind::Metrics => {
                let query = [("searchText", text), ("limit", "500")];
                let data = self.get("api/v2/metrics", &query).await.map_err(|e| match e.code {
                    ErrorCode::NotFound => Error::new(
                        ErrorCode::Unsupported,
                        "this version of SigNoz does not list the metrics: write the PromQL query",
                    ),
                    _ => e,
                })?;
                list(&data["metrics"]).iter().filter_map(metric).collect()
            }
            CatalogKind::Presets => PRESETS
                .iter()
                .map(|(id, name)| CatalogItem {
                    id: (*id).into(),
                    name: (*name).into(),
                    detail: String::new(),
                    signal: Some(Signal::Metrics),
                })
                .collect(),
            _ => Vec::new(),
        })
    }

    async fn resources(&self, _text: &str) -> Result<Vec<Resource>> {
        let keys = self.environment_keys("traces").await?;
        let mut fields = vec![resource_field("service.name")];
        fields.extend(keys.iter().map(|key| resource_field(key)));
        let spec = json!({
            "signal": "traces",
            "filter": { "expression": ENTRY },
            "groupBy": fields,
            "aggregations": [
                { "expression": "count()", "alias": "calls" },
                { "expression": "countIf(has_error = true)", "alias": "errors" },
                { "expression": "p99(duration_nano)", "alias": "p99" },
            ],
        });
        let now = now_ms();
        let range = TimeRange {
            from_ms: now.saturating_sub(DAY_MS),
            to_ms: now,
        };
        let result = self.run("builder_query", "scalar", spec, range).await?;
        let columns = list(&result["columns"]);
        let group = |name: &str| {
            columns
                .iter()
                .position(|c| c["columnType"] == "group" && c["name"] == name)
        };
        let value_at = |index: u64| {
            columns.iter().position(|c| {
                c["columnType"] == "aggregation"
                    && c["aggregationIndex"].as_u64().unwrap_or_default() == index
            })
        };
        let service_at = group("service.name");
        let environments_at: Vec<usize> = keys.iter().filter_map(|key| group(key)).collect();
        let values_at = [value_at(0), value_at(1), value_at(2)];
        let mut services: BTreeMap<String, Vec<(String, [f64; 3])>> = BTreeMap::new();
        for row in list(&result["data"]).iter().map(list) {
            let cell = |at: Option<usize>| row.get(at?);
            let Some(name) = cell(service_at).and_then(string) else {
                continue;
            };
            let environment = environments_at
                .iter()
                .find_map(|at| string(row.get(*at)?))
                .unwrap_or_default();
            services.entry(name).or_default().push((
                environment,
                values_at.map(|at| cell(at).and_then(Value::as_f64).unwrap_or_default()),
            ));
        }
        Ok(services
            .into_iter()
            .map(|(name, rows)| {
                let calls: f64 = rows.iter().map(|(_, v)| v[0]).sum();
                let errors: f64 = rows.iter().map(|(_, v)| v[1]).sum();
                let mut detail = format!(
                    "{:.1}/min · {:.1}% errors",
                    calls / (DAY_MS as f64 / 60_000.0),
                    percent(errors, calls)
                );
                // A percentile of several groups cannot be put together.
                if let [(_, [_, _, p99])] = rows.as_slice() {
                    detail = format!("p99 {:.0} ms · {detail}", p99 / 1e6);
                }
                let environments: BTreeSet<&str> = rows
                    .iter()
                    .map(|(e, _)| e.as_str())
                    .filter(|e| !e.is_empty())
                    .collect();
                Resource {
                    url: self.page(&format!("services/{}", segment(&name))),
                    id: name.clone(),
                    name,
                    kind: ResourceKind::Application,
                    detail,
                    environment: environments.into_iter().collect::<Vec<_>>().join(", "),
                }
            })
            .collect())
    }

    async fn error(&self, id: &str, _range: TimeRange) -> Result<ErrorDetail> {
        // The endpoint wants the exact moment of an occurrence, and the list has the last one.
        let (at, group) = id
            .split_once(':')
            .filter(|(at, group)| at.parse::<u64>().is_ok() && !group.is_empty())
            .ok_or_else(|| Error::invalid("invalid error group"))?;
        let found = self
            .http
            .get(
                "api/v1/errorFromGroupID",
                &[("timestamp", at), ("groupID", group)],
            )
            .await?;
        let trace_id = string(&found["traceID"]);
        let mut attributes = BTreeMap::new();
        for (name, key) in [
            ("span_id", "spanID"),
            ("exception.escaped", "exceptionEscaped"),
        ] {
            if let Some(value) = plain(&found[key]).filter(|v| !v.is_empty()) {
                attributes.insert(name.to_owned(), value);
            }
        }
        Ok(ErrorDetail {
            at_ms: found["timestamp"]
                .as_str()
                .and_then(timestamp)
                .map(to_ms)
                .ok_or_else(unexpected)?,
            kind: string(&found["exceptionType"]).unwrap_or_default(),
            message: string(&found["exceptionMessage"]).unwrap_or_default(),
            service: string(&found["serviceName"]),
            stack: string(&found["exceptionStacktrace"]),
            url: trace_id
                .as_ref()
                .and_then(|t| self.page(&format!("trace/{}", segment(t)))),
            trace_id,
            attributes,
        })
    }

    async fn trace(&self, trace_id: &str, range: TimeRange) -> Result<Trace> {
        let range = TimeRange {
            from_ms: range.from_ms.saturating_sub(TRACE_MARGIN_MS),
            to_ms: range.to_ms.saturating_add(TRACE_MARGIN_MS),
        };
        let mut spec = json!({
            "signal": "traces",
            "filter": { "expression": format!("trace_id = {}", quote(trace_id)) },
            "order": [order("timestamp", "asc")],
            "limit": MAX_SPANS,
        });
        // Without fields come all of them, with the attributes. Older versions send only a few, and
        // then the parent has to be asked for.
        let mut rows = self.rows(spec.clone(), range).await?;
        if rows
            .first()
            .is_some_and(|row| !row.data.contains_key("parent_span_id"))
        {
            spec["selectFields"] = span_fields();
            rows = self.rows(spec, range).await?;
        }
        if rows.is_empty() {
            return Err(Error::not_found("the trace in the period"));
        }
        Ok(Trace {
            trace_id: trace_id.to_owned(),
            truncated: rows.len() >= MAX_SPANS as usize,
            spans: rows
                .iter()
                .filter_map(Row::span)
                .map(|(span, _)| span)
                .collect(),
            url: self.page(&format!("trace/{}", segment(trace_id))),
        })
    }

    async fn overview(
        &self,
        service: &str,
        range: TimeRange,
        max_points: u32,
    ) -> Result<ServiceOverview> {
        let service = service.trim();
        let spec = json!({
            "signal": "traces",
            "stepInterval": range.step_secs(max_points),
            "filter": { "expression": format!("service.name = {} AND {ENTRY}", quote(service)) },
            "aggregations": [
                { "expression": "count()", "alias": "calls" },
                { "expression": "countIf(has_error = true)", "alias": "errors" },
                { "expression": "p50(duration_nano)", "alias": "p50" },
                { "expression": "p99(duration_nano)", "alias": "p99" },
                // SigNoz may use a longer step than the one asked, so the division is left to it.
                { "expression": "rate()", "alias": "rate" },
            ],
        });
        let result = self
            .run("builder_query", "time_series", spec, range)
            .await?;
        // The order of the aggregations is not guaranteed.
        let series = |index: u64| {
            list(&result["aggregations"])
                .iter()
                .find(|a| a["index"].as_u64().unwrap_or_default() == index)
                .and_then(|a| a["series"].get(0))
                .cloned()
                .unwrap_or_default()
        };
        let line = |name: &str, unit: Unit, points: Vec<(u64, Option<f64>)>| Series {
            name: name.to_owned(),
            unit,
            points,
            ..Series::default()
        };
        let errors: HashMap<u64, Option<f64>> = points(&series(1), |v| v).into_iter().collect();
        let rate = points(&series(0), |v| v)
            .into_iter()
            .map(|(at, calls)| {
                let errors = errors.get(&at).copied().flatten().unwrap_or_default();
                (
                    at,
                    calls
                        .filter(|c| *c > 0.0)
                        .map(|calls| percent(errors, calls)),
                )
            })
            .collect();
        // A step only partly inside the period would look like a drop.
        let whole = |value: &&Value| value["partial"] != true;
        let throughput = list(&series(4)["values"])
            .iter()
            .filter(whole)
            .filter_map(|p| {
                Some((
                    p["timestamp"].as_u64()?,
                    p["value"].as_f64().map(|v| v * 60.0),
                ))
            })
            .collect();
        Ok(ServiceOverview {
            latency: vec![
                line("p50", Unit::Milliseconds, points(&series(2), |v| v / 1e6)),
                line("p99", Unit::Milliseconds, points(&series(3), |v| v / 1e6)),
            ],
            throughput: vec![line("throughput", Unit::PerMinute, throughput)],
            error_rate: vec![line("error rate", Unit::Percent, rate)],
            url: self.page(&format!("services/{}", segment(service))),
        })
    }
}

/// A log or a span, with the attributes out of the maps they come in.
struct Row {
    at: Option<u64>,
    data: Map<String, Value>,
    attributes: BTreeMap<String, String>,
}

impl Row {
    fn new(row: &Value) -> Self {
        let mut data = Map::new();
        let mut attributes = BTreeMap::new();
        for (key, value) in row["data"].as_object().into_iter().flatten() {
            let bag = ["attributes", "resource", "scope"]
                .iter()
                .any(|start| key.starts_with(start));
            match value {
                Value::Object(map) if bag => {
                    attributes.extend(map.iter().filter_map(|(k, v)| Some((k.clone(), plain(v)?))));
                }
                _ => {
                    data.insert(key.clone(), value.clone());
                }
            }
        }
        Self {
            at: row["timestamp"]
                .as_str()
                .and_then(timestamp)
                .or_else(|| data.get("timestamp")?.as_u64()),
            data,
            attributes,
        }
    }

    fn text(&self, key: &str) -> Option<String> {
        self.data
            .get(key)
            .and_then(plain)
            .or_else(|| self.attributes.get(key).cloned())
            .filter(|s| !s.is_empty())
    }

    /// Attributes and the fields that have no place of their own.
    fn others(&self, without: &[&str]) -> BTreeMap<String, String> {
        let mut all = self.attributes.clone();
        for (key, value) in &self.data {
            if !without.contains(&key.as_str())
                && let Some(value) = plain(value).filter(|v| !v.is_empty())
            {
                all.insert(key.clone(), value);
            }
        }
        all
    }

    fn log(&self) -> LogLine {
        let number = self
            .data
            .get("severity_number")
            .and_then(Value::as_u64)
            .unwrap_or_default();
        LogLine {
            at_ms: self.at.map(to_ms).unwrap_or_default(),
            level: match number {
                1..=4 => Some(LogLevel::Trace),
                5..=8 => Some(LogLevel::Debug),
                9..=12 => Some(LogLevel::Info),
                13..=16 => Some(LogLevel::Warn),
                17..=20 => Some(LogLevel::Error),
                21..=24 => Some(LogLevel::Fatal),
                _ => self.text("severity_text").and_then(|text| level(&text)),
            },
            message: self.text("body").unwrap_or_default(),
            service: self.text("service.name"),
            trace_id: self.text("trace_id"),
            attributes: self.others(&["body", "timestamp", "id", "trace_id", "trace_flags"]),
        }
    }

    /// The span and the id of its trace.
    fn span(&self) -> Option<(Span, String)> {
        let failed = match self.data.get("has_error") {
            Some(value) => value == true,
            None => self.data.get("status_code").and_then(Value::as_u64) == Some(2),
        };
        let nanos = self.data.get("duration_nano").and_then(Value::as_f64);
        let span = Span {
            id: self.text("span_id")?,
            parent_id: self.text("parent_span_id"),
            name: self.text("name").unwrap_or_default(),
            service: self.text("service.name").unwrap_or_default(),
            start_ms: self.at? as f64 / 1e6,
            duration_ms: nanos.unwrap_or_default() / 1e6,
            error: failed,
            attributes: self.others(&[
                "span_id",
                "parent_span_id",
                "trace_id",
                "name",
                "service.name",
                "timestamp",
                "duration_nano",
                "has_error",
                "flags",
                "trace_state",
                "links",
            ]),
        };
        Some((span, self.text("trace_id")?))
    }
}

fn too_old() -> Error {
    Error::new(
        ErrorCode::Unsupported,
        "the address does not answer the v5 query API: it needs SigNoz 0.92 or newer, or the address is another",
    )
}

fn unexpected() -> Error {
    Error::new(
        ErrorCode::Network,
        "SigNoz answered in a format that was not expected",
    )
}

fn filled(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|t| !t.is_empty())
}

/// Text in the language of the filters. Nothing that comes from outside goes in without it.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn order(key: &str, direction: &str) -> Value {
    json!({ "key": { "name": key }, "direction": direction })
}

fn resource_field(name: &str) -> Value {
    json!({ "name": name, "fieldContext": "resource", "fieldDataType": "string" })
}

fn span_fields() -> Value {
    let span = [
        "parent_span_id",
        "name",
        "duration_nano",
        "has_error",
        "kind_string",
        "status_message",
        "response_status_code",
        "http_method",
        "http_url",
        "db_name",
        "db_operation",
    ];
    // The ids and the moment always come.
    let mut fields: Vec<Value> = span
        .iter()
        .map(|name| json!({ "name": name, "fieldContext": "span" }))
        .collect();
    fields.push(resource_field("service.name"));
    Value::Array(fields)
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn string(value: &Value) -> Option<String> {
    value.as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

fn plain(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// `NaN` and `Inf` come as text and become a gap.
fn points(series: &Value, change: impl Fn(f64) -> f64) -> Vec<(u64, Option<f64>)> {
    list(&series["values"])
        .iter()
        .filter_map(|p| Some((p["timestamp"].as_u64()?, p["value"].as_f64().map(&change))))
        .collect()
}

fn percent(part: f64, all: f64) -> f64 {
    if all > 0.0 { part * 100.0 / all } else { 0.0 }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

fn nanos(ms: u64) -> String {
    ms.saturating_mul(1_000_000).to_string()
}

fn to_ms(nanos: u64) -> u64 {
    nanos / 1_000_000
}

/// RFC 3339 in nanoseconds since 1970.
fn timestamp(text: &str) -> Option<u64> {
    let at = OffsetDateTime::parse(text, &Rfc3339)
        .ok()?
        .unix_timestamp_nanos();
    u64::try_from(at).ok().filter(|at| *at > 0)
}

fn level(text: &str) -> Option<LogLevel> {
    let text = text.to_lowercase();
    let is = |starts: &[&str]| starts.iter().any(|s| text.starts_with(s));
    Some(match () {
        () if is(&["trace"]) => LogLevel::Trace,
        () if is(&["debug"]) => LogLevel::Debug,
        () if is(&["info", "notice"]) => LogLevel::Info,
        () if is(&["warn"]) => LogLevel::Warn,
        () if is(&["err"]) => LogLevel::Error,
        () if is(&["fatal", "crit", "alert", "emerg", "panic"]) => LogLevel::Fatal,
        () => return None,
    })
}

/// The id is PromQL that runs as it is. Names with dots only fit in the quoted form.
fn metric(metric: &Value) -> Option<CatalogItem> {
    let name = string(&metric["metricName"])?;
    let selector = format!(
        "{{\"{}\"}}",
        name.replace('\\', "\\\\").replace('"', "\\\"")
    );
    let expression = if name.ends_with(".bucket") || name.ends_with("_bucket") {
        format!("histogram_quantile(0.95, sum by (le) (rate({selector}[5m])))")
    } else if metric["isMonotonic"] == true {
        format!("sum(rate({selector}[5m]))")
    } else {
        selector
    };
    let detail: Vec<String> = ["type", "unit"]
        .iter()
        .filter_map(|key| string(&metric[*key]))
        .collect();
    Some(CatalogItem {
        id: expression,
        name,
        detail: detail.join(" · "),
        signal: Some(Signal::Metrics),
    })
}

fn alert(alert: &Value) -> Alert {
    let texts = |key: &str| -> BTreeMap<String, String> {
        alert[key]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), string(v)?)))
            .collect()
    };
    let (labels, annotations) = (texts("labels"), texts("annotations"));
    Alert {
        name: labels.get("alertname").cloned().unwrap_or_default(),
        severity: match labels.get("severity").map(|s| s.to_lowercase()).as_deref() {
            Some("critical" | "error" | "fatal" | "page") => Severity::Critical,
            Some("info" | "none") => Severity::Info,
            _ => Severity::Warning,
        },
        since_ms: alert["startsAt"].as_str().and_then(timestamp).map(to_ms),
        summary: ["summary", "description"]
            .iter()
            .find_map(|key| annotations.get(*key).cloned())
            .unwrap_or_default(),
        silenced: !list(&alert["status"]["silencedBy"]).is_empty(),
        url: string(&alert["generatorURL"]).filter(|url| url.starts_with("http")),
        labels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Server;

    const RANGE: TimeRange = TimeRange {
        from_ms: 1_700_000_000_000,
        to_ms: 1_700_003_600_000,
    };
    const V5: &str = "POST /api/v5/query_range";
    const EVIL: &str = "x' OR a = 'b\\";
    const EVIL_QUOTED: &str = "'x\\' OR a = \\'b\\\\'";
    const KEYS: &str = r#"{"status":"success","data":{"complete":true,"keys":{"deployment.environment":[{"name":"deployment.environment"}]}}}"#;

    fn source(server: &Server) -> Signoz {
        Signoz::new(server.config(SourceKind::Signoz, SourceOptions::default())).unwrap()
    }

    fn results(kind: &str, results: Value) -> String {
        json!({ "status": "success", "data": { "type": kind, "data": { "results": results }, "meta": {} } })
            .to_string()
    }

    fn sent(server: &Server, at: usize) -> Value {
        serde_json::from_str(&server.requests()[at].body).unwrap()
    }

    fn spec(body: &Value) -> &Value {
        &body["compositeQuery"]["queries"][0]["spec"]
    }

    fn asking(signal: Signal, filters: QueryFilters) -> ObserveQuery {
        ObserveQuery {
            signal,
            filters,
            ..ObserveQuery::default()
        }
    }

    fn of(service: &str) -> QueryFilters {
        QueryFilters {
            service: service.into(),
            ..QueryFilters::default()
        }
    }

    #[tokio::test]
    async fn runs_promql() {
        let body = results(
            "time_series",
            json!([{ "queryName": "A", "aggregations": [{ "index": 0, "series": [
                { "labels": [{ "key": { "name": "service.name" }, "value": "pay" }, { "key": { "name": "__name__" }, "value": "up" }],
                  "values": [{ "timestamp": 1_700_000_000_000u64, "value": 1.5 },
                             { "timestamp": 1_700_000_060_000u64, "value": "NaN" }] },
            ] }] }]),
        );
        let server = Server::start([(V5, 200, &body)]).await;
        let query = ObserveQuery {
            expression: "up".into(),
            ..ObserveQuery::default()
        };
        let QueryResult::Series { series } =
            source(&server).query(&query, RANGE, 60, 10).await.unwrap()
        else {
            panic!("series were expected");
        };
        assert_eq!(series[0].name, "up service.name=pay");
        assert_eq!(
            series[0].points,
            [(1_700_000_000_000, Some(1.5)), (1_700_000_060_000, None)]
        );
        let sent = sent(&server, 0);
        assert_eq!(sent["compositeQuery"]["queries"][0]["type"], "promql");
        assert_eq!(
            (&spec(&sent)["query"], &spec(&sent)["step"]),
            (&json!("up"), &json!(60))
        );
        assert_eq!(
            server.requests()[0].header("signoz-api-key"),
            Some("test-token")
        );
    }

    #[tokio::test]
    async fn explains_what_failed() {
        for (status, body, code, text) in [
            (
                400,
                r#"{"status":"error","error":{"type":"invalid-input","code":"invalid_input","message":"Found 1 errors","errors":[{"message":"key `x` not found"}]}}"#,
                ErrorCode::InvalidInput,
                "key `x` not found",
            ),
            (
                401,
                r#"{"status":"error","error":{"code":"unauthenticated","message":"no"}}"#,
                ErrorCode::AuthFailed,
                "no",
            ),
            (429, "{}", ErrorCode::RateLimited, "429"),
            (404, "404 page not found", ErrorCode::Unsupported, "0.92"),
            (200, "<!doctype html>", ErrorCode::Unsupported, "0.92"),
            (200, "{}", ErrorCode::Network, "format"),
        ] {
            let server = Server::start([(V5, status, body)]).await;
            let error = source(&server).test().await.unwrap_err();
            assert_eq!(error.code, code, "{body}");
            assert!(error.message.contains(text), "{}", error.message);
        }
    }

    #[tokio::test]
    async fn tests_with_a_query() {
        let server = Server::start([
            (V5, 200, &results("raw", Value::Null)),
            (
                "GET /api/v1/version",
                200,
                r#"{"version":"v0.140.0","ee":"Y","setupCompleted":true}"#,
            ),
        ])
        .await;
        assert_eq!(
            source(&server).test().await.unwrap().description,
            "SigNoz v0.140.0"
        );
    }

    #[tokio::test]
    async fn filters_cannot_change_the_query() {
        let server = Server::start([
            ("GET /api/v1/fields/keys", 200, KEYS),
            (V5, 200, &results("raw", json!([]))),
        ])
        .await;
        let filters = QueryFilters {
            service: EVIL.into(),
            environment: EVIL.into(),
            text: EVIL.into(),
            only_errors: true,
            trace_id: EVIL.into(),
        };
        let source = source(&server);
        for signal in [Signal::Logs, Signal::Traces] {
            source
                .query(&asking(signal, filters.clone()), RANGE, 60, 10)
                .await
                .unwrap();
        }
        for at in [1, 3] {
            let sent = sent(&server, at);
            let filter = spec(&sent)["filter"]["expression"].as_str().unwrap();
            assert_eq!(filter.matches(EVIL_QUOTED).count(), 4, "{filter}");
            assert!(!filter.replace(EVIL_QUOTED, "").contains("a ="), "{filter}");
        }
        source.trace(EVIL, RANGE).await.unwrap_err();
        let sent = sent(&server, 4);
        assert_eq!(
            spec(&sent)["filter"]["expression"],
            format!("trace_id = {EVIL_QUOTED}")
        );
    }

    #[tokio::test]
    async fn an_environment_nobody_reports_finds_nothing() {
        let server = Server::start([(
            "GET /",
            200,
            r#"{"status":"success","data":{"keys":null,"complete":true}}"#,
        )])
        .await;
        let filters = QueryFilters {
            environment: "prod".into(),
            ..QueryFilters::default()
        };
        let found = source(&server)
            .query(&asking(Signal::Logs, filters), RANGE, 60, 10)
            .await
            .unwrap();
        assert_eq!(found, QueryResult::Logs { lines: vec![] });
        assert_eq!(server.requests().len(), 1);
    }

    #[tokio::test]
    async fn reads_logs() {
        let body = results(
            "raw",
            json!([{ "queryName": "A", "nextCursor": "", "rows": [{
                "timestamp": "2023-11-14T22:13:20.123456789Z",
                "data": { "body": "boom", "severity_text": "ERROR", "severity_number": 17, "trace_id": "t1", "id": "1",
                    "span_id": "", "timestamp": 1_700_000_000_123_456_789u64,
                    "attributes_string": { "http.route": "/pay" }, "attributes_number": { "code": 5 },
                    "resources_string": { "service.name": "pay" } },
            }] }]),
        );
        let server = Server::start([(V5, 200, &body)]).await;
        let found = source(&server)
            .query(&asking(Signal::Logs, of("pay")), RANGE, 60, 10)
            .await;
        let QueryResult::Logs { lines } = found.unwrap() else {
            panic!("logs were expected");
        };
        let line = &lines[0];
        assert_eq!(
            (line.at_ms, line.level),
            (1_700_000_000_123, Some(LogLevel::Error))
        );
        assert_eq!(
            (line.message.as_str(), line.service.as_deref()),
            ("boom", Some("pay"))
        );
        assert_eq!(
            (
                line.attributes["http.route"].as_str(),
                line.attributes["code"].as_str()
            ),
            ("/pay", "5")
        );
        assert_eq!(
            spec(&sent(&server, 0))["filter"]["expression"],
            "service.name = 'pay'"
        );
    }

    fn span_row(id: &str, parent: &str, at: &str, extra: Value) -> Value {
        let mut data = json!({ "span_id": id, "parent_span_id": parent, "trace_id": "t1", "name": id,
            "duration_nano": 1_500_000 });
        data.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        json!({ "timestamp": at, "data": data })
    }

    #[tokio::test]
    async fn lists_and_opens_traces() {
        let body = results(
            "raw",
            json!([{ "rows": [
                span_row("a", "", "2023-11-14T22:13:20.0005Z", json!({ "status_code": 2, "resource": { "service.name": "pay" },
                    "attributes": { "db.system": "pg" } })),
                span_row("b", "a", "2023-11-14T22:13:21Z", json!({ "has_error": false, "service.name": "db" })),
            ] }]),
        );
        let server = Server::start([(V5, 200, &body)]).await;
        let source = source(&server);
        let trace = source.trace("t1", RANGE).await.unwrap();
        assert_eq!(server.requests().len(), 1);
        let [a, b] = trace.spans.as_slice() else {
            panic!("two spans were expected");
        };
        assert_eq!(
            (a.start_ms, a.duration_ms, a.error),
            (1_700_000_000_000.5, 1.5, true)
        );
        assert_eq!((a.parent_id.as_deref(), a.service.as_str()), (None, "pay"));
        assert_eq!(a.attributes["db.system"], "pg");
        assert_eq!(
            (b.parent_id.as_deref(), b.service.as_str(), b.error),
            (Some("a"), "db", false)
        );
        assert_eq!(trace.url, Some(format!("{}/trace/t1", server.url())));

        let found = source
            .query(&asking(Signal::Traces, of("pay")), RANGE, 60, 10)
            .await
            .unwrap();
        let QueryResult::Traces { traces } = found else {
            panic!("traces were expected");
        };
        assert_eq!((traces.len(), traces[0].name.as_str()), (1, "a"));
        let sent = sent(&server, 1);
        assert_eq!(
            spec(&sent)["filter"]["expression"],
            format!("service.name = 'pay' AND {ENTRY}")
        );
    }

    #[tokio::test]
    async fn an_older_version_is_asked_for_the_parents() {
        let short = json!([{ "rows": [{ "timestamp": "2023-11-14T22:13:20Z", "data": { "span_id": "a", "trace_id": "t1" } }] }]);
        let whole = json!([{ "rows": [span_row("a", "p", "2023-11-14T22:13:20Z", json!({}))] }]);
        let server = Server::start([
            (
                "POST /api/v5/query_range | selectFields",
                200,
                &results("raw", whole),
            ),
            (V5, 200, &results("raw", short)),
        ])
        .await;
        let trace = source(&server).trace("t1", RANGE).await.unwrap();
        assert_eq!(trace.spans[0].parent_id.as_deref(), Some("p"));
    }

    #[tokio::test]
    async fn an_error_opens_with_its_stack() {
        let list = r#"[
            {"exceptionType":"Boom","exceptionMessage":"broken","exceptionCount":4,"lastSeen":"2023-11-14T22:13:20.123456789Z",
             "firstSeen":"2023-11-14T22:13:20Z","serviceName":"pay","groupID":"g1"},
            {"exceptionType":"Boom","exceptionMessage":"broken","exceptionCount":1,"lastSeen":"2023-11-14T22:13:20Z",
             "firstSeen":"2023-11-14T22:13:20Z","serviceName":"pay-worker","groupID":"g2"}]"#;
        let one = r#"{"errorId":"e","exceptionType":"Boom","exceptionStacktrace":"at x","exceptionEscaped":false,
            "exceptionMessage":"broken","timestamp":"2023-11-14T22:13:20.123456789Z","spanID":"s","traceID":"t1",
            "serviceName":"pay","groupID":"g1"}"#;
        let server = Server::start([
            ("POST /api/v1/listErrors", 200, list),
            ("GET /api/v1/errorFromGroupID", 200, one),
        ])
        .await;
        let source = source(&server);
        let found = source
            .query(&asking(Signal::Errors, of("pay")), RANGE, 60, 10)
            .await
            .unwrap();
        let QueryResult::Errors { groups } = found else {
            panic!("errors were expected");
        };
        // `pay-worker` also contains the name.
        assert_eq!((groups.len(), groups[0].count), (1, 4));
        assert_eq!(sent(&server, 0)["start"], "1700000000000000000");
        let detail = source.error(&groups[0].id, RANGE).await.unwrap();
        assert_eq!(
            (detail.stack.as_deref(), detail.trace_id.as_deref()),
            (Some("at x"), Some("t1"))
        );
        assert_eq!(
            server.requests()[1].target,
            "/api/v1/errorFromGroupID?timestamp=1700000000123456789&groupID=g1"
        );
        assert_eq!(
            source.error("g1", RANGE).await.unwrap_err().code,
            ErrorCode::InvalidInput
        );

        let empty = Server::start([("POST /", 200, "null")]).await;
        let none = super::tests::source(&empty)
            .query(&asking(Signal::Errors, of("")), RANGE, 60, 10)
            .await;
        assert_eq!(none.unwrap(), QueryResult::Errors { groups: vec![] });
    }

    #[tokio::test]
    async fn lists_alerts() {
        let body = r#"{"status":"success","data":[
            {"labels":{"alertname":"CPU","severity":"critical","service.name":"pay"},"annotations":{"summary":"high"},
             "startsAt":"2023-11-14T22:13:20Z","status":{"state":"suppressed","silencedBy":["x"],"inhibitedBy":null},
             "generatorURL":"https://signoz.example/alerts/edit?ruleId=1"},
            {"labels":{"alertname":"Disk"},"annotations":null,"startsAt":"2023-11-14T22:13:21Z","status":{"state":"active"},
             "generatorURL":"javascript:x"}]}"#;
        let server = Server::start([("GET /api/v1/alerts", 200, body)]).await;
        let source = source(&server);
        let ask = async |service: &str| match source
            .query(&asking(Signal::Alerts, of(service)), RANGE, 60, 10)
            .await
        {
            Ok(QueryResult::Alerts { alerts }) => alerts,
            other => panic!("{other:?}"),
        };
        let all = ask("").await;
        assert_eq!(
            (all.len(), all[0].name.as_str(), &all[0].url),
            (2, "Disk", &None)
        );
        let pay = ask("pay").await;
        assert_eq!(
            (pay.len(), pay[0].severity, pay[0].silenced),
            (1, Severity::Critical, true)
        );
        assert_eq!(
            (pay[0].summary.as_str(), pay[0].since_ms),
            ("high", Some(1_700_000_000_000))
        );
    }

    #[tokio::test]
    async fn lists_the_services() {
        let group =
            |name: &str| json!({ "name": name, "columnType": "group", "aggregationIndex": 0 });
        let value = |at: u32| json!({ "name": format!("__result_{at}"), "columnType": "aggregation", "aggregationIndex": at });
        let body = results(
            "scalar",
            json!([{ "columns": [group("service.name"), group("deployment.environment"), value(0), value(1), value(2)],
                "data": [["pay", "prod", 1440, 144, 2_000_000.0], ["web", "prod", 10, 0, 1.0], ["web", "test", 10, 0, 1.0]] }]),
        );
        let server =
            Server::start([("GET /api/v1/fields/keys", 200, KEYS), (V5, 200, &body)]).await;
        let found = source(&server).resources("").await.unwrap();
        assert_eq!(
            (found[0].id.as_str(), found[0].environment.as_str()),
            ("pay", "prod")
        );
        assert_eq!(found[0].detail, "p99 2 ms · 1.0/min · 10.0% errors");
        assert_eq!(
            (found.len(), found[1].environment.as_str()),
            (2, "prod, test")
        );
    }

    #[tokio::test]
    async fn summarises_a_service() {
        let bucket = |index: u32, value: f64| {
            json!({ "index": index, "series": [{ "values": [
                { "timestamp": 60_000, "value": value }, { "timestamp": 120_000, "value": value, "partial": true }] }] })
        };
        let body = results(
            "time_series",
            json!([{ "aggregations": [bucket(4, 0.5), bucket(3, 9e6), bucket(2, 2e6), bucket(1, 5.0), bucket(0, 50.0)] }]),
        );
        let server = Server::start([(V5, 200, &body)]).await;
        let source = source(&server);
        let found = source.overview("pay", RANGE, 60).await.unwrap();
        assert_eq!(found.latency[0].points[0], (60_000, Some(2.0)));
        assert_eq!(found.latency[1].points[0], (60_000, Some(9.0)));
        assert_eq!(found.throughput[0].points, [(60_000, Some(30.0))]);
        assert_eq!(found.error_rate[0].points[0], (60_000, Some(10.0)));

        let empty = Server::start([(V5, 200, &results("time_series", json!([])))]).await;
        let none = super::tests::source(&empty)
            .overview("pay", RANGE, 60)
            .await
            .unwrap();
        assert!(none.latency[0].points.is_empty());
    }

    #[tokio::test]
    async fn metrics_of_the_catalog_run_as_they_are() {
        let body = r#"{"status":"success","data":{"metrics":[
            {"metricName":"http.requests","type":"sum","unit":"1","isMonotonic":true},
            {"metricName":"signoz_latency.bucket","type":"histogram","unit":"ms","isMonotonic":true},
            {"metricName":"cpu","type":"gauge","unit":"","isMonotonic":false}]}}"#;
        let server = Server::start([("GET /api/v2/metrics", 200, body)]).await;
        let request = CatalogRequest {
            kind: CatalogKind::Metrics,
            text: "h".into(),
            data_source: String::new(),
        };
        let items = source(&server).catalog(&request).await.unwrap();
        assert_eq!(items[0].id, r#"sum(rate({"http.requests"}[5m]))"#);
        assert_eq!(
            items[1].id,
            r#"histogram_quantile(0.95, sum by (le) (rate({"signoz_latency.bucket"}[5m])))"#
        );
        assert_eq!(
            (items[2].id.as_str(), items[2].name.as_str()),
            (r#"{"cpu"}"#, "cpu")
        );

        let old = Server::start([("GET /nothing", 200, "{}")]).await;
        let error = super::tests::source(&old)
            .catalog(&request)
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::Unsupported);
    }
}
