use crate::connectors as c;
use crate::http::{Auth, HttpOptions};
use async_trait::async_trait;
use portopus_core::observe::*;
use portopus_core::ssh::SshChannels;
use portopus_core::{Error, ErrorCode, Result, Secret};
use std::sync::Arc;

/// A saved source with its secret in hand.
#[derive(Clone)]
pub struct SourceConfig {
    pub source: ObserveSource,
    pub secret: Option<Secret>,
    /// Present when the requests go through an SSH host.
    pub channels: Option<Arc<dyn SshChannels>>,
}

impl SourceConfig {
    /// Address, route and certificates of the source.
    pub(crate) fn http_options(&self, base: impl Into<String>, auth: Auth) -> HttpOptions {
        HttpOptions {
            channels: self.channels.clone(),
            ca_cert_path: self.source.ca_cert_path.clone(),
            allow_plain_http: self.source.allow_plain_http,
            ..HttpOptions::new(base, auth)
        }
    }
}

/// What a connector does. Dropping a future cancels the request. What a source does not offer keeps
/// the default, which answers `Unsupported` and must match `capabilities`.
#[async_trait]
pub trait TelemetrySource: Send + Sync {
    /// Checks the address and the credentials.
    async fn test(&self) -> Result<SourceInfo>;

    async fn query(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        max_points: u32,
        limit: u32,
    ) -> Result<QueryResult>;

    /// Options of the pickers. A kind the source does not have is an empty list.
    async fn catalog(&self, _request: &CatalogRequest) -> Result<Vec<CatalogItem>> {
        Ok(Vec::new())
    }

    /// `resources` needs the text, because the source has too many items to bring them all.
    fn searches_by_text(&self) -> bool {
        false
    }

    /// Everything with a name, for the command palette. The caller filters by name, so the text only
    /// matters to a source with `searches_by_text`.
    async fn resources(&self, _text: &str) -> Result<Vec<Resource>> {
        Ok(Vec::new())
    }

    /// `id` is `ErrorGroup::id`; the most recent occurrence in the period.
    async fn error(&self, _id: &str, _range: TimeRange) -> Result<ErrorDetail> {
        Err(unsupported())
    }

    async fn trace(&self, _trace_id: &str, _range: TimeRange) -> Result<Trace> {
        Err(unsupported())
    }

    /// `service` is `Resource::id`.
    async fn overview(
        &self,
        _service: &str,
        _range: TimeRange,
        _max_points: u32,
    ) -> Result<ServiceOverview> {
        Err(unsupported())
    }
}

pub fn unsupported() -> Error {
    Error::new(ErrorCode::Unsupported, "the source does not offer this")
}

pub fn connect(config: SourceConfig) -> Result<Arc<dyn TelemetrySource>> {
    Ok(match config.source.kind {
        SourceKind::Prometheus => Arc::new(c::prometheus::Prometheus::new(config)?),
        SourceKind::Grafana => Arc::new(c::grafana::Grafana::new(config)?),
        SourceKind::Loki => Arc::new(c::loki::Loki::new(config)?),
        SourceKind::Alertmanager => Arc::new(c::alertmanager::Alertmanager::new(config)?),
        SourceKind::Signoz => Arc::new(c::signoz::Signoz::new(config)?),
        SourceKind::NewRelic => Arc::new(c::newrelic::NewRelic::new(config)?),
        SourceKind::Gcp => Arc::new(c::gcp::Gcp::new(config)?),
        SourceKind::Azure => Arc::new(c::azure::Azure::new(config)?),
        SourceKind::Aws => Arc::new(c::aws::Aws::new(config)?),
        SourceKind::HttpCheck => Arc::new(c::http_check::HttpCheck::new(config)?),
        SourceKind::HttpJson => Arc::new(c::http_json::HttpJson::new(config)?),
    })
}

pub fn capabilities(kind: SourceKind) -> Capabilities {
    use Signal::*;
    type Languages = &'static [(Signal, &'static str)];
    let (signals, languages, trace, services): (&[Signal], Languages, _, _) = match kind {
        SourceKind::Prometheus => (&[Metrics, Alerts], &[(Metrics, "PromQL")], false, false),
        // The language is the one of the data source chosen in the query.
        SourceKind::Grafana => (
            &[Metrics, Logs, Alerts, Traces],
            &[(Metrics, "Grafana"), (Logs, "Grafana"), (Traces, "Grafana")],
            true,
            false,
        ),
        SourceKind::Loki => (
            &[Metrics, Logs],
            &[(Metrics, "LogQL"), (Logs, "LogQL")],
            false,
            false,
        ),
        SourceKind::Alertmanager => (&[Alerts], &[], false, false),
        SourceKind::Signoz => (
            &[Metrics, Logs, Errors, Traces, Alerts],
            &[(Metrics, "PromQL"), (Logs, "SigNoz"), (Traces, "SigNoz")],
            true,
            true,
        ),
        SourceKind::NewRelic => (
            &[Metrics, Logs, Errors, Traces, Alerts],
            &[
                (Metrics, "NRQL"),
                (Logs, "NRQL"),
                (Errors, "NRQL"),
                (Traces, "NRQL"),
            ],
            true,
            true,
        ),
        SourceKind::Gcp => (
            &[Metrics, Logs, Errors, Traces],
            &[
                (Metrics, "PromQL"),
                (Logs, "Cloud Logging"),
                (Traces, "Cloud Trace"),
            ],
            true,
            false,
        ),
        SourceKind::Azure => (
            &[Metrics, Logs, Errors, Traces],
            &[
                (Metrics, "KQL"),
                (Logs, "KQL"),
                (Errors, "KQL"),
                (Traces, "KQL"),
            ],
            true,
            true,
        ),
        SourceKind::Aws => (
            &[Metrics, Logs, Errors, Traces, Alerts],
            &[
                (Metrics, "CloudWatch"),
                (Logs, "Logs Insights"),
                (Errors, "Logs Insights"),
                (Traces, "X-Ray"),
            ],
            true,
            false,
        ),
        SourceKind::HttpCheck | SourceKind::HttpJson => (&[Metrics], &[], false, false),
    };
    Capabilities {
        signals: signals.to_vec(),
        languages: languages
            .iter()
            .map(|(signal, name)| (*signal, (*name).to_owned()))
            .collect(),
        trace,
        services,
    }
}

/// Of a host read over SSH.
pub fn host_capabilities() -> Capabilities {
    Capabilities {
        signals: vec![Signal::Metrics, Signal::Logs, Signal::Errors],
        ..Capabilities::default()
    }
}

/// Of a saved database.
pub fn database_capabilities() -> Capabilities {
    Capabilities {
        signals: vec![Signal::Metrics],
        languages: [(Signal::Metrics, "SQL".to_owned())].into(),
        ..Capabilities::default()
    }
}
