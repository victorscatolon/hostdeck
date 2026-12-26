//! Google Cloud, with the login of `gcloud`. Metrics are PromQL in Cloud Monitoring, logs use the
//! Logging query language and traces the filters of the Cloud Trace API v1.

use super::cloud::*;
use super::prometheus::parse_matrix;
use crate::source::unsupported;
use crate::{SourceConfig, TelemetrySource};
use async_trait::async_trait;
use portopus_core::observe::*;
use portopus_core::{Error, ErrorCode, Result, Secret};
use reqwest::header::HeaderMap;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

const MONITORING: &str = "https://monitoring.googleapis.com";
const LOGGING: &str = "https://logging.googleapis.com";
const ERRORS: &str = "https://clouderrorreporting.googleapis.com";
const TRACE: &str = "https://cloudtrace.googleapis.com";
const PROJECTS: &str = "https://cloudresourcemanager.googleapis.com";
const RUN: &str = "https://run.googleapis.com";

/// The token lasts one hour, but `gcloud` may hand out one that is already some minutes old.
const TOKEN_MS: u64 = 50 * 60_000;
const MAX_PAGES: usize = 5;
const MAX_METRICS: usize = 500;

pub struct Gcp {
    hosts: Hosts,
    cli: Arc<dyn Cli>,
    token: Cache<Secret>,
    project: String,
    account: String,
}

enum Body {
    Json(Value),
    Form(String),
}

impl Gcp {
    pub fn new(config: SourceConfig) -> Result<Self> {
        Self::build(config, None, system_cli())
    }

    fn build(config: SourceConfig, base: Option<String>, cli: Arc<dyn Cli>) -> Result<Self> {
        let options = &config.source.options;
        let (project, account) = (options.project_id.clone(), options.profile.clone());
        if !project.is_empty() {
            // Old projects have a domain: `example.com:name`.
            checked("project", &project, "-.:")?;
        }
        if !account.is_empty() {
            checked("account", &account, "@-_.")?;
        }
        Ok(Self {
            hosts: Hosts::new(config, base),
            cli,
            token: Cache::default(),
            project,
            account,
        })
    }

    /// Empty while the form lists the projects.
    fn project(&self) -> Result<&str> {
        if self.project.is_empty() {
            return Err(Error::invalid("choose a Google Cloud project"));
        }
        Ok(&self.project)
    }

    async fn token(&self) -> Result<Secret> {
        self.token
            .get(|| async {
                let mut args = vec!["auth", "print-access-token"];
                if !self.account.is_empty() {
                    args.extend(["--account", &self.account]);
                }
                let out = login(self.cli.as_ref(), "gcloud", &args, "gcloud auth login").await?;
                let token = out.trim();
                if token.is_empty() || token.contains(char::is_whitespace) {
                    return Err(Error::new(
                        ErrorCode::AuthFailed,
                        "gcloud did not give a token: run `gcloud auth login`",
                    ));
                }
                Ok((Secret::new(token), now_ms() + TOKEN_MS))
            })
            .await
    }

    async fn call(
        &self,
        base: &str,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Body>,
    ) -> Result<Value> {
        let http = self.hosts.get(base)?;
        let (bytes, kind) = match body {
            Some(Body::Json(v)) => (serde_json::to_vec(&v)?, Some("application/json")),
            Some(Body::Form(f)) => (f.into_bytes(), Some("application/x-www-form-urlencoded")),
            None => (Vec::new(), None),
        };
        let (mut renewed, mut quota) = (false, false);
        loop {
            let token = self.token().await?;
            let mut headers: HeaderMap = bearer(&token)?;
            if let Some(kind) = kind {
                headers.insert("content-type", sensitive(kind)?);
            }
            if quota {
                headers.insert("x-goog-user-project", sensitive(&self.project)?);
            }
            let answer = http
                .send(method.clone(), path, query, headers, bytes.clone())
                .await?;
            if answer.status == StatusCode::UNAUTHORIZED && !renewed {
                renewed = true;
                self.token.forget(&token).await;
                continue;
            }
            // Some APIs refuse the login of a person without a project to charge the quota to. It is
            // not sent always because it needs one more permission.
            let wants_quota = answer.status == StatusCode::FORBIDDEN
                && String::from_utf8_lossy(&answer.body).contains("quota project");
            if wants_quota && !quota && !self.project.is_empty() {
                quota = true;
                continue;
            }
            return outcome(&http, &answer, &token);
        }
    }

    async fn get(&self, base: &str, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        self.call(base, Method::GET, path, query, None).await
    }

    /// Items of `key`, following the pages up to `limit`. A page may be empty and still have a next
    /// one.
    async fn pages(
        &self,
        base: &str,
        path: &str,
        query: &[(&str, &str)],
        key: &str,
        limit: usize,
    ) -> Result<Vec<Value>> {
        let mut found = Vec::new();
        let mut token = String::new();
        for _ in 0..MAX_PAGES {
            let mut query = query.to_vec();
            if !token.is_empty() {
                query.push(("pageToken", &token));
            }
            let page = self.get(base, path, &query).await?;
            found.extend_from_slice(items(&page, key));
            token = pick(&page, &["/nextPageToken"]).unwrap_or("").to_owned();
            if token.is_empty() || found.len() >= limit {
                break;
            }
        }
        found.truncate(limit);
        Ok(found)
    }

    async fn metrics(
        &self,
        expression: &str,
        range: TimeRange,
        max_points: u32,
    ) -> Result<QueryResult> {
        if expression.is_empty() {
            return Err(Error::invalid("write a PromQL expression"));
        }
        // Both ends of the period have a point.
        let step = range.step_secs(max_points.saturating_sub(1));
        let form = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("query", expression)
            .append_pair("start", &(range.from_ms / 1000).to_string())
            .append_pair("end", &(range.to_ms / 1000).to_string())
            .append_pair("step", &step.to_string())
            .finish();
        let path = format!(
            "v1/projects/{}/location/global/prometheus/api/v1/query_range",
            self.project()?
        );
        let answer = self
            .call(MONITORING, Method::POST, &path, &[], Some(Body::Form(form)))
            .await?;
        if let Some(reason) = pick(&answer, &["/error"]) {
            return Err(Error::invalid(format!(
                "the query failed: {}",
                clip(reason)
            )));
        }
        let series = parse_matrix(&answer["data"], step, expression)?;
        Ok(QueryResult::Series { series })
    }

    async fn logs(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        limit: u32,
    ) -> Result<QueryResult> {
        let project = self.project()?;
        let filter = log_filter(query, range, project);
        let limit = limit.clamp(1, 1000) as usize;
        let mut lines = Vec::new();
        let mut token = String::new();
        for _ in 0..MAX_PAGES {
            let mut body = json!({
                "resourceNames": [format!("projects/{project}")],
                "filter": filter,
                "orderBy": "timestamp desc",
                "pageSize": limit,
            });
            if !token.is_empty() {
                body["pageToken"] = token.into();
            }
            let page = self
                .call(
                    LOGGING,
                    Method::POST,
                    "v2/entries:list",
                    &[],
                    Some(Body::Json(body)),
                )
                .await?;
            lines.extend(items(&page, "entries").iter().map(log_line));
            token = pick(&page, &["/nextPageToken"]).unwrap_or("").to_owned();
            if token.is_empty() || lines.len() >= limit {
                break;
            }
        }
        lines.truncate(limit);
        Ok(QueryResult::Logs { lines })
    }

    async fn errors(
        &self,
        filters: &QueryFilters,
        range: TimeRange,
        limit: u32,
    ) -> Result<QueryResult> {
        let path = format!("v1beta1/projects/{}/groupStats", self.project()?);
        let limit = limit.clamp(1, 100);
        let size = limit.to_string();
        let mut query = vec![
            ("timeRange.period", period(range)),
            ("order", "COUNT_DESC"),
            ("pageSize", size.as_str()),
        ];
        if !filters.service.is_empty() {
            query.push(("serviceFilter.service", &filters.service));
        }
        let found = self
            .pages(ERRORS, &path, &query, "errorGroupStats", limit as usize)
            .await?;
        let text = filters.text.to_lowercase();
        let groups = found
            .iter()
            .filter_map(error_group)
            // The API only has fixed periods, all of them until now.
            .filter(|g| g.last_ms.is_none_or(|at| at >= range.from_ms))
            .filter(|g| g.first_ms.is_none_or(|at| at <= range.to_ms))
            .filter(|g| {
                format!("{}: {}", g.kind, g.message)
                    .to_lowercase()
                    .contains(&text)
            })
            .collect();
        Ok(QueryResult::Errors { groups })
    }

    async fn traces(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        limit: u32,
    ) -> Result<QueryResult> {
        let filters = &query.filters;
        if query.expression.is_empty() && !filters.trace_id.is_empty() {
            let trace = self.trace(&filters.trace_id, range).await?;
            let traces = summary(&trace).into_iter().collect();
            return Ok(QueryResult::Traces { traces });
        }
        let path = format!("v1/projects/{}/traces", self.project()?);
        let limit = limit.clamp(1, 1000) as usize;
        let (size, from, to) = (limit.to_string(), iso(range.from_ms), iso(range.to_ms));
        let filter = trace_filter(query);
        let mut params = vec![
            ("view", "ROOTSPAN"),
            ("orderBy", "start desc"),
            ("pageSize", &size),
            ("startTime", &from),
            ("endTime", &to),
        ];
        if !filter.is_empty() {
            params.push(("filter", &filter));
        }
        let found = self.pages(TRACE, &path, &params, "traces", limit).await?;
        let traces = found
            .iter()
            .filter_map(|t| {
                let mut trace = self.read_trace(t);
                trace.spans.truncate(1);
                // This view does not say how many spans there are.
                summary(&trace).map(|s| TraceSummary { spans: None, ..s })
            })
            .collect();
        Ok(QueryResult::Traces { traces })
    }

    fn read_trace(&self, value: &Value) -> Trace {
        let id = pick(value, &["/traceId"]).unwrap_or("");
        let spans = items(value, "spans")
            .iter()
            .map(|s| span(s, &self.project))
            .collect();
        let url = format!(
            "https://console.cloud.google.com/traces/list?project={}&tid={id}",
            self.project
        );
        trace(id, spans, false, Some(url))
    }

    async fn run_services(&self) -> Result<Vec<Resource>> {
        let project = self.project()?;
        let path = format!("apis/serving.knative.dev/v1/namespaces/{project}/services");
        let answer = self.get(RUN, &path, &[]).await?;
        let services = items(&answer, "items").iter().filter_map(|s| {
            let name = pick(s, &["/metadata/name"])?;
            let region = s
                .pointer("/metadata/labels")
                .and_then(|l| l.get("cloud.googleapis.com/location"))
                .and_then(Value::as_str)
                .unwrap_or("");
            Some(Resource {
                id: name.to_owned(),
                name: name.to_owned(),
                kind: ResourceKind::Resource,
                detail: format!("Cloud Run {region}").trim_end().to_owned(),
                environment: String::new(),
                url: (!region.is_empty()).then(|| {
                    format!("https://console.cloud.google.com/run/detail/{region}/{name}?project={project}")
                }),
            })
        });
        Ok(services.collect())
    }

    async fn metric_names(&self, text: &str) -> Result<Vec<CatalogItem>> {
        let path = format!("v3/projects/{}/metricDescriptors", self.project()?);
        let filter = format!("metric.type = has_substring({})", quoted(text));
        // Only the ones with recent data: a project has thousands without.
        let mut query = vec![("activeOnly", "true"), ("pageSize", "500")];
        if !text.is_empty() {
            query.push(("filter", &filter));
        }
        let found = self
            .pages(MONITORING, &path, &query, "metricDescriptors", MAX_METRICS)
            .await?;
        Ok(found.iter().filter_map(metric_item).collect())
    }
}

/// Period of Error Reporting that covers the range.
fn period(range: TimeRange) -> &'static str {
    const HOUR: u64 = 3_600_000;
    match now_ms().saturating_sub(range.from_ms).div_ceil(HOUR) {
        // One minute of tolerance would not matter: the counts are approximate.
        0..=1 => "PERIOD_1_HOUR",
        2..=6 => "PERIOD_6_HOURS",
        7..=24 => "PERIOD_1_DAY",
        25..=168 => "PERIOD_1_WEEK",
        _ => "PERIOD_30_DAYS",
    }
}

fn log_filter(query: &ObserveQuery, range: TimeRange, project: &str) -> String {
    let mut parts = vec![
        format!("timestamp >= {}", quoted(&iso(range.from_ms))),
        format!("timestamp <= {}", quoted(&iso(range.to_ms))),
    ];
    if !query.expression.is_empty() {
        // On lines of its own, because it may end in a comment.
        parts.push(format!("(\n{}\n)", query.expression));
        return parts.join("\nAND ");
    }
    let f = &query.filters;
    let any = |fields: &[&str], value: &str| {
        let value = quoted(value);
        let options: Vec<_> = fields.iter().map(|n| format!("{n} = {value}")).collect();
        format!("({})", options.join(" OR "))
    };
    if !f.service.is_empty() {
        let fields = [
            "resource.labels.service_name",
            "resource.labels.container_name",
            "resource.labels.function_name",
            "resource.labels.module_id",
            "resource.labels.job_name",
        ];
        parts.push(any(&fields, &f.service));
    }
    if !f.environment.is_empty() {
        parts.push(any(
            &["labels.environment", "jsonPayload.environment"],
            &f.environment,
        ));
    }
    if f.only_errors {
        parts.push("severity >= ERROR".into());
    }
    if !f.trace_id.is_empty() {
        let full = format!("projects/{project}/traces/{}", f.trace_id);
        parts.push(format!(
            "(trace = {} OR trace = {})",
            quoted(&f.trace_id),
            quoted(&full)
        ));
    }
    if !f.text.is_empty() {
        parts.push(quoted(&f.text));
    }
    parts.join("\nAND ")
}

fn log_line(entry: &Value) -> LogLine {
    let message = pick(
        entry,
        &[
            "/textPayload",
            "/jsonPayload/message",
            "/jsonPayload/msg",
            "/protoPayload/status/message",
            "/protoPayload/methodName",
        ],
    );
    let message = match (message, entry.get("jsonPayload"), entry.get("httpRequest")) {
        (Some(text), _, _) => text.trim_end().to_owned(),
        (None, Some(payload), _) => payload.to_string(),
        (None, None, Some(request)) => format!(
            "{} {} {}",
            pick(request, &["/requestMethod"]).unwrap_or(""),
            pick(request, &["/requestUrl"]).unwrap_or(""),
            count(&request["status"]),
        ),
        _ => String::new(),
    };
    let mut attributes = BTreeMap::new();
    for (name, pointer) in [
        ("log", "/logName"),
        ("resource", "/resource/type"),
        ("spanId", "/spanId"),
    ] {
        if let Some(text) = pick(entry, &[pointer]) {
            attributes.insert(name.to_owned(), text.to_owned());
        }
    }
    flatten(&mut attributes, "resource", &entry["resource"]["labels"]);
    flatten(&mut attributes, "labels", &entry["labels"]);
    flatten(&mut attributes, "http", &entry["httpRequest"]);
    flatten(&mut attributes, "", &entry["jsonPayload"]);
    LogLine {
        at_ms: pick(entry, &["/timestamp", "/receiveTimestamp"])
            .and_then(parse_ms)
            .unwrap_or(0),
        level: pick(entry, &["/severity"]).and_then(level),
        message,
        service: pick(
            entry,
            &[
                "/resource/labels/service_name",
                "/resource/labels/container_name",
                "/resource/labels/function_name",
                "/resource/labels/module_id",
                "/resource/labels/job_name",
            ],
        )
        .map(str::to_owned),
        trace_id: pick(entry, &["/trace"]).map(|t| t.rsplit('/').next().unwrap_or(t).to_owned()),
        attributes,
    }
}

fn error_group(stats: &Value) -> Option<ErrorGroup> {
    let (kind, message) = headline(pick(stats, &["/representative/message"]).unwrap_or(""));
    Some(ErrorGroup {
        id: pick(stats, &["/group/groupId"])?.to_owned(),
        kind,
        message,
        service: pick(
            stats,
            &[
                "/representative/serviceContext/service",
                "/affectedServices/0/service",
            ],
        )
        .map(str::to_owned),
        count: count(&stats["count"]),
        first_ms: pick(stats, &["/firstSeenTime"]).and_then(parse_ms),
        last_ms: pick(stats, &["/lastSeenTime"]).and_then(parse_ms),
    })
}

fn trace_filter(query: &ObserveQuery) -> String {
    if !query.expression.is_empty() {
        return query.expression.clone();
    }
    let f = &query.filters;
    let mut terms = Vec::new();
    if !f.text.is_empty() {
        terms.push(format!("root:{}", quoted(&f.text)));
    }
    if !f.service.is_empty() {
        terms.push(format!("+service.name:{}", quoted(&f.service)));
    }
    if !f.environment.is_empty() {
        terms.push(format!(
            "+deployment.environment:{}",
            quoted(&f.environment)
        ));
    }
    if f.only_errors {
        terms.push("/http/status_code:5".into());
    }
    terms.join(" ")
}

fn span(value: &Value, project: &str) -> Span {
    let at = |key: &str| value.get(key).and_then(Value::as_str).and_then(parse_ms_f);
    let start = at("startTime").unwrap_or(0.0);
    let mut attributes = BTreeMap::new();
    for (key, text) in value["labels"].as_object().into_iter().flatten() {
        // The names have dots and slashes, so there is no nesting to flatten.
        flatten(&mut attributes, key, text);
    }
    let label = |names: &[&str]| names.iter().find_map(|n| attributes.get(*n)).cloned();
    let status = label(&[
        "/http/status_code",
        "http.status_code",
        "http.response.status_code",
    ]);
    let failed = status
        .and_then(|s| s.parse::<u16>().ok())
        .is_some_and(|s| s >= 500);
    let error = failed
        || label(&["/error/message", "/error/name", "error.type"]).is_some()
        || label(&["error"]).is_some_and(|e| e == "true");
    Span {
        id: pick(value, &["/spanId"]).unwrap_or("").to_owned(),
        parent_id: pick(value, &["/parentSpanId"])
            .filter(|p| *p != "0")
            .map(str::to_owned),
        name: pick(value, &["/name"]).unwrap_or("").to_owned(),
        service: label(&["service.name", "g.co/gae/app/module", "/component"])
            .unwrap_or_else(|| project.to_owned()),
        start_ms: start,
        duration_ms: at("endTime").map_or(0.0, |end| (end - start).max(0.0)),
        error,
        attributes,
    }
}

fn summary(trace: &Trace) -> Option<TraceSummary> {
    let root = trace
        .spans
        .iter()
        .find(|s| s.parent_id.is_none())
        .or(trace.spans.first())?;
    Some(TraceSummary {
        trace_id: trace.trace_id.clone(),
        name: root.name.clone(),
        service: Some(root.service.clone()),
        start_ms: root.start_ms as u64,
        duration_ms: root.duration_ms,
        error: trace.spans.iter().any(|s| s.error),
        spans: u32::try_from(trace.spans.len()).ok(),
    })
}

/// `id` is a PromQL selector ready to use.
fn metric_item(descriptor: &Value) -> Option<CatalogItem> {
    let kind = pick(descriptor, &["/type"])?;
    if matches!(pick(descriptor, &["/valueType"]), Some("STRING")) {
        return None;
    }
    let mut id = match kind.strip_prefix("prometheus.googleapis.com/") {
        // `name/gauge`, `name/counter`...: only the name is used.
        Some(rest) => rest
            .rsplit_once('/')
            .map_or(rest, |(name, _)| name)
            .to_owned(),
        None => {
            let special = |s: &str| -> String {
                s.chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                    .collect()
            };
            match kind.split_once('/') {
                Some((domain, path)) => format!("{}:{}", special(domain), special(path)),
                None => special(kind),
            }
        }
    };
    if pick(descriptor, &["/valueType"]) == Some("DISTRIBUTION") {
        id.push_str("_count");
    }
    // With more than one type, the query is refused without this label.
    let resources = items(descriptor, "monitoredResourceTypes");
    let label = resources
        .first()
        .and_then(Value::as_str)
        .filter(|_| resources.len() > 1)
        .map(|first| format!("monitored_resource={}", quoted(first)));
    // A Prometheus name may have dots, and then it goes in quotes inside the braces.
    let plain = id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':'));
    id = match (plain, label) {
        (true, None) => id,
        (true, Some(label)) => format!("{id}{{{label}}}"),
        (false, None) => format!("{{{}}}", quoted(&id)),
        (false, Some(label)) => format!("{{{}, {label}}}", quoted(&id)),
    };
    let unit = pick(descriptor, &["/unit"]).map_or(String::new(), |u| format!(" ({u})"));
    Some(CatalogItem {
        id,
        name: pick(descriptor, &["/displayName"])
            .unwrap_or(kind)
            .to_owned(),
        detail: format!("{kind}{unit}"),
        signal: Some(Signal::Metrics),
    })
}

#[async_trait]
impl TelemetrySource for Gcp {
    async fn test(&self) -> Result<SourceInfo> {
        let project = self.project()?;
        let path = format!("v3/projects/{project}/metricDescriptors");
        self.get(MONITORING, &path, &[("pageSize", "1")]).await?;
        Ok(SourceInfo {
            description: format!("Google Cloud {project}"),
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
            Signal::Metrics => {
                self.metrics(query.expression.trim(), range, max_points)
                    .await
            }
            Signal::Logs => self.logs(query, range, limit).await,
            Signal::Errors => self.errors(&query.filters, range, limit).await,
            Signal::Traces => self.traces(query, range, limit).await,
            Signal::Alerts => Err(unsupported()),
        }
    }

    async fn catalog(&self, request: &CatalogRequest) -> Result<Vec<CatalogItem>> {
        let mut found: Vec<CatalogItem> = match request.kind {
            CatalogKind::Accounts => {
                let query = [("query", "state:ACTIVE"), ("pageSize", "200")];
                let projects = self
                    .pages(PROJECTS, "v3/projects:search", &query, "projects", 1000)
                    .await?;
                projects
                    .iter()
                    .filter_map(|p| {
                        let id = pick(p, &["/projectId"])?;
                        Some(CatalogItem {
                            id: id.to_owned(),
                            name: pick(p, &["/displayName"]).unwrap_or(id).to_owned(),
                            detail: id.to_owned(),
                            signal: None,
                        })
                    })
                    .collect()
            }
            // The server already filtered by the type.
            CatalogKind::Metrics => return self.metric_names(request.text.trim()).await,
            CatalogKind::Services => self
                .run_services()
                .await?
                .into_iter()
                .map(|r| CatalogItem {
                    id: r.id,
                    name: r.name,
                    detail: r.detail,
                    signal: None,
                })
                .collect(),
            _ => Vec::new(),
        };
        found.retain(|item| matches(request.text.trim(), item));
        Ok(found)
    }

    async fn resources(&self, _text: &str) -> Result<Vec<Resource>> {
        self.run_services().await
    }

    async fn error(&self, id: &str, range: TimeRange) -> Result<ErrorDetail> {
        let project = self.project()?;
        let path = format!("v1beta1/projects/{project}/events");
        let query = [
            ("groupId", id),
            ("timeRange.period", period(range)),
            ("pageSize", "100"),
        ];
        let answer = self.get(ERRORS, &path, &query).await?;
        // The documentation does not promise an order.
        let (at_ms, event) = items(&answer, "errorEvents")
            .iter()
            .filter_map(|e| Some((pick(e, &["/eventTime"]).and_then(parse_ms)?, e)))
            .filter(|(at, _)| (range.from_ms..=range.to_ms).contains(at))
            .max_by_key(|(at, _)| *at)
            .ok_or_else(|| Error::not_found("an occurrence of the error in the period"))?;
        let stack = pick(event, &["/message"]).unwrap_or("");
        let (kind, message) = headline(stack);
        let mut attributes = BTreeMap::new();
        flatten(&mut attributes, "", &event["context"]);
        flatten(&mut attributes, "service", &event["serviceContext"]);
        Ok(ErrorDetail {
            at_ms,
            kind,
            message,
            service: pick(event, &["/serviceContext/service"]).map(str::to_owned),
            stack: stack.trim().contains('\n').then(|| stack.to_owned()),
            trace_id: None,
            attributes,
            url: Some(format!(
                "https://console.cloud.google.com/errors/{}?project={project}",
                crate::http::segment(id)
            )),
        })
    }

    async fn trace(&self, trace_id: &str, _range: TimeRange) -> Result<Trace> {
        let id = trace_id.to_ascii_lowercase();
        if id.len() != 32 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(Error::invalid("a trace id has 32 hexadecimal digits"));
        }
        let path = format!("v1/projects/{}/traces/{id}", self.project()?);
        Ok(self.read_trace(&self.get(TRACE, &path, &[]).await?))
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

    fn source(server: &Server, cli: Arc<FakeCli>) -> Gcp {
        let options = SourceOptions {
            project_id: "my-project".into(),
            ..SourceOptions::default()
        };
        let config = server.config(SourceKind::Gcp, options);
        Gcp::build(config, Some(server.url()), cli).unwrap()
    }

    fn logged_in() -> Arc<FakeCli> {
        FakeCli::new(vec![(
            "gcloud auth print-access-token",
            Ok("ya29.tok\n".into()),
        )])
    }

    #[tokio::test]
    async fn promql_becomes_series_and_the_token_is_reused() {
        let answer = r#"{"status":"success","data":{"resultType":"matrix","result":[
            {"metric":{"__name__":"up","job":"a"},"values":[[1700000000,"1"],[1700000060,"NaN"]]}]}}"#;
        let path = "POST /v1/projects/my-project/location/global/prometheus/api/v1/query_range";
        let server = Server::start([(path, 200, answer)]).await;
        let cli = logged_in();
        let gcp = source(&server, cli.clone());
        for _ in 0..2 {
            let result = gcp
                .query(&query(Signal::Metrics, "up"), RANGE, 61, 10)
                .await
                .unwrap();
            let QueryResult::Series { series } = result else {
                panic!()
            };
            assert_eq!(series[0].name, "up");
            assert_eq!(series[0].labels["job"], "a");
            assert_eq!(
                series[0].points,
                [(1_700_000_000_000, Some(1.0)), (1_700_000_060_000, None)]
            );
        }
        assert_eq!(cli.ran().len(), 1);
        let request = &server.requests()[0];
        assert_eq!(request.header("authorization"), Some("Bearer ya29.tok"));
        assert_eq!(
            request.body,
            "query=up&start=1700000000&end=1700003600&step=60"
        );
    }

    #[tokio::test]
    async fn a_refused_token_is_renewed_once() {
        let refused =
            r#"{"error":{"code":401,"message":"bad ya29.tok","status":"UNAUTHENTICATED"}}"#;
        let server = Server::start([("GET /v3/", 401, refused)]).await;
        let cli = logged_in();
        let e = source(&server, cli.clone()).test().await.unwrap_err();
        assert_eq!(e.code, ErrorCode::AuthFailed);
        assert!(!e.message.contains("ya29"), "{}", e.message);
        assert_eq!((cli.ran().len(), server.requests().len()), (2, 2));
    }

    #[tokio::test]
    async fn no_cli_and_no_login_are_different() {
        let server = Server::start([]).await;
        for (code, text) in [
            (ErrorCode::Unsupported, "not installed"),
            (ErrorCode::AuthFailed, "gcloud auth login"),
        ] {
            let cli = FakeCli::new(vec![("gcloud", Err(code))]);
            let e = source(&server, cli).test().await.unwrap_err();
            assert_eq!(e.code, code);
            assert!(e.message.contains(text), "{}", e.message);
        }
        assert!(server.requests().is_empty());
    }

    #[test]
    fn options_that_would_become_arguments_are_refused() {
        for (project, account) in [("--x", ""), ("a/../b", ""), ("", "-a"), ("", "a b")] {
            let mut config = SourceConfig {
                source: ObserveSource::default(),
                secret: None,
                channels: None,
            };
            config.source.options.project_id = project.into();
            config.source.options.profile = account.into();
            assert!(Gcp::new(config).is_err(), "{project} {account}");
        }
    }

    #[tokio::test]
    async fn asks_for_the_quota_only_when_needed() {
        let refused = r#"{"error":{"code":403,"message":"The API requires a quota project, which is not set by default."}}"#;
        let server = Server::start([("GET /v3/", 403, refused)]).await;
        let e = source(&server, logged_in()).test().await.unwrap_err();
        assert_eq!(e.code, ErrorCode::PermissionDenied);
        let requests = server.requests();
        assert_eq!(requests[0].header("x-goog-user-project"), None);
        assert_eq!(
            requests[1].header("x-goog-user-project"),
            Some("my-project")
        );
        assert_eq!(requests.len(), 2);
    }

    #[tokio::test]
    async fn reads_logs_with_escaped_filters() {
        let answer = r#"{"entries":[
          {"timestamp":"2023-11-14T22:20:00.5Z","severity":"ERROR","textPayload":"boom\n","logName":"projects/p/logs/stderr",
           "resource":{"type":"cloud_run_revision","labels":{"service_name":"api"}},"trace":"projects/p/traces/abc"},
          {"timestamp":"2023-11-14T22:19:00Z","severity":"CRITICAL","jsonPayload":{"message":"json","user":{"id":7}}},
          {"timestamp":"2023-11-14T22:18:00Z","severity":"DEFAULT","httpRequest":{"requestMethod":"GET","requestUrl":"/x","status":500}}]}"#;
        let server = Server::start([("POST /v2/entries:list", 200, answer)]).await;
        let filters = QueryFilters {
            service: "api\" OR \"".into(),
            text: "a\\b".into(),
            only_errors: true,
            ..QueryFilters::default()
        };
        let gcp = source(&server, logged_in());
        let result = gcp
            .query(&filtered(Signal::Logs, filters), RANGE, 10, 10)
            .await
            .unwrap();
        let QueryResult::Logs { lines } = result else {
            panic!()
        };
        assert_eq!(lines[0].message, "boom");
        assert_eq!(lines[0].service.as_deref(), Some("api"));
        assert_eq!(lines[0].trace_id.as_deref(), Some("abc"));
        assert_eq!(lines[1].level, Some(LogLevel::Fatal));
        assert_eq!(lines[1].attributes["user.id"], "7");
        assert_eq!(
            (lines[2].message.as_str(), lines[2].level),
            ("GET /x 500", None)
        );
        let body: Value = serde_json::from_str(&server.requests()[0].body).unwrap();
        let filter = body["filter"].as_str().unwrap();
        assert!(
            filter.contains(r#"service_name = "api\" OR \"""#),
            "{filter}"
        );
        assert!(
            filter.ends_with("AND severity >= ERROR\nAND \"a\\\\b\""),
            "{filter}"
        );
        assert_eq!(body["resourceNames"][0], "projects/my-project");
    }

    #[tokio::test]
    async fn groups_errors_and_opens_the_latest() {
        let groups = r#"{"errorGroupStats":[{"group":{"groupId":"g1"},"count":"12",
          "firstSeenTime":"2023-11-01T00:00:00Z","lastSeenTime":"2023-11-14T22:30:00Z",
          "representative":{"message":"TypeError: x\n at y","serviceContext":{"service":"api"}}},
          {"group":{"groupId":"old"},"count":"1","lastSeenTime":"2023-11-02T00:00:00Z"}]}"#;
        let events = r#"{"errorEvents":[
          {"eventTime":"2023-11-14T22:20:00Z","message":"TypeError: first"},
          {"eventTime":"2023-11-14T22:30:00Z","message":"TypeError: x\n at y","serviceContext":{"service":"api","version":"v2"},
           "context":{"httpRequest":{"method":"GET","responseStatusCode":500}}},
          {"eventTime":"2023-12-14T22:30:00Z","message":"later"}]}"#;
        let server = Server::start([
            ("GET /v1beta1/projects/my-project/groupStats", 200, groups),
            ("GET /v1beta1/projects/my-project/events", 200, events),
        ])
        .await;
        let gcp = source(&server, logged_in());
        let result = gcp
            .query(&query(Signal::Errors, ""), RANGE, 10, 10)
            .await
            .unwrap();
        let QueryResult::Errors { groups } = result else {
            panic!()
        };
        assert_eq!(groups.len(), 1);
        assert_eq!(
            (groups[0].kind.as_str(), groups[0].count),
            ("TypeError", 12)
        );
        let detail = gcp.error("g1", RANGE).await.unwrap();
        assert_eq!(detail.message, "x");
        assert!(detail.stack.is_some());
        assert_eq!(detail.attributes["httpRequest.responseStatusCode"], "500");
        assert_eq!(detail.attributes["service.version"], "v2");
        assert!(
            server.requests()[0]
                .target
                .contains("timeRange.period=PERIOD_30_DAYS")
        );
    }

    #[tokio::test]
    async fn lists_and_opens_traces() {
        let id = "382d4f4c6b7bb2f4a972559d9085001d";
        let spans = r#"[{"spanId":"2","parentSpanId":"1","name":"db","startTime":"2023-11-14T22:20:00.0015Z","endTime":"2023-11-14T22:20:00.002Z"},
          {"spanId":"1","name":"GET /","startTime":"2023-11-14T22:20:00Z","endTime":"2023-11-14T22:20:01Z",
           "labels":{"/http/status_code":"503","service.name":"api"}}]"#;
        let one = format!(r#"{{"projectId":"p","traceId":"{id}","spans":{spans}}}"#);
        let list = format!(r#"{{"traces":[{one},{{"traceId":"0"}}]}}"#);
        let get = format!("GET /v1/projects/my-project/traces/{id}");
        let server = Server::start([
            (get.as_str(), 200, one.as_str()),
            ("GET /v1/projects/my-project/traces?", 200, list.as_str()),
        ])
        .await;
        let gcp = source(&server, logged_in());
        let trace = gcp.trace(id, RANGE).await.unwrap();
        assert_eq!(trace.spans[0].service, "api");
        assert!(trace.spans[0].error);
        assert_eq!(trace.spans[1].parent_id.as_deref(), Some("1"));
        assert_eq!(trace.spans[1].duration_ms, 0.5);
        let result = gcp
            .query(&query(Signal::Traces, ""), RANGE, 10, 10)
            .await
            .unwrap();
        let QueryResult::Traces { traces } = result else {
            panic!()
        };
        assert_eq!(traces.len(), 1);
        assert_eq!(
            (traces[0].name.as_str(), traces[0].duration_ms),
            ("GET /", 1000.0)
        );
        assert!(gcp.trace("../x", RANGE).await.is_err());
    }

    #[tokio::test]
    async fn fills_the_pickers() {
        let metrics = r#"{"metricDescriptors":[
          {"type":"compute.googleapis.com/instance/cpu/utilization","valueType":"DOUBLE","unit":"10^2.%","displayName":"CPU"},
          {"type":"run.googleapis.com/request_latencies","valueType":"DISTRIBUTION","monitoredResourceTypes":["cloud_run_revision","x"]},
          {"type":"prometheus.googleapis.com/http_requests_total/counter","valueType":"DOUBLE"},
          {"type":"prometheus.googleapis.com/http.requests/gauge","valueType":"DOUBLE"}]}"#;
        let services = r#"{"items":[{"metadata":{"name":"api","labels":{"cloud.googleapis.com/location":"us-east1"}}}]}"#;
        let server = Server::start([
            (
                "GET /v3/projects:search",
                200,
                r#"{"projects":[{"projectId":"p-1","displayName":"One"},{"projectId":"q-2"}]}"#,
            ),
            (
                "GET /v3/projects/my-project/metricDescriptors",
                200,
                metrics,
            ),
            (
                "GET /apis/serving.knative.dev/v1/namespaces/my-project/services",
                200,
                services,
            ),
        ])
        .await;
        let gcp = source(&server, logged_in());
        let ask = async |kind, text: &str| {
            let request = CatalogRequest {
                kind,
                text: text.into(),
                data_source: String::new(),
            };
            let found = gcp.catalog(&request).await.unwrap();
            found.into_iter().map(|i| i.id).collect::<Vec<_>>()
        };
        assert_eq!(ask(CatalogKind::Accounts, "one").await, ["p-1"]);
        assert_eq!(
            ask(CatalogKind::Metrics, "").await,
            [
                "compute_googleapis_com:instance_cpu_utilization",
                "run_googleapis_com:request_latencies_count{monitored_resource=\"cloud_run_revision\"}",
                "http_requests_total",
                "{\"http.requests\"}",
            ]
        );
        let resources = gcp.resources("").await.unwrap();
        assert_eq!(
            (resources[0].id.as_str(), resources[0].detail.as_str()),
            ("api", "Cloud Run us-east1")
        );
    }
}
