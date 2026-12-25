use super::prometheus::{get, open, text_map};
use crate::http::Http;
use crate::source::unsupported;
use crate::{SourceConfig, TelemetrySource};
use async_trait::async_trait;
use hostdeck_core::Result;
use hostdeck_core::observe::*;
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

pub struct Alertmanager {
    http: Http,
}

impl Alertmanager {
    pub fn new(config: SourceConfig) -> Result<Self> {
        Ok(Self {
            http: open(&config)?.with_header("x-scope-orgid", &config.source.options.org_id)?,
        })
    }
}

#[async_trait]
impl TelemetrySource for Alertmanager {
    async fn test(&self) -> Result<SourceInfo> {
        let status = get(&self.http, "api/v2/status", &[]).await?;
        let version = status["versionInfo"]["version"]
            .as_str()
            .unwrap_or_default();
        Ok(SourceInfo {
            description: format!("Alertmanager {version}").trim_end().to_owned(),
        })
    }

    async fn query(
        &self,
        query: &ObserveQuery,
        _range: TimeRange,
        _max_points: u32,
        limit: u32,
    ) -> Result<QueryResult> {
        if query.signal != Signal::Alerts {
            return Err(unsupported());
        }
        let answer = get(&self.http, "api/v2/alerts", &[]).await?;
        Ok(QueryResult::Alerts {
            alerts: filter_alerts(parse_alerts(&answer), &query.filters, limit),
        })
    }
}

/// Answer of `/api/v2/alerts`, which Grafana also offers.
pub(crate) fn parse_alerts(answer: &Value) -> Vec<Alert> {
    answer
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| parse_alert(a, "startsAt"))
        .collect()
}

pub(crate) fn parse_alert(alert: &Value, since: &str) -> Alert {
    let labels = text_map(&alert["labels"]);
    let annotation = |name: &str| {
        alert["annotations"][name]
            .as_str()
            .filter(|text| !text.is_empty())
    };
    Alert {
        name: labels.get("alertname").cloned().unwrap_or_default(),
        severity: ["severity", "level", "priority"]
            .iter()
            .find_map(|key| labels.get(*key))
            .map_or(Severity::Warning, |text| severity(text)),
        since_ms: alert[since].as_str().and_then(rfc3339_ms),
        summary: ["summary", "message", "description"]
            .iter()
            .find_map(|name| annotation(name))
            .unwrap_or_default()
            .to_owned(),
        // By a silence, by another alert or by the time of day: none of them notifies.
        silenced: alert["status"]["state"] == "suppressed",
        url: alert["generatorURL"]
            .as_str()
            .filter(|url| url.starts_with("http://") || url.starts_with("https://"))
            .map(str::to_owned),
        labels,
    }
}

fn severity(text: &str) -> Severity {
    match text.trim().to_ascii_lowercase().as_str() {
        "critical" | "crit" | "page" | "error" | "high" | "fatal" | "emergency" | "disaster"
        | "p0" | "p1" => Severity::Critical,
        "info" | "information" | "informational" | "notice" | "debug" | "none" | "low" | "p4"
        | "p5" => Severity::Info,
        _ => Severity::Warning,
    }
}

fn rfc3339_ms(text: &str) -> Option<u64> {
    let at = OffsetDateTime::parse(text, &Rfc3339).ok()?;
    u64::try_from(at.unix_timestamp_nanos() / 1_000_000).ok()
}

/// The most serious and then the most recent first.
pub(crate) fn filter_alerts(
    mut alerts: Vec<Alert>,
    filters: &QueryFilters,
    limit: u32,
) -> Vec<Alert> {
    const SERVICE: [&str; 4] = ["service_name", "service", "app", "job"];
    const ENVIRONMENT: [&str; 4] = [
        "deployment_environment_name",
        "deployment_environment",
        "environment",
        "env",
    ];
    let labelled = |alert: &Alert, keys: &[&str], value: &str| {
        value.is_empty()
            || keys
                .iter()
                .any(|key| alert.labels.get(*key).is_some_and(|v| v == value))
    };
    let text = filters.text.to_lowercase();
    alerts.retain(|alert| {
        labelled(alert, &SERVICE, &filters.service)
            && labelled(alert, &ENVIRONMENT, &filters.environment)
            && (!filters.only_errors || alert.severity == Severity::Critical)
            && [&alert.name, &alert.summary]
                .into_iter()
                .chain(alert.labels.values())
                .any(|t| t.to_lowercase().contains(&text))
    });
    alerts.sort_by_key(|a| {
        let rank = match a.severity {
            Severity::Critical => 0,
            Severity::Warning => 1,
            Severity::Info => 2,
        };
        (a.silenced, rank, std::cmp::Reverse(a.since_ms))
    });
    alerts.truncate(limit as usize);
    alerts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Server;
    use hostdeck_core::ErrorCode;

    const ALERTS: &str = r#"[
      {"labels":{"alertname":"Quiet","severity":"critical"},"annotations":{},
       "startsAt":"2026-01-01T00:00:00Z","status":{"state":"suppressed","silencedBy":["1"]}},
      {"labels":{"alertname":"Slow","service":"api"},"annotations":{"description":"p99"},
       "startsAt":"2026-01-01T00:00:00Z","status":{"state":"active"},"generatorURL":"javascript:x"},
      {"labels":{"alertname":"Down","severity":"critical","env":"prod"},"annotations":{"summary":"gone"},
       "startsAt":"2026-01-01T03:00:00+03:00","status":{"state":"active"},"generatorURL":"http://p/g"}]"#;

    async fn ask(status: u16, body: &str, filters: QueryFilters) -> Result<Vec<Alert>> {
        let server = Server::start([("GET /api/v2/alerts", status, body)]).await;
        let config = server.config(SourceKind::Alertmanager, SourceOptions::default());
        let query = ObserveQuery {
            signal: Signal::Alerts,
            filters,
            ..ObserveQuery::default()
        };
        let result = Alertmanager::new(config)?
            .query(&query, TimeRange::default(), 10, 10)
            .await?;
        match result {
            QueryResult::Alerts { alerts } => Ok(alerts),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn reads_and_sorts_the_alerts() {
        let alerts = ask(200, ALERTS, QueryFilters::default()).await.unwrap();
        let names: Vec<_> = alerts.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Down", "Slow", "Quiet"]);
        assert_eq!(alerts[0].since_ms, Some(1_767_225_600_000));
        assert_eq!(alerts[0].url.as_deref(), Some("http://p/g"));
        assert_eq!(alerts[1].severity, Severity::Warning);
        assert_eq!((alerts[1].summary.as_str(), &alerts[1].url), ("p99", &None));
        assert!(alerts[2].silenced && !alerts[0].silenced);
    }

    #[tokio::test]
    async fn filters_empty_and_errors() {
        let only = |filters| async { ask(200, ALERTS, filters).await.unwrap().len() };
        let service = QueryFilters {
            service: "api".into(),
            ..QueryFilters::default()
        };
        assert_eq!(only(service).await, 1);
        let text = QueryFilters {
            text: "GONE".into(),
            environment: "prod".into(),
            only_errors: true,
            ..QueryFilters::default()
        };
        assert_eq!(only(text).await, 1);
        assert!(
            ask(200, "[]", QueryFilters::default())
                .await
                .unwrap()
                .is_empty()
        );
        let e = ask(500, r#""storage is down""#, QueryFilters::default())
            .await
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::Network);
        assert!(e.message.contains("storage is down"), "{}", e.message);
    }

    #[tokio::test]
    async fn the_test_says_the_version() {
        let server = Server::start([(
            "GET /api/v2/status",
            200,
            r#"{"versionInfo":{"version":"0.35.1"}}"#,
        )])
        .await;
        let config = server.config(SourceKind::Alertmanager, SourceOptions::default());
        let source = Alertmanager::new(config).unwrap();
        assert_eq!(
            source.test().await.unwrap().description,
            "Alertmanager 0.35.1"
        );
        let metrics = source
            .query(&ObserveQuery::default(), TimeRange::default(), 1, 1)
            .await;
        assert_eq!(metrics.unwrap_err().code, ErrorCode::Unsupported);
    }
}
