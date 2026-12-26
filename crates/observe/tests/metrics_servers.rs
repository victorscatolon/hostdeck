//! Prometheus, Alertmanager, Loki and Grafana for real. Start them with
//! `docker compose -f docker/compose.yml up -d prometheus alertmanager loki grafana`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use portopus_core::observe::*;
use portopus_core::{ErrorCode, Secret};
use portopus_observe::http::{Auth, Http, HttpOptions};
use portopus_observe::{SourceConfig, TelemetrySource, connect};
use reqwest::Method;
use serde_json::{Value, json};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const PROMETHEUS: &str = "http://127.0.0.1:49090";
const ALERTMANAGER: &str = "http://127.0.0.1:49093";
const LOKI: &str = "http://127.0.0.1:43100";
const GRAFANA: &str = "http://127.0.0.1:43000";

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn last_minutes(minutes: u64) -> TimeRange {
    let now = now_ms();
    TimeRange {
        from_ms: now - minutes * 60_000,
        // The clock of the containers may be slightly ahead.
        to_ms: now + 5_000,
    }
}

fn open(kind: SourceKind, url: &str, token: Option<&str>) -> Arc<dyn TelemetrySource> {
    connect(SourceConfig {
        source: ObserveSource {
            kind,
            url: url.into(),
            ..ObserveSource::default()
        },
        secret: token.map(Secret::new),
        channels: None,
    })
    .unwrap()
}

fn ask(signal: Signal, expression: &str) -> ObserveQuery {
    ObserveQuery {
        signal,
        expression: expression.into(),
        ..ObserveQuery::default()
    }
}

fn catalog(kind: CatalogKind, text: &str) -> CatalogRequest {
    CatalogRequest {
        kind,
        text: text.into(),
        data_source: String::new(),
    }
}

/// Scrapes, rules and ingestion take a while after the containers start.
async fn eventually<T, F: Future<Output = Option<T>>>(what: &str, attempt: impl Fn() -> F) -> T {
    for _ in 0..60 {
        if let Some(value) = attempt().await {
            return value;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    panic!("{what} did not arrive");
}

async fn series(source: &dyn TelemetrySource, query: &ObserveQuery) -> Vec<Series> {
    match source.query(query, last_minutes(5), 60, 100).await.unwrap() {
        QueryResult::Series { series } => series,
        other => panic!("{other:?}"),
    }
}

async fn logs(source: &dyn TelemetrySource, query: &ObserveQuery) -> Vec<LogLine> {
    match source.query(query, last_minutes(5), 60, 100).await.unwrap() {
        QueryResult::Logs { lines } => lines,
        other => panic!("{other:?}"),
    }
}

async fn alert(source: &dyn TelemetrySource, name: &str) -> Alert {
    let query = ask(Signal::Alerts, "");
    eventually(name, || async {
        match source
            .query(&query, last_minutes(5), 60, 100)
            .await
            .unwrap()
        {
            QueryResult::Alerts { alerts } => alerts.into_iter().find(|a| a.name == name),
            other => panic!("{other:?}"),
        }
    })
    .await
}

fn api(url: &str, auth: Auth) -> Http {
    Http::new(HttpOptions::new(url, auth)).unwrap()
}

/// Four lines of a service of its own, with levels and a trace.
async fn send_logs(service: &str) {
    let at = |n: u64| (now_ms() * 1_000_000 + n).to_string();
    let body = json!({"streams": [{
        "stream": {"service_name": service, "env": "test"},
        "values": [
            [at(1), "level=info msg=\"started (50%)\""],
            [at(2), "level=error msg=\"it broke\"", {"trace_id": "0af7651916cd43dd8448eb211c80319c"}],
            [at(3), "ERROR written in capitals"],
            [at(4), "nothing to see"],
        ],
    }]});
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("content-type", "application/json".parse().unwrap());
    let sent = api(LOKI, Auth::None)
        .send(
            Method::POST,
            "loki/api/v1/push",
            &[],
            headers,
            serde_json::to_vec(&body).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sent.status, 204, "{:?}", sent.body);
}

/// The same questions to Loki directly and through Grafana.
async fn check_logs(source: &dyn TelemetrySource, service: &str, data_source: &str) {
    let with = |change: fn(&mut QueryFilters)| {
        let mut query = ask(Signal::Logs, "");
        query.filters.service = service.into();
        change(&mut query.filters);
        query
    };
    let all = with(|_| {});
    let lines = eventually("the logs", || async {
        Some(logs(source, &all).await).filter(|lines| lines.len() == 4)
    })
    .await;
    let messages: Vec<_> = lines.iter().map(|l| l.message.as_str()).collect();
    assert_eq!(messages[0], "nothing to see");
    assert!(messages[3].contains("started"), "{messages:?}");
    assert_eq!(lines[2].level, Some(LogLevel::Error));
    assert_eq!(lines[0].service.as_deref(), Some(service));
    assert_eq!(
        lines[2].trace_id.as_deref(),
        Some("0af7651916cd43dd8448eb211c80319c")
    );

    let text = logs(source, &with(|f| f.text = "STARTED (50%)".into())).await;
    assert_eq!(text.len(), 1);
    let errors = logs(source, &with(|f| f.only_errors = true)).await;
    assert_eq!(errors.len(), 2, "{errors:?}");
    let trace = with(|f| f.trace_id = "0af7651916cd43dd8448eb211c80319c".into());
    assert_eq!(logs(source, &trace).await.len(), 1);
    let environment = with(|f| f.environment = "other".into());
    assert!(logs(source, &environment).await.is_empty());
    let hostile = with(|f| f.text = "\"} | \\ `\n{".into());
    assert!(logs(source, &hostile).await.is_empty());

    let mut count = with(|_| {});
    count.signal = Signal::Metrics;
    count.data_source = data_source.into();
    assert!(!series(source, &count).await.is_empty());
    let e = source
        .query(&ask(Signal::Logs, "{bad"), last_minutes(5), 60, 10)
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidInput);
    assert!(e.message.contains("parse error"), "{}", e.message);
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn prometheus() {
    let source = open(SourceKind::Prometheus, PROMETHEUS, None);
    let info = source.test().await.unwrap();
    assert!(info.description.starts_with("Prometheus 3."), "{info:?}");
    let up = eventually("both targets", || async {
        let up = series(source.as_ref(), &ask(Signal::Metrics, "up == 1")).await;
        Some(up).filter(|up| up.len() == 2)
    })
    .await;
    assert!(up.iter().all(|s| s.points.len() <= 62));
    assert!(up[0].name.contains("job=alertmanager"), "{}", up[0].name);
    let nan = series(source.as_ref(), &ask(Signal::Metrics, "vector(0) / 0")).await;
    assert!(nan[0].points.iter().all(|(_, v)| v.is_none()));
    assert!(
        series(source.as_ref(), &ask(Signal::Metrics, "nothing_here"))
            .await
            .is_empty()
    );
    let e = source
        .query(&ask(Signal::Metrics, "up{"), last_minutes(5), 60, 10)
        .await
        .unwrap_err();
    assert!(e.message.contains("parse error"), "{}", e.message);
    // More points than the server accepts.
    let fine = source
        .query(
            &ask(Signal::Metrics, "up"),
            last_minutes(60 * 24),
            50_000,
            10,
        )
        .await;
    assert!(fine.is_ok(), "{fine:?}");

    let found = source
        .catalog(&catalog(CatalogKind::Metrics, "HEAD_series"))
        .await
        .unwrap();
    let metric = found.iter().find(|m| m.id == "prometheus_tsdb_head_series");
    assert!(metric.is_some(), "{found:?}");
    let none = source
        .catalog(&catalog(CatalogKind::Metrics, "\"}.*"))
        .await;
    assert!(none.unwrap().is_empty());
    let firing = alert(source.as_ref(), "AlwaysFiring").await;
    assert_eq!(firing.severity, Severity::Critical);
    assert!(firing.since_ms.is_some());
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn alertmanager() {
    let source = open(SourceKind::Alertmanager, ALERTMANAGER, None);
    let info = source.test().await.unwrap();
    assert!(info.description.starts_with("Alertmanager 0."), "{info:?}");
    let firing = alert(source.as_ref(), "AlwaysFiring").await;
    assert_eq!(firing.severity, Severity::Critical);
    assert_eq!(firing.summary, "Alert of the tests");
    assert_eq!(firing.labels["team"], "deck");
    assert!(!firing.silenced && firing.url.is_some());
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn loki() {
    let service = format!("direct-{}", now_ms());
    send_logs(&service).await;
    let source = open(SourceKind::Loki, LOKI, None);
    let info = source.test().await.unwrap();
    assert!(info.description.starts_with("Loki 3."), "{info:?}");
    check_logs(source.as_ref(), &service, "").await;
    let services = source
        .catalog(&catalog(CatalogKind::Services, &service))
        .await
        .unwrap();
    assert_eq!(services.len(), 1);
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn grafana_with_a_viewer_token() {
    let admin = Auth::Basic {
        username: "admin".into(),
        password: Secret::new("portopus-test"),
    };
    let admin = api(GRAFANA, admin);
    let name = format!("viewer-{}", now_ms());
    let account = json!({"name": name, "role": "Viewer"});
    let account: Value = eventually("Grafana", || async {
        admin.post("api/serviceaccounts", &account).await.ok()
    })
    .await;
    let path = format!("api/serviceaccounts/{}", account["id"]);
    let token = admin
        .post(&format!("{path}/tokens"), &json!({"name": name}))
        .await
        .unwrap();
    let service = format!("grafana-{}", now_ms());
    send_logs(&service).await;
    let source = open(SourceKind::Grafana, GRAFANA, token["key"].as_str());
    let info = source.test().await.unwrap();
    assert!(info.description.starts_with("Grafana 13."), "{info:?}");

    let sources = source
        .catalog(&catalog(CatalogKind::DataSources, ""))
        .await
        .unwrap();
    let prometheus = sources.iter().find(|s| s.id == "prom").unwrap();
    assert_eq!(
        (prometheus.name.as_str(), prometheus.detail.as_str()),
        ("Prometheus", "prometheus")
    );
    let metrics = source
        .catalog(&catalog(CatalogKind::Metrics, "head_series"))
        .await;
    assert!(!metrics.unwrap().is_empty());

    let up = eventually("both targets", || async {
        let up = series(source.as_ref(), &ask(Signal::Metrics, "up")).await;
        Some(up).filter(|up| up.len() == 2)
    })
    .await;
    assert!(up[0].points.iter().any(|(_, v)| *v == Some(1.0)));
    let e = source
        .query(&ask(Signal::Metrics, "up{"), last_minutes(5), 60, 10)
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidInput);
    assert!(e.message.contains("parse error"), "{}", e.message);
    check_logs(source.as_ref(), &service, "loki").await;

    let dashboards = source.resources("").await.unwrap();
    let dashboard = dashboards.iter().find(|d| d.id == "portopus-test").unwrap();
    assert_eq!(
        (dashboard.kind, dashboard.detail.as_str()),
        (ResourceKind::Dashboard, "Portopus")
    );
    let page = format!("{GRAFANA}/d/portopus-test/portopus-test");
    assert_eq!(dashboard.url.as_deref(), Some(page.as_str()));
    let firing = alert(source.as_ref(), "GrafanaAlwaysFiring").await;
    assert_eq!(firing.severity, Severity::Critical);
    let page = format!("{GRAFANA}/alerting/grafana/always-firing/view");
    assert_eq!(firing.url.as_deref(), Some(page.as_str()));

    let wrong = open(SourceKind::Grafana, GRAFANA, Some("wrong"));
    assert_eq!(wrong.test().await.unwrap_err().code, ErrorCode::AuthFailed);
    let gone = admin
        .send(
            Method::DELETE,
            &path,
            &[],
            reqwest::header::HeaderMap::new(),
            Vec::new(),
        )
        .await
        .unwrap();
    assert_eq!(gone.status, 200);
}
