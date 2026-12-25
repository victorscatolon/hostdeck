//! Azure, with the login of `az`. An expression is KQL for the Log Analytics workspace or, when it
//! starts with the id of a resource, a query of its Azure Monitor metrics:
//!
//! ```text
//! /subscriptions/<id>/resourceGroups/<group>/providers/Microsoft.Compute/virtualMachines/<name>
//! metric: Percentage CPU
//! aggregation: average
//! ```
//!
//! `namespace` and `filter` are optional, and so is `aggregation` (average).
use super::cloud::*;
use crate::http::segment;
use crate::source::unsupported;
use crate::{SourceConfig, TelemetrySource};
use async_trait::async_trait;
use hostdeck_core::observe::*;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

const LOGS: &str = "https://api.loganalytics.azure.com";
const MANAGEMENT: &str = "https://management.azure.com";
/// `az` promises at least this much when it does not say when the token expires.
const SHORTEST_TOKEN_MS: u64 = 5 * 60_000;
const DAY_MS: u64 = 86_400_000;
const MAX_PAGES: usize = 10;

pub struct Azure {
    hosts: Hosts,
    cli: Arc<dyn Cli>,
    logs_token: Cache<Secret>,
    management_token: Cache<Secret>,
    subscription: String,
    workspace: String,
    tenant: String,
}

/// First table of an answer, with the values as text.
struct Table {
    columns: Vec<String>,
    kinds: Vec<String>,
    rows: Vec<Row>,
    partial: bool,
}

impl Table {
    fn read(answer: &Value) -> Result<Self> {
        let table = &answer["tables"][0];
        let column = |key: &str| -> Vec<String> {
            items(table, "columns")
                .iter()
                .map(|c| pick(c, &[key]).unwrap_or("").to_owned())
                .collect()
        };
        let rows: Vec<Row> = items(table, "rows")
            .iter()
            .filter_map(Value::as_array)
            .map(|row| row.iter().map(cell).collect())
            .collect();
        let failure = answer.get("error").filter(|e| !e.is_null());
        if let Some(error) = failure
            && rows.is_empty()
        {
            let reason = pick(error, &["/details/0/message", "/message"]).unwrap_or("no message");
            return Err(Error::invalid(format!(
                "the query failed: {}",
                clip(reason)
            )));
        }
        Ok(Self {
            columns: column("/name"),
            kinds: column("/type"),
            rows,
            partial: failure.is_some(),
        })
    }

    fn of_kind(&self, kinds: &[&str]) -> Vec<usize> {
        (0..self.kinds.len())
            .filter(|i| kinds.contains(&self.kinds[*i].as_str()))
            .collect()
    }

    /// Value that is not empty.
    fn get<'a>(&self, row: &'a Row, name: &str) -> Option<&'a str> {
        let at = self.columns.iter().position(|c| c == name)?;
        row.get(at)?.as_deref().filter(|v| !v.is_empty())
    }

    fn number(&self, row: &Row, name: &str) -> f64 {
        self.get(row, name)
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0)
    }

    fn text(&self, row: &Row, name: &str) -> String {
        self.get(row, name).unwrap_or("").to_owned()
    }

    fn rest(&self, row: &Row, except: &[&str]) -> BTreeMap<String, String> {
        let pairs = self.columns.iter().zip(row);
        pairs
            .filter(|(name, _)| !except.contains(&name.as_str()))
            .filter_map(|(name, value)| Some((name.clone(), clip(value.as_deref()?))))
            .filter(|(_, value)| !value.is_empty())
            .collect()
    }

    fn limited(mut self, limit: u32) -> QueryResult {
        let limit = limit.max(1) as usize;
        let truncated = self.partial || self.rows.len() > limit;
        self.rows.truncate(limit);
        QueryResult::Table {
            columns: self.columns,
            rows: self.rows,
            truncated,
        }
    }
}

fn cell(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

impl Azure {
    pub fn new(config: SourceConfig) -> Result<Self> {
        Self::build(config, None, system_cli())
    }

    fn build(config: SourceConfig, base: Option<String>, cli: Arc<dyn Cli>) -> Result<Self> {
        let o = &config.source.options;
        let (subscription, workspace, tenant) = (
            o.subscription_id.clone(),
            o.workspace_id.clone(),
            o.profile.clone(),
        );
        for (what, value, extra) in [
            ("subscription", &subscription, "-"),
            ("workspace", &workspace, "-"),
            ("tenant", &tenant, "-."),
        ] {
            if !value.is_empty() {
                checked(what, value, extra)?;
            }
        }
        Ok(Self {
            hosts: Hosts::new(config, base),
            cli,
            logs_token: Cache::default(),
            management_token: Cache::default(),
            subscription,
            workspace,
            tenant,
        })
    }

    async fn call(
        &self,
        base: &'static str,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Value> {
        let http = self.hosts.get(base)?;
        let cache = if base == LOGS {
            &self.logs_token
        } else {
            &self.management_token
        };
        let bytes = body
            .map(serde_json::to_vec)
            .transpose()?
            .unwrap_or_default();
        let mut renewed = false;
        loop {
            let token = cache.get(|| self.load_token(base)).await?;
            let mut headers = bearer(&token)?;
            if body.is_some() {
                headers.insert("content-type", sensitive("application/json")?);
            }
            let answer = http
                .send(method.clone(), path, query, headers, bytes.clone())
                .await?;
            if answer.status == StatusCode::UNAUTHORIZED && !renewed {
                renewed = true;
                cache.forget(&token).await;
                continue;
            }
            return outcome(&http, &answer, &token);
        }
    }

    async fn load_token(&self, resource: &str) -> Result<(Secret, u64)> {
        let mut args = vec![
            "account",
            "get-access-token",
            "--output",
            "json",
            "--resource",
            resource,
        ];
        if !self.tenant.is_empty() {
            args.extend(["--tenant", &self.tenant]);
        }
        let out = login(self.cli.as_ref(), "az", &args, "az login").await?;
        #[derive(serde::Deserialize)]
        struct Token {
            #[serde(rename = "accessToken")]
            value: Secret,
            /// Seconds; old versions only have a local date without the time zone.
            expires_on: Option<Value>,
        }
        let token: Token = serde_json::from_str(&out).map_err(|_| {
            Error::new(
                ErrorCode::AuthFailed,
                "az did not give a token: run `az login`",
            )
        })?;
        let expires = token.expires_on.as_ref().map_or(0, count) * 1000;
        let expires = if expires == 0 {
            now_ms() + SHORTEST_TOKEN_MS
        } else {
            expires
        };
        Ok((token.value, expires))
    }

    async fn kql(&self, query: &str, range: TimeRange) -> Result<Table> {
        if self.workspace.is_empty() {
            return Err(Error::invalid("choose a Log Analytics workspace"));
        }
        let path = format!("v1/workspaces/{}/query", self.workspace);
        let body = json!({ "query": query, "timespan": span_of(range) });
        Table::read(
            &self
                .call(LOGS, Method::POST, &path, &[], Some(&body))
                .await?,
        )
    }

    /// Items of a list of the management API.
    async fn list(&self, path: &str, version: &str) -> Result<Vec<Value>> {
        let mut found = Vec::new();
        let mut page = self
            .call(
                MANAGEMENT,
                Method::GET,
                path,
                &[("api-version", version)],
                None,
            )
            .await?;
        for _ in 1..MAX_PAGES {
            found.extend_from_slice(items(&page, "value"));
            // A whole address; the HTTP client refuses one of another server.
            let Some(next) = pick(&page, &["/nextLink"]) else {
                return Ok(found);
            };
            page = self.call(MANAGEMENT, Method::GET, next, &[], None).await?;
        }
        found.extend_from_slice(items(&page, "value"));
        Ok(found)
    }

    async fn metrics(
        &self,
        query: &MetricQuery<'_>,
        range: TimeRange,
        max_points: u32,
    ) -> Result<QueryResult> {
        let path = format!("{}/providers/Microsoft.Insights/metrics", query.resource);
        let timespan = span_of(range);
        let mut params = vec![
            ("api-version", "2023-10-01"),
            ("metricnames", query.metric),
            ("aggregation", query.aggregation.as_str()),
            ("timespan", &timespan),
            ("interval", grain(range.step_secs(max_points))),
            // Not every metric has every interval.
            ("AutoAdjustTimegrain", "true"),
        ];
        if !query.namespace.is_empty() {
            params.push(("metricnamespace", query.namespace));
        }
        if !query.filter.is_empty() {
            params.push(("$filter", query.filter));
        }
        let answer = self
            .call(MANAGEMENT, Method::GET, &path, &params, None)
            .await?;
        let mut series = Vec::new();
        for metric in items(&answer, "value") {
            let reason = pick(metric, &["/errorMessage"]);
            if let Some(reason) = reason.filter(|_| items(metric, "timeseries").is_empty()) {
                return Err(Error::invalid(format!(
                    "the metric failed: {}",
                    clip(reason)
                )));
            }
            series.extend(metric_series(metric, &query.aggregation));
        }
        Ok(QueryResult::Series { series })
    }

    /// Metrics the applications sent. The ones of the platform depend on a resource, so they are
    /// written by hand.
    async fn metric_names(&self) -> Result<Vec<CatalogItem>> {
        let query = "AppMetrics | where isnotempty(Name) \
                     | summarize Samples = count() by Name | top 500 by Samples desc";
        let table = self.kql(query, last_day()).await?;
        let metrics = table.rows.iter().filter_map(|row| {
            let name = table.get(row, "Name")?;
            Some(CatalogItem {
                id: format!(
                    "AppMetrics | where Name == {} | summarize Average = sum(Sum) / sum(ItemCount) \
                     by bin(TimeGenerated, 5m), AppRoleName",
                    quoted(name)
                ),
                name: name.to_owned(),
                detail: "Application Insights".into(),
                signal: Some(Signal::Metrics),
            })
        });
        Ok(metrics.collect())
    }

    async fn roles(&self) -> Result<Vec<Resource>> {
        let query = "AppRequests | where isnotempty(AppRoleName) \
                     | summarize Requests = sum(ItemCount) by AppRoleName | top 500 by Requests desc";
        let table = self.kql(query, last_day()).await?;
        let roles = table.rows.iter().filter_map(|row| {
            let name = table.get(row, "AppRoleName")?;
            Some(Resource {
                id: name.to_owned(),
                name: name.to_owned(),
                kind: ResourceKind::Application,
                detail: "Application Insights".into(),
                ..Resource::default()
            })
        });
        Ok(roles.collect())
    }
}

fn last_day() -> TimeRange {
    let now = now_ms();
    TimeRange {
        from_ms: now.saturating_sub(DAY_MS),
        to_ms: now,
    }
}

fn span_of(range: TimeRange) -> String {
    format!("{}/{}", iso(range.from_ms), iso(range.to_ms))
}

struct MetricQuery<'a> {
    resource: String,
    metric: &'a str,
    aggregation: String,
    namespace: &'a str,
    filter: &'a str,
}

impl<'a> MetricQuery<'a> {
    /// `None` when the expression is KQL.
    fn parse(expression: &'a str) -> Result<Option<Self>> {
        let mut lines = expression.lines().map(str::trim).filter(|l| !l.is_empty());
        let resource = lines.next().unwrap_or("");
        if !resource.to_ascii_lowercase().starts_with("/subscriptions/") {
            return Ok(None);
        }
        let parts: Vec<_> = resource.split('/').filter(|p| !p.is_empty()).collect();
        if parts.iter().any(|p| matches!(*p, "." | "..")) {
            return Err(Error::invalid("invalid resource id"));
        }
        let mut query = Self {
            resource: parts
                .iter()
                .map(|p| segment(p))
                .collect::<Vec<_>>()
                .join("/"),
            metric: "",
            aggregation: "average".into(),
            namespace: "",
            filter: "",
        };
        for line in lines {
            let (key, value) = line.split_once(':').ok_or_else(|| {
                Error::invalid("after the resource, write lines such as `metric: name`")
            })?;
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "metric" => query.metric = value,
                "aggregation" => query.aggregation = value.to_ascii_lowercase(),
                "namespace" => query.namespace = value,
                "filter" => query.filter = value,
                other => return Err(Error::invalid(format!("unknown field `{other}`"))),
            }
        }
        if query.metric.is_empty() {
            return Err(Error::invalid("write the metric in a line `metric: name`"));
        }
        let known = ["average", "minimum", "maximum", "total", "count"];
        if !known.contains(&query.aggregation.as_str()) {
            return Err(Error::invalid(format!(
                "the aggregation is one of {}",
                known.join(", ")
            )));
        }
        Ok(Some(query))
    }
}

/// Smallest interval of Azure Monitor that fits.
fn grain(step_secs: u64) -> &'static str {
    [
        (60, "PT1M"),
        (300, "PT5M"),
        (900, "PT15M"),
        (1800, "PT30M"),
        (3600, "PT1H"),
        (21_600, "PT6H"),
        (43_200, "PT12H"),
    ]
    .iter()
    .find(|(secs, _)| step_secs <= *secs)
    .map_or("P1D", |(_, name)| name)
}

fn metric_series(metric: &Value, aggregation: &str) -> Vec<Series> {
    let title = pick(metric, &["/name/localizedValue", "/name/value"]).unwrap_or("metric");
    let (unit, scale) = match pick(metric, &["/unit"]).unwrap_or("") {
        "Count" => (Unit::Count, 1.0),
        "Bytes" => (Unit::Bytes, 1.0),
        "Seconds" => (Unit::Seconds, 1.0),
        "MilliSeconds" => (Unit::Milliseconds, 1.0),
        "CountPerSecond" => (Unit::PerSecond, 1.0),
        "BytesPerSecond" => (Unit::BytesPerSecond, 1.0),
        "BitsPerSecond" => (Unit::BytesPerSecond, 0.125),
        "Percent" => (Unit::Percent, 1.0),
        _ => (Unit::None, 1.0),
    };
    items(metric, "timeseries")
        .iter()
        .map(|entry| {
            let labels: BTreeMap<String, String> = items(entry, "metadatavalues")
                .iter()
                .filter_map(|m| Some((pick(m, &["/name/value"])?.to_owned(), cell(&m["value"])?)))
                .collect();
            let group = labels.values().cloned().collect::<Vec<_>>().join(", ");
            let points = items(entry, "data").iter().filter_map(|p| {
                let at = pick(p, &["/timeStamp"]).and_then(parse_ms)?;
                Some((
                    at,
                    p.get(aggregation)
                        .and_then(Value::as_f64)
                        .map(|v| v * scale),
                ))
            });
            Series {
                name: if group.is_empty() {
                    title.to_owned()
                } else {
                    format!("{title} {group}")
                },
                labels,
                unit,
                points: points.collect(),
            }
        })
        .collect()
}

/// `where` clauses for the filters that mean the same in every table of Application Insights.
fn common_filters(f: &QueryFilters) -> String {
    let mut out = String::new();
    if !f.service.is_empty() {
        out += &format!(" | where AppRoleName == {}", quoted(&f.service));
    }
    if !f.environment.is_empty() {
        let value = quoted(&f.environment);
        out += &format!(
            " | where tostring(Properties[\"deployment.environment\"]) =~ {value} \
             or tostring(Properties[\"AspNetCoreEnvironment\"]) =~ {value}"
        );
    }
    if !f.trace_id.is_empty() {
        out += &format!(" | where OperationId == {}", quoted(&f.trace_id));
    }
    out
}

/// Type and message that every row of `AppExceptions` has, one way or another.
const EXCEPTION: &str = " | extend Kind = coalesce(ExceptionType, OuterType, InnermostType, \"Error\"), \
     Text = coalesce(OuterMessage, Message, InnermostMessage)";

fn log_query(f: &QueryFilters, limit: u32) -> String {
    let mut query = "union AppTraces, AppExceptions \
         | extend Message = coalesce(Message, OuterMessage, InnermostMessage), \
         SeverityLevel = iff(Type == \"AppExceptions\" and isnull(SeverityLevel), 3, SeverityLevel)"
        .to_owned();
    query += &common_filters(f);
    if f.only_errors {
        query += " | where SeverityLevel >= 3";
    }
    if !f.text.is_empty() {
        query += &format!(" | where Message contains {}", quoted(&f.text));
    }
    query
        + &format!(
            " | top {limit} by TimeGenerated desc \
         | project TimeGenerated, SeverityLevel, Message, AppRoleName, OperationId, OperationName, \
         AppRoleInstance, Properties"
        )
}

fn error_query(f: &QueryFilters, limit: u32) -> String {
    let mut query = format!("AppExceptions{}{EXCEPTION}", common_filters(f));
    if !f.text.is_empty() {
        let text = quoted(&f.text);
        query += &format!(" | where Text contains {text} or Kind contains {text}");
    }
    query
        + &format!(
            " | summarize Count = sum(ItemCount), First = min(TimeGenerated), \
         arg_max(TimeGenerated, Kind, Text) by ProblemId, AppRoleName | top {limit} by Count desc"
        )
}

fn trace_query(f: &QueryFilters, limit: u32) -> String {
    let mut query = format!("AppRequests{}", common_filters(f));
    if !f.text.is_empty() {
        query += &format!(" | where Name contains {}", quoted(&f.text));
    }
    query += " | where isnotempty(OperationId) | summarize Failed = countif(Success == false), \
              arg_min(TimeGenerated, Name, AppRoleName, DurationMs) by OperationId";
    if f.only_errors {
        query += " | where Failed > 0";
    }
    query + &format!(" | top {limit} by TimeGenerated desc")
}

/// 0 to 4 in Application Insights.
fn severity(text: &str) -> Option<LogLevel> {
    Some(match text {
        "0" => LogLevel::Debug,
        "1" => LogLevel::Info,
        "2" => LogLevel::Warn,
        "3" => LogLevel::Error,
        "4" => LogLevel::Fatal,
        other => return level(other),
    })
}

/// Log lines when the table looks like one; any other stays a table.
fn log_lines(table: &Table) -> Option<Vec<LogLine>> {
    let time = *table.of_kind(&["datetime"]).first()?;
    let names = [
        "Message",
        "LogMessage",
        "LogEntry",
        "SyslogMessage",
        "ResultDescription",
        "Text",
    ];
    let message = names
        .iter()
        .find(|n| table.columns.iter().any(|c| c == *n))?;
    let levels = ["SeverityLevel", "LogLevel", "Level"];
    let level = levels
        .iter()
        .find(|n| table.columns.iter().any(|c| c == *n));
    let time_name = table.columns[time].as_str();
    let except = [
        time_name,
        message,
        level.unwrap_or(&""),
        "AppRoleName",
        "OperationId",
        "Properties",
    ];
    let line = |row: &Row| {
        let mut attributes = table.rest(row, &except);
        if let Some(Ok(properties)) = table.get(row, "Properties").map(serde_json::from_str) {
            flatten(&mut attributes, "", &properties);
        }
        LogLine {
            at_ms: row[time].as_deref().and_then(parse_ms).unwrap_or(0),
            level: level.and_then(|l| table.get(row, l)).and_then(severity),
            message: table.text(row, message),
            service: table.get(row, "AppRoleName").map(str::to_owned),
            trace_id: table.get(row, "OperationId").map(str::to_owned),
            attributes,
        }
    };
    Some(table.rows.iter().map(line).collect())
}

/// `Details` is a list of exceptions, each with a raw or a parsed stack.
fn stack(details: &str) -> Option<String> {
    let details: Value = serde_json::from_str(details).ok()?;
    let mut out = String::new();
    for exception in details.as_array()? {
        let kind = pick(exception, &["/type"]).unwrap_or("");
        let message = pick(exception, &["/message"]).unwrap_or("");
        out += &format!("{kind}: {message}\n");
        if let Some(raw) = pick(exception, &["/rawStack"]) {
            out += raw.trim_end();
            out.push('\n');
        }
        for frame in items(exception, "parsedStack") {
            let method = pick(frame, &["/method"]).unwrap_or("?");
            out += &format!("   at {method}");
            if let Some(file) = pick(frame, &["/fileName"]) {
                out += &format!(" in {file}:{}", count(&frame["line"]));
            }
            out.push('\n');
        }
    }
    let out = out.trim_end();
    (!out.is_empty()).then(|| out.to_owned())
}

#[async_trait]
impl TelemetrySource for Azure {
    async fn test(&self) -> Result<SourceInfo> {
        let description = if self.workspace.is_empty() {
            let found = self.list("subscriptions", "2022-12-01").await?;
            format!("Azure, {} subscriptions", found.len())
        } else {
            let now = now_ms();
            let range = TimeRange {
                from_ms: now - 60_000,
                to_ms: now,
            };
            self.kql("print Ok = 1", range).await?;
            format!("Log Analytics {}", self.workspace)
        };
        Ok(SourceInfo { description })
    }

    async fn query(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        max_points: u32,
        limit: u32,
    ) -> Result<QueryResult> {
        let limit = limit.clamp(1, 10_000);
        let expression = query.expression.trim();
        if query.signal == Signal::Alerts {
            return Err(unsupported());
        }
        if let Some(metric) = MetricQuery::parse(expression)? {
            return self.metrics(&metric, range, max_points).await;
        }
        let text = if !expression.is_empty() {
            expression.to_owned()
        } else {
            match query.signal {
                Signal::Logs => log_query(&query.filters, limit),
                Signal::Errors => error_query(&query.filters, limit),
                Signal::Traces => trace_query(&query.filters, limit),
                _ => return Err(Error::invalid("write a KQL expression")),
            }
        };
        let table = self.kql(&text, range).await?;
        match query.signal {
            Signal::Logs => {
                if let Some(mut lines) = log_lines(&table) {
                    lines.truncate(limit as usize);
                    return Ok(QueryResult::Logs { lines });
                }
            }
            Signal::Metrics => {
                let times = table.of_kind(&["datetime"]);
                let numbers = table.of_kind(&["int", "long", "real", "decimal"]);
                if let (Some(time), false) = (times.first(), numbers.is_empty()) {
                    let series = pivot(&table.columns, &table.rows, *time, &numbers);
                    return Ok(QueryResult::Series { series });
                }
            }
            // With another expression the columns are whatever the user chose.
            Signal::Errors if expression.is_empty() => {
                let groups = table.rows.iter().map(|row| {
                    let role = table.text(row, "AppRoleName");
                    ErrorGroup {
                        id: json!([table.text(row, "ProblemId"), role]).to_string(),
                        kind: table.text(row, "Kind"),
                        message: clip(table.get(row, "Text").unwrap_or("")),
                        service: (!role.is_empty()).then_some(role),
                        count: table.number(row, "Count") as u64,
                        first_ms: table.get(row, "First").and_then(parse_ms),
                        last_ms: table.get(row, "TimeGenerated").and_then(parse_ms),
                    }
                });
                return Ok(QueryResult::Errors {
                    groups: groups.collect(),
                });
            }
            Signal::Traces if expression.is_empty() => {
                let traces = table.rows.iter().map(|row| TraceSummary {
                    trace_id: table.text(row, "OperationId"),
                    name: table.text(row, "Name"),
                    service: table.get(row, "AppRoleName").map(str::to_owned),
                    start_ms: table
                        .get(row, "TimeGenerated")
                        .and_then(parse_ms)
                        .unwrap_or(0),
                    duration_ms: table.number(row, "DurationMs"),
                    error: table.number(row, "Failed") > 0.0,
                    spans: None,
                });
                return Ok(QueryResult::Traces {
                    traces: traces.collect(),
                });
            }
            _ => {}
        }
        Ok(table.limited(limit))
    }

    async fn catalog(&self, request: &CatalogRequest) -> Result<Vec<CatalogItem>> {
        let mut found: Vec<CatalogItem> = match request.kind {
            CatalogKind::Accounts => self
                .list("subscriptions", "2022-12-01")
                .await?
                .iter()
                .filter_map(|s| {
                    let id = pick(s, &["/subscriptionId"])?;
                    Some(CatalogItem {
                        id: id.to_owned(),
                        name: pick(s, &["/displayName"]).unwrap_or(id).to_owned(),
                        detail: pick(s, &["/state"]).unwrap_or("").to_owned(),
                        signal: None,
                    })
                })
                .collect(),
            CatalogKind::Workspaces => {
                if self.subscription.is_empty() {
                    return Err(Error::invalid("choose a subscription first"));
                }
                let path = format!(
                    "subscriptions/{}/providers/Microsoft.OperationalInsights/workspaces",
                    self.subscription
                );
                self.list(&path, "2023-09-01")
                    .await?
                    .iter()
                    .filter_map(|w| {
                        let id = pick(w, &["/properties/customerId"])?;
                        Some(CatalogItem {
                            id: id.to_owned(),
                            name: pick(w, &["/name"]).unwrap_or(id).to_owned(),
                            detail: pick(w, &["/location"]).unwrap_or("").to_owned(),
                            signal: None,
                        })
                    })
                    .collect()
            }
            CatalogKind::Metrics => self.metric_names().await?,
            CatalogKind::Services => self
                .roles()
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
        // Without a workspace the source only has metrics.
        if self.workspace.is_empty() {
            return Ok(Vec::new());
        }
        self.roles().await
    }

    async fn error(&self, id: &str, range: TimeRange) -> Result<ErrorDetail> {
        let (problem, role): (String, String) =
            serde_json::from_str(id).map_err(|_| Error::invalid("invalid error id"))?;
        let query = format!(
            "AppExceptions | where ProblemId == {} and AppRoleName == {}{EXCEPTION} | top 1 by TimeGenerated desc",
            quoted(&problem),
            quoted(&role)
        );
        let table = self.kql(&query, range).await?;
        let row = table
            .rows
            .first()
            .ok_or_else(|| Error::not_found("an occurrence of the error in the period"))?;
        let except = [
            "TimeGenerated",
            "Kind",
            "Text",
            "Message",
            "OuterMessage",
            "AppRoleName",
            "OperationId",
            "Details",
            "Properties",
            "TenantId",
            "IKey",
            "_BilledSize",
            "_IsBillable",
            "Type",
        ];
        let mut attributes = table.rest(row, &except);
        if let Some(Ok(properties)) = table.get(row, "Properties").map(serde_json::from_str) {
            flatten(&mut attributes, "", &properties);
        }
        Ok(ErrorDetail {
            at_ms: table
                .get(row, "TimeGenerated")
                .and_then(parse_ms)
                .unwrap_or(0),
            kind: table.text(row, "Kind"),
            message: table.text(row, "Text"),
            service: (!role.is_empty()).then_some(role),
            stack: table.get(row, "Details").and_then(stack),
            trace_id: table.get(row, "OperationId").map(str::to_owned),
            attributes,
            url: None,
        })
    }

    async fn trace(&self, trace_id: &str, range: TimeRange) -> Result<Trace> {
        let query = format!(
            "union AppRequests, AppDependencies | where OperationId == {} | top {} by TimeGenerated asc \
             | project TimeGenerated, Id, ParentId, Name, AppRoleName, DurationMs, Success, Type, \
             ResultCode, DependencyType, Target, Data, Url",
            quoted(trace_id),
            MAX_SPANS + 1
        );
        // The trace may go over the ends of the period.
        let hour = 3_600_000;
        let range = TimeRange {
            from_ms: range.from_ms.saturating_sub(hour),
            to_ms: range.to_ms + hour,
        };
        let table = self.kql(&query, range).await?;
        if table.rows.is_empty() {
            return Err(Error::not_found("the trace in the period"));
        }
        let except = [
            "TimeGenerated",
            "Id",
            "ParentId",
            "Name",
            "AppRoleName",
            "DurationMs",
            "Success",
        ];
        let spans = table.rows.iter().map(|row| Span {
            id: table.text(row, "Id"),
            parent_id: table.get(row, "ParentId").map(str::to_owned),
            name: table.text(row, "Name"),
            service: table.text(row, "AppRoleName"),
            start_ms: table
                .get(row, "TimeGenerated")
                .and_then(parse_ms_f)
                .unwrap_or(0.0),
            duration_ms: table.number(row, "DurationMs"),
            error: table
                .get(row, "Success")
                .is_some_and(|s| s.eq_ignore_ascii_case("false")),
            attributes: table.rest(row, &except),
        });
        Ok(trace(trace_id, spans.collect(), table.partial, None))
    }

    async fn overview(
        &self,
        service: &str,
        range: TimeRange,
        max_points: u32,
    ) -> Result<ServiceOverview> {
        let step = range.step_secs(max_points.saturating_sub(1)).max(60);
        let query = format!(
            "AppRequests | where AppRoleName == {} | summarize P50 = percentile(DurationMs, 50), \
             P95 = percentile(DurationMs, 95), Requests = sum(ItemCount), \
             Failed = sumif(ItemCount, Success == false) by bin(TimeGenerated, {step}s) \
             | order by TimeGenerated asc",
            quoted(service)
        );
        let table = self.kql(&query, range).await?;
        let series = |name: &str, unit: Unit, value: &dyn Fn(&Row) -> f64| {
            let points = table.rows.iter().filter_map(|row| {
                let at = table.get(row, "TimeGenerated").and_then(parse_ms)?;
                Some((at, Some(value(row)).filter(|v| v.is_finite())))
            });
            Series {
                name: name.into(),
                unit,
                points: points.collect(),
                ..Series::default()
            }
        };
        let ms = Unit::Milliseconds;
        Ok(ServiceOverview {
            latency: vec![
                series("p50", ms, &|r| table.number(r, "P50")),
                series("p95", ms, &|r| table.number(r, "P95")),
            ],
            throughput: vec![series("requests", Unit::PerMinute, &|r| {
                table.number(r, "Requests") * 60.0 / step as f64
            })],
            error_rate: vec![series("errors", Unit::Percent, &|r| {
                100.0 * table.number(r, "Failed") / table.number(r, "Requests")
            })],
            url: None,
        })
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
    const QUERY: &str = "POST /v1/workspaces/w-1/query";

    fn source(server: &Server, cli: Arc<FakeCli>) -> Azure {
        let options = SourceOptions {
            subscription_id: "sub-1".into(),
            workspace_id: "w-1".into(),
            profile: "contoso.example".into(),
            ..SourceOptions::default()
        };
        let config = server.config(SourceKind::Azure, options);
        Azure::build(config, Some(server.url()), cli).unwrap()
    }

    fn logged_in() -> Arc<FakeCli> {
        let token = format!(
            r#"{{"accessToken":"eyJ.tok","expiresOn":"2099-01-01 00:00:00.000000","expires_on":{},"tokenType":"Bearer"}}"#,
            now_ms() / 1000 + 3600
        );
        FakeCli::new(vec![("az account get-access-token", Ok(token))])
    }

    fn table(columns: &[(&str, &str)], rows: Value) -> String {
        let columns: Vec<_> = columns
            .iter()
            .map(|(n, t)| json!({"name": n, "type": t}))
            .collect();
        json!({"tables": [{"name": "PrimaryResult", "columns": columns, "rows": rows}]}).to_string()
    }

    async fn sent(server: &Server) -> String {
        let requests = server.requests();
        let body: Value = serde_json::from_str(&requests.last().unwrap().body).unwrap();
        body["query"].as_str().unwrap().to_owned()
    }

    #[tokio::test]
    async fn kql_becomes_series_or_a_table() {
        let columns = [
            ("TimeGenerated", "datetime"),
            ("Role", "string"),
            ("Avg", "real"),
        ];
        let rows = json!([
            ["2023-11-14T22:14:00Z", "api", 2.5],
            ["2023-11-14T22:13:00Z", "api", null],
            ["2023-11-14T22:13:00Z", "web", 1]
        ]);
        let timed = table(&columns, rows);
        let plain = table(
            &[("Category", "string"), ("count_", "long")],
            json!([["A", 3], ["B", 2]]),
        );
        let server = Server::start([
            ("POST /v1/workspaces/w-1/query | bin(", 200, timed.as_str()),
            (QUERY, 200, plain.as_str()),
        ])
        .await;
        let cli = logged_in();
        let azure = source(&server, cli.clone());
        let expression = "T | summarize avg(x) by bin(TimeGenerated, 1m), Role";
        let result = azure
            .query(&query(Signal::Metrics, expression), RANGE, 60, 10)
            .await
            .unwrap();
        let QueryResult::Series { series } = result else {
            panic!()
        };
        assert_eq!(series.len(), 2);
        assert_eq!(series[0].name, "api");
        assert_eq!(series[0].points[0].1, None);
        assert_eq!(series[0].points[1].1, Some(2.5));
        let result = azure
            .query(&query(Signal::Metrics, "T | count"), RANGE, 60, 1)
            .await
            .unwrap();
        let QueryResult::Table {
            rows, truncated, ..
        } = result
        else {
            panic!()
        };
        assert_eq!(rows, [[Some("A".to_owned()), Some("3".to_owned())]]);
        assert!(truncated);
        let resource = "--resource https://api.loganalytics.azure.com --tenant contoso.example";
        assert_eq!(
            cli.ran(),
            [format!(
                "az account get-access-token --output json {resource}"
            )]
        );
        let body: Value = serde_json::from_str(&server.requests()[0].body).unwrap();
        assert_eq!(
            body["timespan"],
            "2023-11-14T22:13:20Z/2023-11-14T23:13:20Z"
        );
    }

    #[tokio::test]
    async fn a_partial_error_without_rows_is_an_error() {
        let answer = r#"{"tables":[{"name":"PrimaryResult","columns":[],"rows":[]}],
          "error":{"code":"PartialError","message":"There were some errors","details":[{"message":"too much memory"}]}}"#;
        let server = Server::start([(QUERY, 200, answer)]).await;
        let e = source(&server, logged_in()).test().await.unwrap_err();
        assert!(e.message.contains("too much memory"), "{}", e.message);
    }

    #[tokio::test]
    async fn logs_have_level_trace_and_escaped_filters() {
        let columns = [
            ("TimeGenerated", "datetime"),
            ("SeverityLevel", "int"),
            ("Message", "string"),
            ("AppRoleName", "string"),
            ("OperationId", "string"),
            ("Properties", "dynamic"),
        ];
        let rows = json!([[
            "2023-11-14T22:14:00Z",
            3,
            "boom",
            "api",
            "op1",
            "{\"a\":\"b\"}"
        ]]);
        let answer = table(&columns, rows);
        let server = Server::start([(QUERY, 200, answer.as_str())]).await;
        let azure = source(&server, logged_in());
        let filters = QueryFilters {
            service: "a\" | drop".into(),
            text: "x\\".into(),
            only_errors: true,
            ..QueryFilters::default()
        };
        let result = azure
            .query(&filtered(Signal::Logs, filters), RANGE, 60, 50)
            .await
            .unwrap();
        let QueryResult::Logs { lines } = result else {
            panic!()
        };
        assert_eq!(
            (lines[0].level, lines[0].message.as_str()),
            (Some(LogLevel::Error), "boom")
        );
        assert_eq!(lines[0].trace_id.as_deref(), Some("op1"));
        assert_eq!(lines[0].attributes["a"], "b");
        let sent = sent(&server).await;
        assert!(sent.contains(r#"AppRoleName == "a\" | drop""#), "{sent}");
        assert!(
            sent.contains(r#"Message contains "x\\" | top 50"#),
            "{sent}"
        );
    }

    #[tokio::test]
    async fn groups_errors_and_opens_one() {
        let columns = [
            ("ProblemId", "string"),
            ("AppRoleName", "string"),
            ("Count", "long"),
            ("First", "datetime"),
            ("TimeGenerated", "datetime"),
            ("Kind", "string"),
            ("Text", "string"),
        ];
        let rows = json!([[
            "p\"1",
            "api",
            4,
            "2023-11-14T22:14:00Z",
            "2023-11-14T22:20:00Z",
            "E",
            "bad"
        ]]);
        let groups = table(&columns, rows);
        let details = r#"[{"type":"E","message":"bad","parsedStack":[{"method":"A.B","fileName":"a.cs","line":7}]}]"#;
        let columns = [
            ("TimeGenerated", "datetime"),
            ("Kind", "string"),
            ("Text", "string"),
            ("OperationId", "string"),
            ("Details", "dynamic"),
        ];
        let one = table(
            &columns,
            json!([["2023-11-14T22:20:00Z", "E", "bad", "op1", details]]),
        );
        let server = Server::start([
            (
                "POST /v1/workspaces/w-1/query | summarize",
                200,
                groups.as_str(),
            ),
            (QUERY, 200, one.as_str()),
        ])
        .await;
        let azure = source(&server, logged_in());
        let result = azure
            .query(&query(Signal::Errors, ""), RANGE, 60, 10)
            .await
            .unwrap();
        let QueryResult::Errors { groups } = result else {
            panic!()
        };
        assert_eq!((groups[0].count, groups[0].kind.as_str()), (4, "E"));
        let detail = azure.error(&groups[0].id, RANGE).await.unwrap();
        assert_eq!(detail.stack.as_deref(), Some("E: bad\n   at A.B in a.cs:7"));
        assert_eq!(detail.trace_id.as_deref(), Some("op1"));
        let sent = sent(&server).await;
        assert!(
            sent.contains(r#"ProblemId == "p\"1" and AppRoleName == "api""#),
            "{sent}"
        );
        assert!(azure.error("garbage", RANGE).await.is_err());
    }

    #[tokio::test]
    async fn opens_a_trace_and_an_application() {
        let columns = [
            ("TimeGenerated", "datetime"),
            ("Id", "string"),
            ("ParentId", "string"),
            ("Name", "string"),
            ("AppRoleName", "string"),
            ("DurationMs", "real"),
            ("Success", "bool"),
            ("Target", "string"),
        ];
        let rows = json!([
            [
                "2023-11-14T22:14:00Z",
                "r",
                "op1",
                "GET /",
                "api",
                20.5,
                false,
                null
            ],
            [
                "2023-11-14T22:14:00.0051234Z",
                "d",
                "r",
                "SELECT",
                "api",
                3,
                true,
                "db"
            ]
        ]);
        let spans = table(&columns, rows);
        let columns = [
            ("TimeGenerated", "datetime"),
            ("P50", "real"),
            ("P95", "real"),
            ("Requests", "long"),
            ("Failed", "long"),
        ];
        let golden = table(
            &columns,
            json!([["2023-11-14T22:14:00Z", 10, 90.5, 120, 30]]),
        );
        let server = Server::start([
            ("POST /v1/workspaces/w-1/query | union", 200, spans.as_str()),
            (QUERY, 200, golden.as_str()),
        ])
        .await;
        let azure = source(&server, logged_in());
        let trace = azure.trace("op1", RANGE).await.unwrap();
        assert_eq!(trace.spans[0].parent_id, None);
        assert!(trace.spans[0].error && !trace.spans[1].error);
        assert_eq!(trace.spans[1].parent_id.as_deref(), Some("r"));
        assert_eq!(trace.spans[1].attributes["Target"], "db");
        let overview = azure.overview("api", RANGE, 61).await.unwrap();
        assert_eq!(overview.latency[1].points[0].1, Some(90.5));
        assert_eq!(overview.throughput[0].points[0].1, Some(120.0));
        assert_eq!(overview.error_rate[0].points[0].1, Some(25.0));
    }

    #[tokio::test]
    async fn reads_the_metrics_of_a_resource() {
        let answer = r#"{"interval":"PT1M","value":[{"name":{"value":"Percentage CPU","localizedValue":"Percentage CPU"},
          "unit":"Percent","timeseries":[{"metadatavalues":[],"data":[
            {"timeStamp":"2023-11-14T22:14:00Z","average":12.5},{"timeStamp":"2023-11-14T22:15:00Z"}]}],"errorCode":"Success"}]}"#;
        let path = "GET /subscriptions/s/resourceGroups/my%20rg/providers/Microsoft.Compute/virtualMachines/vm/providers/Microsoft.Insights/metrics?";
        let server = Server::start([(path, 200, answer)]).await;
        let azure = source(&server, logged_in());
        let resource =
            "/subscriptions/s/resourceGroups/my rg/providers/Microsoft.Compute/virtualMachines/vm";
        let expression = format!("{resource}\nmetric: Percentage CPU\n");
        let result = azure
            .query(&query(Signal::Metrics, &expression), RANGE, 60, 10)
            .await
            .unwrap();
        let QueryResult::Series { series } = result else {
            panic!()
        };
        assert_eq!(
            (series[0].unit, series[0].points[0].1),
            (Unit::Percent, Some(12.5))
        );
        assert_eq!(series[0].points[1].1, None);
        assert!(server.requests()[0].target.contains("interval=PT1M"));
        for bad in [
            "",
            "metric: a\naggregation: median",
            "color: red",
            "metric: a\n--",
        ] {
            assert!(
                MetricQuery::parse(&format!("{resource}\n{bad}")).is_err(),
                "{bad}"
            );
        }
        assert!(MetricQuery::parse("/subscriptions/../x\nmetric: a").is_err());
        assert!(MetricQuery::parse("AppRequests | count").unwrap().is_none());
    }

    #[tokio::test]
    async fn fills_the_pickers() {
        let names = table(&[("Name", "string")], json!([["queue \"a\""]]));
        let workspaces = r#"{"value":[{"properties":{"customerId":"guid-1"},"name":"logs","location":"eastus"}]}"#;
        let server = Server::start([
            (
                "GET /subscriptions?",
                200,
                r#"{"value":[{"subscriptionId":"s1","displayName":"Prod","state":"Enabled"}]}"#,
            ),
            (
                "GET /subscriptions/sub-1/providers/Microsoft.OperationalInsights/workspaces?",
                200,
                workspaces,
            ),
            (QUERY, 200, names.as_str()),
        ])
        .await;
        let cli = logged_in();
        let azure = source(&server, cli.clone());
        for (kind, id) in [
            (CatalogKind::Accounts, "s1"),
            (CatalogKind::Workspaces, "guid-1"),
        ] {
            let request = CatalogRequest {
                kind,
                text: String::new(),
                data_source: String::new(),
            };
            assert_eq!(azure.catalog(&request).await.unwrap()[0].id, id);
        }
        let request = CatalogRequest {
            kind: CatalogKind::Metrics,
            text: "QUEUE".into(),
            data_source: String::new(),
        };
        // The id runs as it is.
        let item = &azure.catalog(&request).await.unwrap()[0];
        assert_eq!(item.name, "queue \"a\"");
        assert!(
            item.id
                .starts_with(r#"AppMetrics | where Name == "queue \"a\"" | summarize"#)
        );
        assert_eq!(cli.ran().len(), 2);
        assert!(cli.ran()[0].contains("--resource https://management.azure.com "));
    }
}
