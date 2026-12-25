//! Any JSON API: one GET, and the value at a path of the answer.
use crate::http::{Auth, Http, HttpOptions};
use crate::source::unsupported;
use crate::{SourceConfig, TelemetrySource};
use async_trait::async_trait;
use hostdeck_core::observe::*;
use hostdeck_core::{Error, Result};
use serde_json::Value;
use url::Url;

pub struct HttpJson {
    http: Http,
    /// Path and query, relative to the origin.
    target: String,
    json_path: String,
    name: String,
}

impl HttpJson {
    pub fn new(config: SourceConfig) -> Result<Self> {
        let source = &config.source;
        let url = Url::parse(source.url.trim()).map_err(|_| Error::invalid("invalid address"))?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(Error::invalid("the credentials do not go in the address"));
        }
        // `Http` ends its base with a slash, which would change the address that was typed.
        let auth = Auth::from_source(&source.username, config.secret.clone());
        let origin = url.origin().ascii_serialization();
        let http = Http::new(HttpOptions::from_config(&config, origin, auth))?;
        // With `./` a colon in the first segment is not taken for a scheme.
        let mut target = format!("./{}", url.path().trim_start_matches('/'));
        if let Some(query) = url.query() {
            target = format!("{target}?{query}");
        }
        let json_path = normalized(&source.options.json_path);
        let name = json_path
            .rsplit('.')
            .find(|part| !part.is_empty() && part.parse::<usize>().is_err())
            .unwrap_or(&source.name)
            .to_owned();
        Ok(Self {
            http,
            target,
            json_path,
            name,
        })
    }

    async fn read(&self) -> Result<Value> {
        let answer = self.http.get(&self.target, &[]).await?;
        let parts: Vec<&str> = self
            .json_path
            .split('.')
            .filter(|p| !p.is_empty())
            .collect();
        find(&answer, &parts).cloned().ok_or_else(|| {
            Error::invalid(format!("the answer has nothing at `{}`", self.json_path))
        })
    }
}

/// Accepts `$.a[0].b` too.
fn normalized(path: &str) -> String {
    let path = path.trim();
    path.strip_prefix('$')
        .unwrap_or(path)
        .replace('[', ".")
        .replace(']', "")
        .trim_matches('.')
        .to_owned()
}

/// A key may have dots of its own, so longer keys are tried when the short one does not lead anywhere.
fn find<'a>(value: &'a Value, parts: &[&str]) -> Option<&'a Value> {
    let Some(first) = parts.first() else {
        return Some(value);
    };
    match value {
        Value::Array(items) => find(items.get(first.parse::<usize>().ok()?)?, &parts[1..]),
        Value::Object(map) => {
            (1..=parts.len()).find_map(|n| find(map.get(&parts[..n].join("."))?, &parts[n..]))
        }
        _ => None,
    }
}

/// Many APIs send numbers as text.
fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok().filter(|n: &f64| n.is_finite()),
        _ => None,
    }
}

fn cell(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

fn table(name: &str, value: &Value, limit: usize) -> QueryResult {
    let single = |value| (vec![name.to_owned()], vec![vec![cell(value)]], false);
    let (columns, rows, truncated) = match value {
        Value::Object(_) => {
            let (columns, rows) = objects(name, std::slice::from_ref(value));
            (columns, rows, false)
        }
        Value::Array(items) => {
            let (columns, rows) = objects(name, &items[..items.len().min(limit)]);
            (columns, rows, items.len() > limit)
        }
        other => single(other),
    };
    QueryResult::Table {
        columns,
        rows,
        truncated,
    }
}

/// One column per key; what is not an object goes in a column with the name of the value.
fn objects(name: &str, items: &[Value]) -> (Vec<String>, Vec<Vec<Option<String>>>) {
    let mut columns: Vec<String> = Vec::new();
    for item in items {
        let keys: Vec<&str> = match item {
            Value::Object(map) => map.keys().map(String::as_str).collect(),
            _ => vec![name],
        };
        for key in keys {
            if !columns.iter().any(|c| c == key) {
                columns.push(key.to_owned());
            }
        }
    }
    let rows = items
        .iter()
        .map(|item| {
            columns
                .iter()
                .map(|column| match item {
                    Value::Object(map) => map.get(column).and_then(cell),
                    other if column == name => cell(other),
                    _ => None,
                })
                .collect()
        })
        .collect();
    (columns, rows)
}

#[async_trait]
impl TelemetrySource for HttpJson {
    async fn test(&self) -> Result<SourceInfo> {
        let value = self.read().await?;
        let found = match &value {
            Value::Array(items) => format!("{} items", items.len()),
            Value::Object(map) => format!("{} fields", map.len()),
            other => cell(other)
                .unwrap_or_else(|| "null".into())
                .chars()
                .take(80)
                .collect(),
        };
        let host = self.http.base().host_str().unwrap_or_default();
        Ok(SourceInfo {
            description: format!("{host} · {found}"),
        })
    }

    async fn query(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        _max_points: u32,
        limit: u32,
    ) -> Result<QueryResult> {
        if query.signal != Signal::Metrics {
            return Err(unsupported());
        }
        let value = self.read().await?;
        Ok(match number(&value) {
            Some(n) => QueryResult::Series {
                series: vec![Series {
                    name: self.name.clone(),
                    points: vec![(range.to_ms, Some(n))],
                    ..Series::default()
                }],
            },
            None => table(&self.name, &value, limit.max(1) as usize),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Server;
    use hostdeck_core::{ErrorCode, Secret};

    const RANGE: TimeRange = TimeRange {
        from_ms: 1_000,
        to_ms: 61_000,
    };

    async fn ask(server: &Server, path: &str, json_path: &str, limit: u32) -> Result<QueryResult> {
        let mut config = server.config(
            SourceKind::HttpJson,
            SourceOptions {
                json_path: json_path.into(),
                ..SourceOptions::default()
            },
        );
        config.source.url = format!("{}{path}", server.url());
        HttpJson::new(config)?
            .query(&ObserveQuery::default(), RANGE, 10, limit)
            .await
    }

    fn text(value: &str) -> Option<String> {
        Some(value.to_owned())
    }

    #[tokio::test]
    async fn a_number_is_a_point() {
        let server = Server::start([(
            "GET /",
            200,
            r#"{"data":{"queue":[{"size":42,"rate":"1.5"}]}}"#,
        )])
        .await;
        let QueryResult::Series { series } =
            ask(&server, "/v1/a:b?x=1&y=%20z", "data.queue.0.size", 5)
                .await
                .unwrap()
        else {
            panic!("a series was expected");
        };
        assert_eq!(
            (series[0].name.as_str(), &series[0].points),
            ("size", &vec![(61_000, Some(42.0))])
        );
        let request = &server.requests()[0];
        assert_eq!(request.target, "/v1/a:b?x=1&y=%20z");
        assert_eq!(request.header("authorization"), Some("Bearer test-token"));

        ask(&server, "/metrics:read", "$.data.queue[0].rate", 5)
            .await
            .unwrap();
        assert_eq!(server.requests()[1].target, "/metrics:read");
    }

    #[tokio::test]
    async fn the_rest_is_a_table() {
        let body =
            r#"{"jobs":[{"id":1,"ok":true},{"id":2,"why":"x"},7],"state":"up","a.b":{"c":null}}"#;
        let server = Server::start([("GET /", 200, body)]).await;
        let table = |columns: &[&str], rows, truncated| QueryResult::Table {
            columns: columns.iter().map(|c| (*c).to_owned()).collect(),
            rows,
            truncated,
        };
        assert_eq!(
            ask(&server, "/", "jobs", 9).await.unwrap(),
            table(
                &["id", "ok", "why", "jobs"],
                vec![
                    vec![text("1"), text("true"), None, None],
                    vec![text("2"), None, text("x"), None],
                    vec![None, None, None, text("7")],
                ],
                false
            )
        );
        assert_eq!(
            ask(&server, "/", "jobs", 1).await.unwrap(),
            table(&["id", "ok"], vec![vec![text("1"), text("true")]], true)
        );
        assert_eq!(
            ask(&server, "/", "state", 9).await.unwrap(),
            table(&["state"], vec![vec![text("up")]], false)
        );
        assert_eq!(
            ask(&server, "/", "a.b.c", 9).await.unwrap(),
            table(&["c"], vec![vec![None]], false)
        );
    }

    #[tokio::test]
    async fn says_what_is_wrong() {
        let server = Server::start([("GET /ok", 200, "{}"), ("GET /", 401, "{}")]).await;
        let e = ask(&server, "/ok", "a.b", 5).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidInput);
        assert!(e.message.contains("a.b"));
        assert_eq!(
            ask(&server, "/no", "", 5).await.unwrap_err().code,
            ErrorCode::AuthFailed
        );

        let mut config = server.config(SourceKind::HttpJson, SourceOptions::default());
        config.source.url = "https://user:pass@example.com/x".into();
        assert!(HttpJson::new(config).is_err());
    }

    #[tokio::test]
    async fn a_username_makes_it_basic() {
        let server = Server::start([("GET /", 200, "3")]).await;
        let mut config = server.config(SourceKind::HttpJson, SourceOptions::default());
        config.source.username = "ana".into();
        config.secret = Some(Secret::new("pw"));
        let info = HttpJson::new(config).unwrap().test().await.unwrap();
        assert_eq!(info.description, "127.0.0.1 · 3");
        assert_eq!(
            server.requests()[0].header("authorization"),
            Some("Basic YW5hOnB3")
        );
    }
}
