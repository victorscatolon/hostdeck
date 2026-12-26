//! Observability: saved sources, dashboards and the format every connector answers in.
use crate::model::Environment;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SourceKind {
    #[default]
    Prometheus,
    Grafana,
    Signoz,
    NewRelic,
    Loki,
    Alertmanager,
    Gcp,
    Azure,
    Aws,
    /// Address checked from this computer or through a host.
    HttpCheck,
    /// Any JSON API: `options.json_path` picks the value.
    HttpJson,
}

impl SourceKind {
    pub const ALL: [Self; 11] = [
        Self::Prometheus,
        Self::Grafana,
        Self::Signoz,
        Self::NewRelic,
        Self::Loki,
        Self::Alertmanager,
        Self::Gcp,
        Self::Azure,
        Self::Aws,
        Self::HttpCheck,
        Self::HttpJson,
    ];
}

/// Fields only some kinds use. Nothing here is secret.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct SourceOptions {
    /// New Relic: "us" or "eu". AWS: region.
    pub region: String,
    /// New Relic account.
    pub account_id: String,
    /// Google Cloud project.
    pub project_id: String,
    pub subscription_id: String,
    /// Log Analytics workspace (its customer id, a GUID).
    pub workspace_id: String,
    /// AWS CLI profile, Google Cloud account or Azure tenant. Empty is the CLI's current one.
    pub profile: String,
    /// `X-Scope-OrgID` of Loki, Mimir and compatible; `X-Grafana-Org-Id` in Grafana.
    pub org_id: String,
    /// Dotted path of the value, such as `data.queue.0.size`.
    pub json_path: String,
}

/// A tool outside Portopus that is queried, never written to.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ObserveSource {
    pub id: String,
    pub name: String,
    pub kind: SourceKind,
    pub url: String,
    /// SSH host the requests go through.
    pub host_id: Option<String>,
    /// With a username, the secret is a password (basic); without it, a token.
    pub username: String,
    pub secret_id: Option<String>,
    pub ca_cert_path: Option<String>,
    /// The user accepted sending the token over plain HTTP.
    pub allow_plain_http: bool,
    pub environment: Environment,
    pub options: SourceOptions,
}

/// Where a query goes: a saved source, or a host or database that is already in Portopus.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum SourceRef {
    Source { source_id: String },
    Host { host_id: String },
    Database { connection_id: String },
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Signal {
    #[default]
    Metrics,
    Logs,
    Errors,
    Traces,
    Alerts,
}

/// Filters that mean the same in every source; each connector translates them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct QueryFilters {
    pub service: String,
    pub environment: String,
    pub text: String,
    pub only_errors: bool,
    pub trace_id: String,
}

/// What to read. `expression` wins over `preset`, and both over the filters alone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ObserveQuery {
    pub signal: Signal,
    /// In the language of the source: PromQL, LogQL, NRQL, KQL, SQL...
    pub expression: String,
    /// Ready-made query of the source, from its catalog.
    pub preset: String,
    /// Grafana: uid of the data source.
    pub data_source: String,
    pub filters: QueryFilters,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TimeRange {
    pub from_ms: u64,
    pub to_ms: u64,
}

impl TimeRange {
    pub fn seconds(self) -> u64 {
        (self.to_ms.saturating_sub(self.from_ms) / 1000).max(1)
    }

    /// Interval between points, in seconds, so as not to go over `max_points`.
    pub fn step_secs(self, max_points: u32) -> u64 {
        self.seconds().div_ceil(u64::from(max_points.max(1))).max(1)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct QueryRequest {
    pub source: SourceRef,
    pub query: ObserveQuery,
    pub range: TimeRange,
    /// Points per series.
    pub max_points: u32,
    /// Rows, log lines, groups or traces.
    pub limit: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Series {
    pub name: String,
    pub labels: BTreeMap<String, String>,
    pub unit: Unit,
    /// Moment in milliseconds and value; `null` is a gap.
    pub points: Vec<(u64, Option<f64>)>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Unit {
    #[default]
    None,
    /// 0 to 100.
    Percent,
    Bytes,
    BytesPerSecond,
    Milliseconds,
    Seconds,
    PerSecond,
    PerMinute,
    Count,
    Days,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum LogLevel {
    Trace,
    Debug,
    #[default]
    Info,
    Warn,
    Error,
    Fatal,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LogLine {
    pub at_ms: u64,
    /// `None` when the source does not say.
    pub level: Option<LogLevel>,
    pub message: String,
    pub service: Option<String>,
    pub trace_id: Option<String>,
    pub attributes: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Severity {
    Info,
    #[default]
    Warning,
    Critical,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Alert {
    pub name: String,
    pub severity: Severity,
    pub since_ms: Option<u64>,
    pub summary: String,
    pub silenced: bool,
    pub labels: BTreeMap<String, String>,
    pub url: Option<String>,
}

/// Errors with the same type and message.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ErrorGroup {
    /// Opaque; goes back to the connector to open the details.
    pub id: String,
    pub kind: String,
    pub message: String,
    pub service: Option<String>,
    pub count: u64,
    pub first_ms: Option<u64>,
    pub last_ms: Option<u64>,
}

/// One occurrence of a group.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ErrorDetail {
    pub at_ms: u64,
    pub kind: String,
    pub message: String,
    pub service: Option<String>,
    pub stack: Option<String>,
    pub trace_id: Option<String>,
    pub attributes: BTreeMap<String, String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TraceSummary {
    pub trace_id: String,
    pub name: String,
    pub service: Option<String>,
    pub start_ms: u64,
    pub duration_ms: f64,
    pub error: bool,
    pub spans: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Span {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub service: String,
    /// Fractions of a millisecond matter in a short span.
    pub start_ms: f64,
    pub duration_ms: f64,
    pub error: bool,
    pub attributes: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Trace {
    pub trace_id: String,
    pub spans: Vec<Span>,
    /// There were more spans than the limit.
    pub truncated: bool,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum QueryResult {
    Series {
        series: Vec<Series>,
    },
    /// Values as text, like in the databases.
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<Option<String>>>,
        truncated: bool,
    },
    Logs {
        lines: Vec<LogLine>,
    },
    Alerts {
        alerts: Vec<Alert>,
    },
    Errors {
        groups: Vec<ErrorGroup>,
    },
    Traces {
        traces: Vec<TraceSummary>,
    },
}

/// What a source can answer; the UI hides the rest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Capabilities {
    pub signals: Vec<Signal>,
    /// Name of the language of `ObserveQuery::expression` for each signal. Without one, the signal
    /// only has filters and presets.
    pub languages: BTreeMap<Signal, String>,
    /// Opens a trace by id.
    pub trace: bool,
    /// Has a summary per application.
    pub services: bool,
}

/// Capabilities of everything that can be queried.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AllCapabilities {
    pub sources: BTreeMap<SourceKind, Capabilities>,
    pub host: Capabilities,
    pub database: Capabilities,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SourceInfo {
    /// Product and version, or the account that answered.
    pub description: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CatalogKind {
    Metrics,
    /// Data sources of Grafana.
    DataSources,
    /// Ready-made queries. The names of those of Portopus are translated by the UI from the id.
    Presets,
    Services,
    Environments,
    /// New Relic accounts, Google Cloud projects, Azure subscriptions, AWS profiles.
    Accounts,
    /// Log Analytics workspaces.
    Workspaces,
    Regions,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CatalogRequest {
    pub kind: CatalogKind,
    pub text: String,
    /// Grafana: uid of the data source.
    pub data_source: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CatalogItem {
    pub id: String,
    pub name: String,
    pub detail: String,
    /// Preset: what it answers.
    pub signal: Option<Signal>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ResourceKind {
    /// Has a page: `TelemetrySource::overview` answers for it.
    #[default]
    Application,
    Dashboard,
    Container,
    /// systemd unit.
    Unit,
    /// Cloud resource without a page of its own.
    Resource,
}

/// Something with a name that exists in a source; feeds the command palette.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Resource {
    /// Value of `QueryFilters::service` for an application, container or unit.
    pub id: String,
    pub name: String,
    pub kind: ResourceKind,
    /// Account, project or state.
    pub detail: String,
    pub environment: String,
    /// Page in the tool itself.
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FoundResource {
    pub source: SourceRef,
    pub source_name: String,
    /// `None` for a host.
    pub source_kind: Option<SourceKind>,
    pub resource: Resource,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SearchResult {
    pub found: Vec<FoundResource>,
    pub failures: Vec<SearchFailure>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SearchFailure {
    pub source_name: String,
    pub error: crate::Error,
}

/// Golden signals of an application, each with one or more series.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ServiceOverview {
    /// Milliseconds.
    pub latency: Vec<Series>,
    /// Requests per minute.
    pub throughput: Vec<Series>,
    /// Percent of the requests.
    pub error_rate: Vec<Series>,
    pub url: Option<String>,
}

/// Short state of a connected host, shown on the deck. Percentages from 0 to 100.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HostSummary {
    pub cpu: Option<f64>,
    pub memory: Option<f64>,
    /// The fullest file system.
    pub disk: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Dashboard {
    pub id: String,
    pub name: String,
    pub favorite: bool,
    /// Last N minutes.
    pub range_minutes: u32,
    /// 0 only refreshes on request.
    pub refresh_secs: u32,
    /// `$name` in expressions and filters.
    pub variables: Vec<DashboardVariable>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct DashboardVariable {
    pub name: String,
    pub value: String,
    /// Suggestions; any other value can be typed.
    pub choices: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum WidgetKind {
    #[default]
    Series,
    Number,
    Table,
    Logs,
    Alerts,
    Errors,
    Traces,
}

/// A record of its own, so that editing two widgets on two devices does not conflict.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Widget {
    pub id: String,
    pub dashboard_id: String,
    pub title: String,
    pub kind: WidgetKind,
    /// `None` after importing, until the user picks one.
    pub source: Option<SourceRef>,
    /// Name and kind the source had when it was exported.
    pub source_hint: String,
    pub query: ObserveQuery,
    /// Host opened from the widget.
    pub host_id: Option<String>,
    /// Imported SQL: does not run until the user reviews it.
    pub needs_review: bool,
    /// Cells of a grid of 12 columns.
    pub place: WidgetPlace,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct WidgetPlace {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Application kept at hand, with the host it runs on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ServiceLink {
    pub id: String,
    pub name: String,
    pub source_id: String,
    /// `Resource::id`.
    pub service: String,
    pub environment: String,
    pub host_id: Option<String>,
    pub favorite: bool,
}
