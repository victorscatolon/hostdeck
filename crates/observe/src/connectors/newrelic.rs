//! New Relic through NerdGraph, its GraphQL API. Only queries, never mutations.
use crate::http::{Auth, Http, HttpOptions};
use crate::source::unsupported;
use crate::{SourceConfig, TelemetrySource};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use portopus_core::observe::*;
use portopus_core::{Error, ErrorCode, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use tokio::sync::OnceCell;

/// Of each NRQL query, in seconds. NerdGraph gives up after 5 when it is not told.
const NRQL_TIMEOUT: u32 = 40;
/// Limits of NRQL.
const MAX_BUCKETS: u32 = 366;
const MAX_ROWS: u32 = 5000;
const MAX_LINES: u32 = 50;
/// Pages of entities and of issues.
const MAX_PAGES: usize = 5;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// NerdGraph only looks at the last 24 hours by default, which hides an older issue still open.
const ISSUES_BACK_MS: u64 = 30 * DAY_MS;
/// Around the period on screen, for a trace that started before it.
const TRACE_MARGIN_MS: u64 = 60 * 60 * 1000;

const APPLICATION_TYPES: &str =
    "domainType IN ('APM-APPLICATION', 'EXT-SERVICE', 'BROWSER-APPLICATION', 'MOBILE-APPLICATION')";
const ENVIRONMENT_TAGS: [&str; 5] = [
    "environment",
    "Environment",
    "env",
    "deployment.environment",
    "deployment.environment.name",
];
/// Spans in which a request enters a service with OpenTelemetry.
const OTEL_ENTRY: &str = "(span.kind IN ('server', 'consumer') OR kind IN ('server', 'consumer'))";
const PRESETS: [(&str, &str); 3] = [
    ("latency", "Latency"),
    ("throughput", "Throughput"),
    ("errorRate", "Error rate"),
];

const WHO: &str = "query { actor { user { name email } accounts { id name } } }";
const ENTITIES: &str = "query($query: String!, $cursor: String) { actor { entitySearch(query: $query) { \
    results(cursor: $cursor) { nextCursor entities { guid name entityType reporting permalink \
    account { id name } tags { key values } } } } } }";
const ENTITY: &str =
    "query($guid: EntityGuid!) { actor { entity(guid: $guid) { name permalink } } }";
const ISSUES: &str = "query($account: Int!, $filter: AiIssuesFilterIssues, $window: TimeWindowInput, $cursor: String) \
    { actor { account(id: $account) { aiIssues { issues(filter: $filter, timeWindow: $window, cursor: $cursor) \
    { nextCursor issues { issueId title description priority state createdAt activatedAt entityGuids \
    entityNames conditionName policyName mutingState deepLinkUrl } } } } } }";
const TRACE: &str = "query($id: String!, $at: EpochMilliseconds) { actor { distributedTracing { \
    trace(traceId: $id, timestamp: $at) { entities { guid name } spans { id parentId name timestamp \
    durationMs entityGuid attributes } } } } }";

pub struct NewRelic {
    http: Http,
    /// The issues only answer to who accepts that their fields may change.
    issues_http: Http,
    account: Option<u64>,
    only_account: OnceCell<u64>,
}

impl NewRelic {
    pub fn new(config: SourceConfig) -> Result<Self> {
        let source = &config.source;
        let options = &source.options;
        let account = match options.account_id.trim() {
            "" => None,
            id => Some(
                id.parse()
                    .map_err(|_| Error::invalid("the account id is a number"))?,
            ),
        };
        let url = source.url.trim().trim_end_matches('/');
        let base = match (url, options.region.trim().to_ascii_lowercase().as_str()) {
            ("", "eu") => "https://api.eu.newrelic.com",
            ("", "" | "us") => "https://api.newrelic.com",
            ("", _) => return Err(Error::invalid("the region is us or eu")),
            // The address of the documentation is the one of the endpoint.
            (url, _) => url.strip_suffix("/graphql").unwrap_or(url),
        };
        let auth = match &config.secret {
            Some(key) if !key.expose().trim().is_empty() => Auth::Header("api-key", key.clone()),
            _ => {
                return Err(Error::new(
                    ErrorCode::AuthFailed,
                    "New Relic needs a user key",
                ));
            }
        };
        let http = Http::new(HttpOptions::from_config(&config, base, auth))?;
        let issues_http = http
            .clone()
            .with_header("nerd-graph-unsafe-experimental-opt-in", "AiIssues")?;
        Ok(Self {
            http,
            issues_http,
            account,
            only_account: OnceCell::new(),
        })
    }

    /// `actor` of the answer and the first error, which may be about only a part of it.
    async fn partial(http: &Http, query: &str, variables: Value) -> Result<(Value, Option<Error>)> {
        let body = json!({ "query": query, "variables": variables });
        let mut answer = http.post("graphql", &body).await.map_err(|e| {
            // A wrong key may come with a status of its own.
            if e.message.to_lowercase().contains("api key") {
                Error::new(ErrorCode::AuthFailed, e.message)
            } else {
                e
            }
        })?;
        let error = failure(http, &answer["errors"]);
        Ok((take(&mut answer, "/data/actor"), error))
    }

    async fn ask(&self, query: &str, variables: Value) -> Result<Value> {
        match Self::partial(&self.http, query, variables).await? {
            (_, Some(error)) => Err(error),
            (Value::Null, None) => Err(unexpected()),
            (actor, None) => Ok(actor),
        }
    }

    /// The account of the source or, without one, the only one the key sees.
    async fn account(&self) -> Result<u64> {
        if let Some(account) = self.account {
            return Ok(account);
        }
        self.only_account
            .get_or_try_init(|| async {
                let actor = self.ask(WHO, json!({})).await?;
                match list(&actor["accounts"]) {
                    [one] => one["id"].as_u64().ok_or_else(unexpected),
                    [] => Err(Error::new(
                        ErrorCode::PermissionDenied,
                        "the key has no access to any account",
                    )),
                    _ => Err(Error::invalid(
                        "the key sees more than one account: choose one in the source",
                    )),
                }
            })
            .await
            .copied()
    }

    /// Runs the queries together, each with its own answer.
    async fn nrql(&self, account: u64, queries: &[String]) -> Result<Vec<Rows>> {
        let mut declared = String::new();
        let mut fields = String::new();
        let mut variables = json!({ "account": account, "timeout": NRQL_TIMEOUT });
        for (i, query) in queries.iter().enumerate() {
            declared.push_str(&format!(", $q{i}: Nrql!"));
            fields.push_str(&format!(
                " q{i}: nrql(query: $q{i}, timeout: $timeout) {{ results metadata {{ facets }} }}"
            ));
            variables[format!("q{i}")] = json!(query);
        }
        let query = format!(
            "query($account: Int!, $timeout: Seconds{declared}) {{ actor {{ account(id: $account) {{{fields} }} }} }}"
        );
        let mut actor = self.ask(&query, variables).await?;
        (0..queries.len())
            .map(|i| {
                let mut answer = take(&mut actor, &format!("/account/q{i}"));
                let Value::Array(results) = take(&mut answer, "/results") else {
                    return Err(unexpected());
                };
                Ok(Rows {
                    results,
                    facets: list(&answer["metadata"]["facets"])
                        .iter()
                        .filter_map(|f| f.as_str().map(str::to_owned))
                        .collect(),
                })
            })
            .collect()
    }

    async fn entities(&self, condition: &str, pages: usize) -> Result<Vec<Value>> {
        let mut query = format!("{condition} AND {APPLICATION_TYPES}");
        if let Some(account) = self.account {
            query.push_str(&format!(" AND accountId = {account}"));
        }
        let query = query.trim_start_matches(" AND ");
        let mut found = Vec::new();
        let mut cursor = Value::Null;
        for _ in 0..pages {
            let variables = json!({ "query": query, "cursor": cursor });
            let (mut actor, error) = Self::partial(&self.http, ENTITIES, variables).await?;
            let mut results = take(&mut actor, "/entitySearch/results");
            // A single entity with a problem does not take the others with it.
            let Value::Array(entities) = take(&mut results, "/entities") else {
                return Err(error.unwrap_or_else(unexpected));
            };
            found.extend(entities.into_iter().filter(Value::is_object));
            cursor = take(&mut results, "/nextCursor");
            if cursor.as_str().is_none_or(str::is_empty) {
                break;
            }
        }
        Ok(found)
    }

    /// The application, from its guid or from the name someone typed.
    async fn application(&self, service: &str) -> Result<(Guid, Option<String>)> {
        if let Some(guid) = Guid::parse(service) {
            let page = match self.ask(ENTITY, json!({ "guid": guid.text })).await {
                Ok(actor) => string(&actor["entity"]["permalink"]),
                // Only the link is lost.
                Err(e) if e.code != ErrorCode::RateLimited && e.code != ErrorCode::AuthFailed => {
                    None
                }
                Err(e) => return Err(e),
            };
            return Ok((guid, page));
        }
        let found = self
            .entities(&format!("name = {}", quote(service)), 1)
            .await?;
        found
            .iter()
            .filter(|e| {
                e["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case(service))
            })
            .filter_map(|e| Some((e, Guid::parse(e["guid"].as_str()?)?)))
            .max_by_key(|(e, guid)| (e["reporting"] == true, guid.domain != "BROWSER"))
            .map(|(e, guid)| (guid, string(&e["permalink"])))
            .ok_or_else(|| Error::not_found(service))
    }

    /// Applications of the environment, which is usually a tag of theirs and not in the data.
    async fn environment_guids(&self, environment: &str) -> Result<BTreeSet<String>> {
        // The search language has no OR.
        let searches = ENVIRONMENT_TAGS.map(|tag| {
            let condition = format!("tags.{tag} = {}", quote(environment));
            async move { self.entities(&condition, MAX_PAGES).await }
        });
        let found = futures::future::try_join_all(searches).await?;
        Ok(found
            .iter()
            .flatten()
            .filter_map(|e| string(&e["guid"]))
            .collect())
    }

    async fn environment_clause(&self, environment: &str) -> Result<String> {
        let value = quote(environment);
        let mut options: Vec<String> = ENVIRONMENT_TAGS
            .iter()
            .filter(|tag| **tag != "Environment")
            .map(|tag| format!("{tag} = {value}"))
            .collect();
        let guids = self.environment_guids(environment).await?;
        if !guids.is_empty() {
            let guids = guids
                .iter()
                .map(|g| quote(g))
                .collect::<Vec<_>>()
                .join(", ");
            options.push(format!(
                "entity.guid IN ({guids}) OR entityGuid IN ({guids})"
            ));
        }
        Ok(format!("({})", options.join(" OR ")))
    }

    /// Account to ask and what the filters of service and environment become.
    async fn scope(&self, filters: &QueryFilters) -> Result<(u64, Vec<String>, Option<Guid>)> {
        let mut conditions = Vec::new();
        let service = filters.service.trim();
        let guid = Guid::parse(service);
        if let Some(guid) = &guid {
            conditions.push(guid.condition());
        } else if !service.is_empty() {
            let name = quote(service);
            conditions.push(format!(
                "(appName = {name} OR entity.name = {name} OR service.name = {name})"
            ));
        }
        let environment = filters.environment.trim();
        if !environment.is_empty() {
            conditions.push(self.environment_clause(environment).await?);
        }
        let account = match &guid {
            Some(guid) => guid.account,
            None => self.account().await?,
        };
        Ok((account, conditions, guid))
    }

    async fn logs(
        &self,
        filters: &QueryFilters,
        range: TimeRange,
        limit: u32,
    ) -> Result<QueryResult> {
        let (account, mut conditions, _) = self.scope(filters).await?;
        if let Some(text) = filled(&filters.text) {
            conditions.push(format!("message LIKE {}", contains(text)));
        }
        if let Some(id) = filled(&filters.trace_id) {
            conditions.push(format!("trace.id = {}", quote(id)));
        }
        if filters.only_errors {
            let levels = "('error', 'err', 'severe', 'critical', 'crit', 'fatal', 'alert', 'emergency', 'emerg', 'panic')";
            conditions.push(format!(
                "(lower(level) IN {levels} OR lower(severity.text) IN {levels} OR severity.number >= 17)"
            ));
        }
        let query = select("SELECT * FROM Log", &conditions, range, limit);
        let mut lines: Vec<LogLine> = self
            .nrql(account, &[query])
            .await?
            .iter()
            .flat_map(|rows| &rows.results)
            .map(log_line)
            .collect();
        lines.sort_by_key(|line| std::cmp::Reverse(line.at_ms));
        Ok(QueryResult::Logs { lines })
    }

    async fn errors(
        &self,
        filters: &QueryFilters,
        range: TimeRange,
        limit: u32,
    ) -> Result<QueryResult> {
        let (account, conditions, guid) = self.scope(filters).await?;
        let mut events: Vec<ErrorEvent> = match guid.as_ref().map(|g| g.domain.as_str()) {
            Some("APM") => vec![ErrorEvent::Transaction],
            Some("EXT") => vec![ErrorEvent::Span],
            Some("BROWSER") => vec![ErrorEvent::Browser],
            Some("MOBILE") => vec![ErrorEvent::Mobile],
            _ => ErrorEvent::ALL.to_vec(),
        };
        let trace = filled(&filters.trace_id);
        if trace.is_some() {
            events.retain(|event| event.trace_attribute().is_some());
        }
        let queries: Vec<String> = events
            .iter()
            .map(|event| {
                let mut conditions = conditions.clone();
                conditions.extend(event.condition().map(str::to_owned));
                if let Some(text) = filled(&filters.text) {
                    let text = contains(text);
                    let places: Vec<String> = event
                        .classes()
                        .iter()
                        .chain([&event.message()])
                        .map(|attribute| format!("{attribute} LIKE {text}"))
                        .collect();
                    conditions.push(format!("({})", places.join(" OR ")));
                }
                if let Some((id, attribute)) = trace.zip(event.trace_attribute()) {
                    conditions.push(format!("{attribute} = {}", quote(id)));
                }
                // Without `if`, an error with no message would be left out of the facets.
                let facets = format!(
                    " FACET {}, if({m} IS NULL, '', {m}), {}",
                    event.class(),
                    event.service(),
                    m = event.message()
                );
                let start = format!(
                    "SELECT count(*) AS 'total', earliest(timestamp) AS 'first', latest(timestamp) AS 'last', \
                     latest({}) AS 'guid' FROM {}",
                    event.guid(),
                    event.name()
                );
                select_facet(&start, &conditions, &facets, range, limit)
            })
            .collect();
        if queries.is_empty() {
            return Ok(QueryResult::Errors { groups: Vec::new() });
        }
        let answers = self.nrql(account, &queries).await?;
        let mut groups = Vec::new();
        for (event, rows) in events.iter().zip(&answers) {
            groups.extend(rows.results.iter().filter_map(|row| event.group(row)));
        }
        groups.sort_by_key(|g| std::cmp::Reverse((g.count, g.last_ms)));
        groups.truncate(rows_of(limit) as usize);
        Ok(QueryResult::Errors { groups })
    }

    async fn traces(
        &self,
        filters: &QueryFilters,
        range: TimeRange,
        limit: u32,
    ) -> Result<QueryResult> {
        let (account, mut conditions, _) = self.scope(filters).await?;
        if let Some(text) = filled(&filters.text) {
            conditions.push(format!("name LIKE {}", contains(text)));
        }
        if filters.only_errors {
            conditions.push(
                "(error IS TRUE OR error.class IS NOT NULL OR otel.status_code = 'ERROR')".into(),
            );
        }
        let root = "(parentId IS NULL AND parent.id IS NULL)";
        if let Some(id) = filled(&filters.trace_id) {
            conditions.push(format!("trace.id = {}", quote(id)));
        } else if filters.service.trim().is_empty() {
            conditions.push(root.to_owned());
        } else {
            // The service may be called by another one, and then it does not have the root.
            conditions.push(format!("({root} OR nr.entryPoint IS TRUE OR {OTEL_ENTRY})"));
        }
        let query = select(
            "SELECT timestamp, trace.id, traceId, name, entity.name, service.name, appName, duration.ms, duration, \
             error, error.class, otel.status_code FROM Span",
            &conditions,
            range,
            limit,
        );
        let answers = self.nrql(account, &[query]).await?;
        let mut traces: Vec<TraceSummary> = Vec::new();
        let mut seen: HashMap<String, usize> = HashMap::new();
        for row in answers.iter().flat_map(|rows| &rows.results) {
            let Some(trace) = trace_summary(row) else {
                continue;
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
        traces.sort_by_key(|trace| std::cmp::Reverse(trace.start_ms));
        Ok(QueryResult::Traces { traces })
    }

    async fn alerts(
        &self,
        filters: &QueryFilters,
        range: TimeRange,
        limit: u32,
    ) -> Result<QueryResult> {
        let service = filters.service.trim();
        let guid = Guid::parse(service);
        let account = match &guid {
            Some(guid) => guid.account,
            None => self.account().await?,
        };
        let mut filter = json!({ "states": ["CREATED", "ACTIVATED"] });
        let environment = filters.environment.trim();
        if let Some(guid) = &guid {
            filter["entityGuids"] = json!([guid.text]);
        } else if !environment.is_empty() {
            let guids = self.environment_guids(environment).await?;
            if guids.is_empty() {
                return Ok(QueryResult::Alerts { alerts: Vec::new() });
            }
            filter["entityGuids"] = json!(guids);
        }
        let window = json!({
            "startTime": range.from_ms.min(range.to_ms.saturating_sub(ISSUES_BACK_MS)),
            "endTime": range.to_ms,
        });
        let limit = rows_of(limit) as usize;
        let mut alerts = Vec::new();
        let mut cursor = Value::Null;
        for _ in 0..MAX_PAGES {
            let variables = json!({
                "account": account, "filter": filter, "window": window, "cursor": cursor,
            });
            let (mut actor, error) = Self::partial(&self.issues_http, ISSUES, variables).await?;
            if let Some(error) = error {
                return Err(error);
            }
            let mut page = take(&mut actor, "/account/aiIssues/issues");
            let Value::Array(issues) = take(&mut page, "/issues") else {
                return Err(unexpected());
            };
            alerts.extend(issues.iter().filter_map(|issue| {
                let of_service = guid.is_some()
                    || service.is_empty()
                    || strings(&issue["entityNames"]).any(|n| n.eq_ignore_ascii_case(service));
                let alert = alert(issue);
                let text = filters.text.trim().to_lowercase();
                let has_text = format!("{}\n{}", alert.name, alert.summary)
                    .to_lowercase()
                    .contains(&text);
                (of_service && has_text).then_some(alert)
            }));
            cursor = take(&mut page, "/nextCursor");
            if alerts.len() >= limit || cursor.as_str().is_none_or(str::is_empty) {
                break;
            }
        }
        alerts.truncate(limit);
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

    async fn stack(&self, guid: &str, event: ErrorEvent, ids: &[String]) -> Result<Option<String>> {
        let entity = match event {
            ErrorEvent::Transaction => "ApmApplicationEntity",
            ErrorEvent::Mobile => "MobileApplicationEntity",
            _ => return Ok(None),
        };
        if ids.is_empty() {
            return Ok(None);
        }
        let mut variables = json!({ "guid": guid });
        let mut declared = String::new();
        let mut fields = String::new();
        for (i, id) in ids.iter().enumerate() {
            variables[format!("id{i}")] = json!(id);
            declared.push_str(&format!(", $id{i}: String!"));
            fields.push_str(&format!(
                " e{i}: exception(occurrenceId: $id{i}) {{ stackTrace {{ frames {{ formatted filepath line name }} }} }}"
            ));
        }
        let query = format!(
            "query($guid: EntityGuid!{declared}) {{ actor {{ entity(guid: $guid) {{ ... on {entity} {{{fields} }} }} }} }}"
        );
        let (actor, error) = Self::partial(&self.http, &query, variables).await?;
        let found = (0..ids.len()).find_map(|i| {
            let frames: Vec<String> =
                list(&actor["entity"][format!("e{i}")]["stackTrace"]["frames"])
                    .iter()
                    .filter_map(frame)
                    .collect();
            (!frames.is_empty()).then(|| frames.join("\n"))
        });
        match (found, error) {
            (None, Some(error)) => Err(error),
            (found, _) => Ok(found),
        }
    }

    /// Spans, and whether there were more.
    async fn spans(&self, id: &str, range: TimeRange) -> Result<(Vec<Span>, bool)> {
        let account = self.account().await?;
        let query = select(
            "SELECT * FROM Span",
            &[format!("trace.id = {}", quote(id))],
            range,
            MAX_ROWS,
        );
        let answers = self.nrql(account, &[query]).await?;
        let rows: Vec<&Value> = answers.iter().flat_map(|r| &r.results).collect();
        let spans = rows
            .iter()
            .filter_map(|row| span(row, &HashMap::new()))
            .collect();
        Ok((spans, rows.len() >= MAX_ROWS as usize))
    }

    /// Sees the spans of every account the key has access to.
    async fn whole_trace(&self, id: &str, range: TimeRange) -> Result<Vec<Span>> {
        let actor = self
            .ask(TRACE, json!({ "id": id, "at": range.from_ms }))
            .await?;
        let trace = &actor["distributedTracing"]["trace"];
        let names: HashMap<&str, &str> = list(&trace["entities"])
            .iter()
            .filter_map(|e| Some((e["guid"].as_str()?, e["name"].as_str()?)))
            .collect();
        Ok(list(&trace["spans"])
            .iter()
            .filter_map(|s| span(s, &names))
            .collect())
    }
}

#[async_trait]
impl TelemetrySource for NewRelic {
    async fn test(&self) -> Result<SourceInfo> {
        let actor = self.ask(WHO, json!({})).await?;
        let user = &actor["user"];
        let user = string(&user["name"])
            .or_else(|| string(&user["email"]))
            .ok_or_else(|| {
                Error::new(ErrorCode::AuthFailed, "the key does not belong to a user")
            })?;
        let accounts = list(&actor["accounts"]);
        let place = match self.account {
            Some(id) => accounts
                .iter()
                .find(|a| a["id"].as_u64() == Some(id))
                .map(account_label)
                .ok_or_else(|| {
                    Error::new(
                        ErrorCode::PermissionDenied,
                        format!("the key has no access to the account {id}"),
                    )
                })?,
            None => match accounts {
                [one] => account_label(one),
                all => format!("{} accounts", all.len()),
            },
        };
        Ok(SourceInfo {
            description: format!("New Relic · {user} · {place}"),
        })
    }

    async fn query(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        max_points: u32,
        limit: u32,
    ) -> Result<QueryResult> {
        if let Some(expression) = filled(&query.expression) {
            let nrql = Nrql::complete(expression, range, max_points, limit)?;
            let rows = self
                .nrql(self.account().await?, std::slice::from_ref(&nrql.text))
                .await?;
            let rows = rows.into_iter().next().ok_or_else(unexpected)?;
            return Ok(if nrql.series || rows.is_series() {
                rows.series()
            } else {
                rows.table(&nrql)
            });
        }
        if !query.preset.is_empty() {
            return self.preset(query, range, max_points).await;
        }
        let filters = &query.filters;
        match query.signal {
            Signal::Metrics => Err(Error::invalid("write a NRQL query")),
            Signal::Logs => self.logs(filters, range, limit).await,
            Signal::Errors => self.errors(filters, range, limit).await,
            Signal::Traces => self.traces(filters, range, limit).await,
            Signal::Alerts => self.alerts(filters, range, limit).await,
        }
    }

    async fn catalog(&self, request: &CatalogRequest) -> Result<Vec<CatalogItem>> {
        let text = request.text.trim().to_lowercase();
        let wanted = |name: &str| name.to_lowercase().contains(&text);
        Ok(match request.kind {
            CatalogKind::Accounts => {
                let actor = self.ask(WHO, json!({})).await?;
                list(&actor["accounts"])
                    .iter()
                    .filter_map(|a| {
                        let id = a["id"].as_u64()?.to_string();
                        Some(CatalogItem {
                            name: string(&a["name"]).unwrap_or_else(|| id.clone()),
                            detail: id.clone(),
                            id,
                            signal: None,
                        })
                    })
                    .filter(|a| wanted(&a.name) || a.id.contains(&text))
                    .collect()
            }
            CatalogKind::Services => self
                .resources(&request.text)
                .await?
                .into_iter()
                .map(|r| CatalogItem {
                    id: r.id,
                    name: r.name,
                    detail: r.detail,
                    signal: None,
                })
                .collect(),
            CatalogKind::Environments => {
                let names: BTreeSet<String> = self
                    .entities("", MAX_PAGES)
                    .await?
                    .iter()
                    .flat_map(environments)
                    .filter(|name| wanted(name))
                    .collect();
                names
                    .into_iter()
                    .map(|name| CatalogItem {
                        id: name.clone(),
                        name,
                        ..CatalogItem::default()
                    })
                    .collect()
            }
            CatalogKind::Metrics => {
                let named = match text.is_empty() {
                    true => String::new(),
                    false => format!(" AND metricName LIKE {}", contains(request.text.trim())),
                };
                // A counter only makes sense added up, and the others as an average.
                let ask = |operator: &str| {
                    format!(
                        "SELECT uniques(metricName, 500) AS 'names' FROM Metric \
                         WHERE getField(%, type) {operator} 'count'{named} SINCE 1 day ago"
                    )
                };
                let queries = [ask("="), ask("!=")];
                let answers = self.nrql(self.account().await?, &queries).await?;
                let mut items: Vec<CatalogItem> = Vec::new();
                for (function, rows) in ["sum", "average"].iter().zip(&answers) {
                    let names = rows.results.iter().flat_map(|row| strings(&row["names"]));
                    // Inside backticks there is no escaping.
                    items.extend(names.filter(|n| !n.contains('`')).map(|name| CatalogItem {
                        id: format!("SELECT {function}(`{name}`) FROM Metric TIMESERIES"),
                        name: name.to_owned(),
                        detail: String::new(),
                        signal: Some(Signal::Metrics),
                    }));
                }
                items.sort_by(|a, b| a.name.cmp(&b.name));
                items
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

    fn searches_by_text(&self) -> bool {
        true
    }

    async fn resources(&self, text: &str) -> Result<Vec<Resource>> {
        let words: Vec<String> = text
            .split_whitespace()
            .map(|word| format!("name LIKE {}", quote(word)))
            .collect();
        let found = self.entities(&words.join(" AND "), 1).await?;
        Ok(found
            .iter()
            .filter_map(|e| {
                let mut detail = string(&e["account"]["name"]).unwrap_or_default();
                if e["reporting"] == false {
                    detail.push_str(" · not reporting");
                }
                Some(Resource {
                    id: string(&e["guid"])?,
                    name: string(&e["name"])?,
                    kind: ResourceKind::Application,
                    detail,
                    environment: environments(e).next().unwrap_or_default(),
                    url: string(&e["permalink"]),
                })
            })
            .collect())
    }

    async fn error(&self, id: &str, range: TimeRange) -> Result<ErrorDetail> {
        let group: GroupId =
            serde_json::from_str(id).map_err(|_| Error::invalid("invalid error group"))?;
        let event = group.event;
        let guid = group.guid.as_deref().and_then(Guid::parse);
        let account = match &guid {
            Some(guid) => guid.account,
            None => self.account().await?,
        };
        let owner = match &guid {
            Some(guid) => guid.condition(),
            None => format!("{} = {}", event.service(), quote(&group.service)),
        };
        let message = |attribute: &str| match group.message.as_str() {
            "" => format!("({attribute} IS NULL OR {attribute} = '')"),
            text => format!("{attribute} = {}", quote(text)),
        };
        let mut conditions = vec![
            owner.clone(),
            event.is_class(&group.class),
            message(event.message()),
        ];
        conditions.extend(event.condition().map(str::to_owned));
        let mut queries = vec![select(
            &format!("SELECT * FROM {}", event.name()),
            &conditions,
            range,
            1,
        )];
        if event == ErrorEvent::Transaction {
            // Only this event leads to the stack trace, and there is not one for every error.
            let class = quote(&group.class);
            queries.push(select(
                "SELECT * FROM ErrorTrace",
                &[
                    owner,
                    format!("(error.class = {class} OR exceptionClass = {class})"),
                    format!("({} OR {})", message("message"), message("error.message")),
                ],
                range,
                1,
            ));
        }
        let answers = self.nrql(account, &queries).await?;
        let first = |i: usize| answers.get(i).and_then(|rows| rows.results.first());
        let row =
            first(0).ok_or_else(|| Error::not_found("an error of this group in the period"))?;
        let mut detail = event.detail(row, &group);

        let sample = first(1).unwrap_or(row);
        if detail.stack.is_none() {
            detail.stack = any(sample, &["stackTrace", "error.stack_trace", "stack_trace"]);
        }
        if let Some(guid) = &guid {
            let ids = match detail.stack {
                Some(_) => Vec::new(),
                None => any_all(
                    sample,
                    &["id", "storageId", "occurrenceId", "handledExceptionUuid"],
                ),
            };
            let (stack, page) = futures::join!(
                self.stack(&guid.text, event, &ids),
                self.ask(ENTITY, json!({ "guid": guid.text }))
            );
            // The rest of the error is worth showing without them.
            match stack {
                Ok(None) => {}
                Ok(found) => detail.stack = found,
                Err(e) => tracing::debug!("New Relic gave no stack trace: {e}"),
            }
            detail.url = page.ok().and_then(|p| string(&p["entity"]["permalink"]));
        }
        if event == ErrorEvent::Span
            && let (Some(trace), Some(span)) = (&detail.trace_id, any(row, &["id", "guid"]))
        {
            // OpenTelemetry records the exception as an event of the span.
            let conditions = [
                format!("trace.id = {}", quote(trace)),
                format!("span.id = {}", quote(&span)),
                "exception.type IS NOT NULL".to_owned(),
            ];
            let query = select("SELECT * FROM SpanEvent", &conditions, range, 1);
            let events = self.nrql(account, &[query]).await?;
            if let Some(exception) = events.first().and_then(|rows| rows.results.first()) {
                detail.stack = any(exception, &["exception.stacktrace"]);
                detail.kind = any(exception, &["exception.type"]).unwrap_or(detail.kind);
                if let Some(message) = any(exception, &["exception.message"]) {
                    detail.message = message;
                }
            }
        }
        if let (Some(_), Some(at)) = (
            &detail.stack,
            first(1).and_then(|r| r["timestamp"].as_u64()),
        ) && at != detail.at_ms
        {
            detail
                .attributes
                .insert("stackTrace.timestamp".into(), at.to_string());
        }
        Ok(detail)
    }

    async fn trace(&self, trace_id: &str, range: TimeRange) -> Result<Trace> {
        let range = TimeRange {
            from_ms: range.from_ms.saturating_sub(TRACE_MARGIN_MS),
            to_ms: range.to_ms.saturating_add(TRACE_MARGIN_MS),
        };
        let local = self.spans(trace_id, range).await;
        let incomplete = match &local {
            Ok((spans, _)) => {
                let ids: HashSet<&str> = spans.iter().map(|s| s.id.as_str()).collect();
                spans.is_empty()
                    || spans
                        .iter()
                        .filter_map(|s| s.parent_id.as_deref())
                        .any(|parent| !ids.contains(parent))
            }
            // More than one account and none chosen: the other query does not need it.
            Err(e) => e.code == ErrorCode::InvalidInput && self.account.is_none(),
        };
        let mut found = local;
        if incomplete {
            match (self.whole_trace(trace_id, range).await, &found) {
                (Ok(all), Ok((some, _))) if all.len() <= some.len() => {}
                (Ok(all), _) => found = Ok((all, false)),
                (Err(e), Ok((some, _))) if some.is_empty() && e.code != ErrorCode::NotFound => {
                    return Err(e);
                }
                (Err(_), _) => {}
            }
        }
        let (mut spans, truncated) = found?;
        if spans.is_empty() {
            return Err(Error::not_found("the trace in the period"));
        }
        spans.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        Ok(Trace {
            trace_id: trace_id.to_owned(),
            spans,
            truncated,
            url: None,
        })
    }

    async fn overview(
        &self,
        service: &str,
        range: TimeRange,
        max_points: u32,
    ) -> Result<ServiceOverview> {
        let (guid, url) = self.application(service.trim()).await?;
        // `seconds` turns the duration into milliseconds. The rates count what the agent did not send.
        let (fields, from, seconds) = match guid.domain.as_str() {
            "APM" => (
                "average(duration) AS 'avg', percentile(duration, 95) AS 'p95', \
                 rate(count(*), 1 minute) AS 'rpm', percentage(count(*), WHERE error IS TRUE) AS 'errors' \
                 FROM Transaction",
                None,
                1000.0,
            ),
            "EXT" => (
                "average(duration.ms) AS 'avg', percentile(duration.ms, 95) AS 'p95', \
                 rate(count(*), 1 minute) AS 'rpm', \
                 percentage(count(*), WHERE otel.status_code = 'ERROR') AS 'errors' FROM Span",
                Some(OTEL_ENTRY),
                1.0,
            ),
            "BROWSER" => (
                "filter(average(duration), WHERE eventType() = 'PageView') AS 'avg', \
                 filter(percentile(duration, 95), WHERE eventType() = 'PageView') AS 'p95', \
                 rate(filter(count(*), WHERE eventType() = 'PageView'), 1 minute) AS 'rpm', \
                 100 * filter(count(*), WHERE eventType() = 'JavaScriptError') \
                 / filter(count(*), WHERE eventType() = 'PageView') AS 'errors' \
                 FROM PageView, JavaScriptError",
                None,
                1000.0,
            ),
            "MOBILE" => (
                "average(responseTime) AS 'avg', percentile(responseTime, 95) AS 'p95', \
                 rate(count(*), 1 minute) AS 'rpm', \
                 percentage(count(*), WHERE eventType() = 'MobileRequestError') AS 'errors' \
                 FROM MobileRequest, MobileRequestError",
                None,
                1000.0,
            ),
            _ => return Err(unsupported()),
        };
        let mut conditions = vec![guid.condition()];
        conditions.extend(from.map(str::to_owned));
        let mut query = format!(
            "SELECT {fields} WHERE {} {} TIMESERIES {} seconds",
            conditions.join(" AND "),
            period(range),
            step(range, max_points)
        );
        if guid.domain == "APM" {
            query.push_str(" EXTRAPOLATE");
        }
        let answers = self.nrql(guid.account, &[query]).await?;
        let rows = answers
            .first()
            .map(|r| r.results.as_slice())
            .unwrap_or_default();
        let line = |key: &str, name: &str, unit: Unit, factor: f64| {
            let points: Vec<_> = rows
                .iter()
                .filter_map(|row| {
                    let value = &row[key];
                    // A percentile comes inside an object, by its number.
                    let value = value
                        .as_object()
                        .and_then(|o| o.values().next())
                        .unwrap_or(value)
                        .as_f64();
                    Some((bucket(row)?, value.map(|v| v * factor)))
                })
                .collect();
            Series {
                name: name.to_owned(),
                unit,
                points,
                ..Series::default()
            }
        };
        Ok(ServiceOverview {
            latency: vec![
                line("avg", "average", Unit::Milliseconds, seconds),
                line("p95", "p95", Unit::Milliseconds, seconds),
            ],
            throughput: vec![line("rpm", "throughput", Unit::PerMinute, 1.0)],
            error_rate: vec![line("errors", "error rate", Unit::Percent, 1.0)],
            url,
        })
    }
}

/// `account|domain|type|identifier`, in base64.
#[derive(Debug, Clone)]
struct Guid {
    text: String,
    account: u64,
    domain: String,
}

impl Guid {
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let plain =
            String::from_utf8(URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).ok()?).ok()?;
        let mut parts = plain.splitn(4, '|');
        let account = parts.next()?.parse().ok()?;
        let domain = parts.next()?.to_owned();
        parts.next().filter(|kind| !kind.is_empty())?;
        parts.next().filter(|id| !id.is_empty())?;
        Some(Self {
            text: text.to_owned(),
            account,
            domain,
        })
    }

    /// The events of browser and mobile only have the second attribute.
    fn condition(&self) -> String {
        let guid = quote(&self.text);
        format!("(entity.guid = {guid} OR entityGuid = {guid})")
    }
}

/// `ErrorGroup::id`: what is needed to find an occurrence again.
#[derive(Serialize, Deserialize)]
struct GroupId {
    event: ErrorEvent,
    class: String,
    message: String,
    service: String,
    guid: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum ErrorEvent {
    /// APM agents.
    Transaction,
    /// OpenTelemetry.
    Span,
    Browser,
    Mobile,
}

impl ErrorEvent {
    const ALL: [Self; 4] = [Self::Transaction, Self::Span, Self::Browser, Self::Mobile];

    fn name(self) -> &'static str {
        match self {
            Self::Transaction => "TransactionError",
            Self::Span => "Span",
            Self::Browser => "JavaScriptError",
            Self::Mobile => "MobileHandledException",
        }
    }

    fn class(self) -> &'static str {
        match self {
            Self::Transaction => "error.class",
            // A span may fail without an exception.
            Self::Span => "if(error.type IS NULL, name, error.type)",
            Self::Browser => "errorClass",
            Self::Mobile => "exceptionName",
        }
    }

    /// Attributes behind `class`.
    fn classes(self) -> &'static [&'static str] {
        match self {
            Self::Transaction => &["error.class"],
            Self::Span => &["error.type", "name"],
            Self::Browser => &["errorClass"],
            Self::Mobile => &["exceptionName"],
        }
    }

    fn is_class(self, class: &str) -> String {
        let class = quote(class);
        match self {
            Self::Span => {
                format!("(error.type = {class} OR (error.type IS NULL AND name = {class}))")
            }
            _ => format!("{} = {class}", self.class()),
        }
    }

    fn guid(self) -> &'static str {
        match self {
            Self::Browser | Self::Mobile => "entityGuid",
            _ => "entity.guid",
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::Transaction => "error.message",
            Self::Span => "otel.status_description",
            Self::Browser => "errorMessage",
            Self::Mobile => "exceptionMessage",
        }
    }

    fn service(self) -> &'static str {
        match self {
            Self::Span => "entity.name",
            _ => "appName",
        }
    }

    fn condition(self) -> Option<&'static str> {
        (self == Self::Span).then_some("otel.status_code = 'ERROR'")
    }

    fn trace_attribute(self) -> Option<&'static str> {
        match self {
            Self::Transaction => Some("traceId"),
            Self::Span => Some("trace.id"),
            _ => None,
        }
    }

    fn group(self, row: &Value) -> Option<ErrorGroup> {
        let [class, message, service] = list(&row["facet"]) else {
            return None;
        };
        let class = plain(class).unwrap_or_default();
        let message = plain(message).unwrap_or_default();
        let service = plain(service).unwrap_or_default();
        let id = GroupId {
            event: self,
            class: class.clone(),
            message: message.clone(),
            service: service.clone(),
            guid: string(&row["guid"]),
        };
        Some(ErrorGroup {
            id: serde_json::to_string(&id).ok()?,
            kind: class,
            message,
            service: Some(service).filter(|s| !s.is_empty()),
            count: row["total"].as_f64().unwrap_or_default() as u64,
            first_ms: millis(&row["first"]),
            last_ms: millis(&row["last"]),
        })
    }

    fn detail(self, row: &Value, group: &GroupId) -> ErrorDetail {
        ErrorDetail {
            at_ms: millis(&row["timestamp"]).unwrap_or_default(),
            kind: group.class.clone(),
            message: group.message.clone(),
            service: Some(group.service.clone()).filter(|s| !s.is_empty()),
            stack: any(row, &["stackTrace"]),
            trace_id: any(row, &["traceId", "trace.id"]),
            attributes: attributes(
                row,
                &[
                    "timestamp",
                    "stackTrace",
                    "stackTraceGzip",
                    "traceId",
                    "trace.id",
                ],
            ),
            url: None,
        }
    }
}

/// A query typed by someone, with what was missing.
struct Nrql {
    text: String,
    /// Added here, so that is when the rows may have been cut.
    limit: Option<usize>,
    series: bool,
}

impl Nrql {
    fn complete(expression: &str, range: TimeRange, max_points: u32, limit: u32) -> Result<Self> {
        let mut text = expression
            .trim()
            .trim_end_matches(';')
            .trim_end()
            .to_owned();
        let words = clauses(&text);
        let has = |word: &str| words.iter().any(|(w, _)| w == word);
        let Some((first, _)) = words.first() else {
            return Err(Error::invalid("write a NRQL query"));
        };
        let show = first == "SHOW";
        let series = words.iter().position(|(w, _)| w == "TIMESERIES");
        // `TIMESERIES` alone lets the server choose, and the panel knows how many points it wants.
        let bare = series.is_some_and(|at| {
            words.get(at + 1).is_none_or(|(next, _)| {
                [
                    "SINCE",
                    "UNTIL",
                    "FACET",
                    "LIMIT",
                    "WHERE",
                    "EXTRAPOLATE",
                    "COMPARE",
                    "WITH",
                    "FROM",
                    "SELECT",
                    "ORDER",
                    "OFFSET",
                    "PREDICT",
                    "RAW",
                ]
                .contains(&next.as_str())
            })
        });
        let (period_missing, faceted) = (!has("SINCE") && !has("UNTIL"), has("FACET"));
        let limit_missing = !has("LIMIT") && !show && (series.is_none() || faceted);
        if let (true, Some(at)) = (bare, series) {
            text.insert_str(
                words[at].1,
                &format!(" {} seconds", step(range, max_points)),
            );
        }
        // In a new line, because the query may end in a comment.
        if period_missing {
            text.push_str(&format!("\n{}", period(range)));
        }
        let mut added = None;
        if limit_missing {
            let rows = match series {
                // One line for each value of the facet.
                Some(_) => rows_of(limit).min(MAX_LINES),
                None => rows_of(limit),
            };
            text.push_str(&format!("\nLIMIT {rows}"));
            added = Some(rows as usize);
        }
        Ok(Self {
            text,
            limit: added,
            series: series.is_some(),
        })
    }
}

/// Words outside text, comments and parentheses, in capitals, and where each one ends.
fn clauses(nrql: &str) -> Vec<(String, usize)> {
    let mut words = Vec::new();
    let mut depth = 0usize;
    let mut chars = nrql.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '\'' | '"' | '`' => {
                while let Some((_, inner)) = chars.next() {
                    if inner == '\\' && c != '`' {
                        chars.next();
                    } else if inner == c {
                        break;
                    }
                }
            }
            '-' | '/' if nrql[at + 1..].starts_with(c) => {
                while chars.next_if(|(_, c)| *c != '\n').is_some() {}
            }
            '/' if nrql[at + 1..].starts_with('*') => {
                let end = nrql[at + 2..]
                    .find("*/")
                    .map_or(nrql.len(), |n| at + 2 + n + 2);
                while chars.next_if(|(i, _)| *i < end).is_some() {}
            }
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c.is_alphanumeric() || c == '_' => {
                let mut end = at + c.len_utf8();
                while let Some((i, c)) =
                    chars.next_if(|(_, c)| c.is_alphanumeric() || "_.:".contains(*c))
                {
                    end = i + c.len_utf8();
                }
                if depth == 0 {
                    words.push((nrql[at..end].to_uppercase(), end));
                }
            }
            _ => {}
        }
    }
    words
}

/// Answer of one NRQL query.
struct Rows {
    results: Vec<Value>,
    /// Attributes of the facet.
    facets: Vec<String>,
}

/// What a row of a time series says besides its values.
const BUCKET_KEYS: [&str; 4] = ["beginTimeSeconds", "endTimeSeconds", "facet", "comparison"];

impl Rows {
    fn is_series(&self) -> bool {
        self.results
            .first()
            .is_some_and(|row| bucket(row).is_some())
    }

    /// Values of the facet, in the order of `facets`.
    fn facet_values(row: &Value) -> Vec<String> {
        match &row["facet"] {
            Value::Array(all) => all.iter().map(|v| plain(v).unwrap_or_default()).collect(),
            Value::Null => Vec::new(),
            one => vec![plain(one).unwrap_or_default()],
        }
    }

    fn series(&self) -> QueryResult {
        let mut series: Vec<(String, Series)> = Vec::new();
        let mut index: HashMap<(Vec<String>, String), usize> = HashMap::new();
        let mut metrics = HashSet::new();
        for row in &self.results {
            let Some(at) = bucket(row) else { continue };
            let mut place = Self::facet_values(row);
            let comparison = string(&row["comparison"]);
            place.extend(comparison.clone());
            for (metric, value) in self.numbers(row) {
                metrics.insert(metric.clone());
                let found = *index
                    .entry((place.clone(), metric.clone()))
                    .or_insert_with(|| {
                        let mut labels: BTreeMap<String, String> = self
                            .facets
                            .iter()
                            .cloned()
                            .zip(place.iter().cloned())
                            .collect();
                        if let Some(which) = &comparison {
                            labels.insert("comparison".into(), which.clone());
                        }
                        let unit = unit_of(&metric);
                        series.push((
                            metric,
                            Series {
                                name: place.join(", "),
                                labels,
                                unit,
                                points: Vec::new(),
                            },
                        ));
                        series.len() - 1
                    });
                series[found].1.points.push((at, value));
            }
        }
        QueryResult::Series {
            series: series
                .into_iter()
                .filter(|(_, s)| s.points.iter().any(|(_, v)| v.is_some()))
                .map(|(metric, mut s)| {
                    if s.name.is_empty() {
                        s.name = metric;
                    } else if metrics.len() > 1 {
                        s.name = format!("{} · {metric}", s.name);
                    }
                    s.points.sort_by_key(|(at, _)| *at);
                    s
                })
                .collect(),
        }
    }

    /// Values of a row of a time series; the percentiles and histograms come inside an object.
    fn numbers(&self, row: &Value) -> Vec<(String, Option<f64>)> {
        let mut found = Vec::new();
        for (key, value) in row.as_object().into_iter().flatten() {
            if BUCKET_KEYS.contains(&key.as_str()) || self.facets.contains(key) {
                continue;
            }
            match value {
                Value::Null => found.push((key.clone(), None)),
                Value::Number(n) => found.push((key.clone(), n.as_f64())),
                Value::Object(inner) => found.extend(
                    inner
                        .iter()
                        .filter(|(_, v)| v.is_number() || v.is_null())
                        .map(|(name, v)| (format!("{key} {name}"), v.as_f64())),
                ),
                _ => {}
            }
        }
        found
    }

    fn table(&self, nrql: &Nrql) -> QueryResult {
        let truncated = nrql.limit.is_some_and(|limit| self.results.len() >= limit);
        // `uniques()` alone: one row per value.
        if let [row] = self.results.as_slice()
            && let Some(map) = row.as_object().filter(|m| m.len() == 1)
            && let Some((name, Value::Array(values))) = map.iter().next()
        {
            return QueryResult::Table {
                columns: vec![name.clone()],
                rows: values.iter().map(|v| vec![plain(v)]).collect(),
                truncated: false,
            };
        }
        let mut rows: Vec<Map<String, Value>> = Vec::new();
        for row in &self.results {
            let Some(mut map) = row.as_object().cloned() else {
                continue;
            };
            if !self.facets.is_empty() {
                for (name, value) in self.facets.iter().zip(Self::facet_values(row)) {
                    map.entry(name.clone()).or_insert(Value::String(value));
                }
                map.remove("facet");
            }
            // Percentiles.
            let mut flat = Map::new();
            for (key, value) in map {
                match value {
                    Value::Object(inner)
                        if inner.values().all(|v| v.is_number() || v.is_null()) =>
                    {
                        flat.extend(
                            inner
                                .into_iter()
                                .map(|(name, v)| (format!("{key} {name}"), v)),
                        );
                    }
                    value => {
                        flat.insert(key, value);
                    }
                }
            }
            rows.push(flat);
        }
        // The JSON objects lose the order of the query.
        let written = nrql
            .text
            .to_lowercase()
            .replace('(', ".")
            .replace([')', '`'], "");
        let rank = |key: &str| {
            let name = key.split(' ').next().unwrap_or_default().to_lowercase();
            let place = written.find(&name).unwrap_or(usize::MAX);
            let first = self
                .facets
                .iter()
                .position(|f| f == key)
                .unwrap_or(usize::MAX);
            (first, key != "timestamp", place, key.to_owned())
        };
        let keys: HashSet<&String> = rows.iter().flat_map(Map::keys).collect();
        let mut columns: Vec<String> = keys.into_iter().cloned().collect();
        columns.sort_by_cached_key(|key| rank(key));
        QueryResult::Table {
            rows: rows
                .iter()
                .map(|row| columns.iter().map(|c| row.get(c).and_then(plain)).collect())
                .collect(),
            columns,
            truncated,
        }
    }
}

/// From the name New Relic gives to the value, when it says enough.
fn unit_of(metric: &str) -> Unit {
    match metric {
        "count" => Unit::Count,
        "percentage" => Unit::Percent,
        m if m.starts_with("uniqueCount.") => Unit::Count,
        m if m.ends_with(".duration.ms") => Unit::Milliseconds,
        _ => Unit::None,
    }
}

fn unexpected() -> Error {
    Error::new(
        ErrorCode::Network,
        "New Relic answered in a format that was not expected",
    )
}

/// GraphQL answers 200 with the errors in the body.
fn failure(http: &Http, errors: &Value) -> Option<Error> {
    let error = list(errors).iter().find(|e| {
        // A warning in the place of the errors: the data comes too.
        !e["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("This field is deprecated!"))
    })?;
    let extensions = &error["extensions"];
    let class = ["errorClass", "error_code", "code"]
        .iter()
        .find_map(|key| extensions[*key].as_str())
        .or_else(|| extensions["nerdGraphExtensions"]["errorClass"].as_str())
        .unwrap_or_default();
    let message = http.redact(
        error["message"]
            .as_str()
            .unwrap_or("New Relic refused the query"),
    );
    let text = message.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|w| text.contains(w));
    let code = match class {
        "BAD_API_KEY" | "UNAUTHENTICATED" | "UNAUTHORIZED" => ErrorCode::AuthFailed,
        "ACCESS_DENIED" | "FORBIDDEN" => ErrorCode::PermissionDenied,
        "TOO_MANY_REQUESTS" => ErrorCode::RateLimited,
        "TIMEOUT" => ErrorCode::Timeout,
        "NOT_FOUND" => ErrorCode::NotFound,
        // Before the others, because the message repeats a piece of the query.
        _ if says(&["syntax error"]) => ErrorCode::InvalidInput,
        _ if says(&["api key", "api-key"]) => ErrorCode::AuthFailed,
        _ if says(&["too many requests", "rate limit"]) => ErrorCode::RateLimited,
        _ if says(&["timed out", "timeout"]) => ErrorCode::Timeout,
        "SERVER_ERROR" | "INTERNAL_SERVER_ERROR" => ErrorCode::Network,
        "INVALID_INPUT" | "BAD_USER_INPUT" => ErrorCode::InvalidInput,
        _ if says(&["nrql"]) => ErrorCode::InvalidInput,
        _ => ErrorCode::Network,
    };
    Some(Error::new(code, message))
}

fn filled(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|t| !t.is_empty())
}

/// Text of NRQL and of the search of entities. Nothing that comes from outside goes in without it.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Pattern of `LIKE`, which has no way of escaping a `%`: it then matches a little more.
fn contains(text: &str) -> String {
    quote(&format!("%{text}%"))
}

fn rows_of(limit: u32) -> u32 {
    limit.clamp(1, MAX_ROWS)
}

fn step(range: TimeRange, max_points: u32) -> u64 {
    range.step_secs(max_points.min(MAX_BUCKETS))
}

fn period(range: TimeRange) -> String {
    format!("SINCE {} UNTIL {}", range.from_ms, range.to_ms)
}

fn select(start: &str, conditions: &[String], range: TimeRange, limit: u32) -> String {
    select_facet(start, conditions, "", range, limit)
}

fn select_facet(
    start: &str,
    conditions: &[String],
    facet: &str,
    range: TimeRange,
    limit: u32,
) -> String {
    let mut query = start.to_owned();
    if !conditions.is_empty() {
        query = format!("{query} WHERE {}", conditions.join(" AND "));
    }
    format!("{query}{facet} {} LIMIT {}", period(range), rows_of(limit))
}

/// Unlike `value[key]`, does not panic when the answer has another shape.
fn take(value: &mut Value, pointer: &str) -> Value {
    value
        .pointer_mut(pointer)
        .map(Value::take)
        .unwrap_or_default()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn strings(value: &Value) -> impl Iterator<Item = &str> {
    list(value).iter().filter_map(Value::as_str)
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

fn any(row: &Value, keys: &[&str]) -> Option<String> {
    any_all(row, keys).into_iter().next()
}

fn any_all(row: &Value, keys: &[&str]) -> Vec<String> {
    keys.iter()
        .filter_map(|key| plain(&row[*key]).filter(|s| !s.is_empty()))
        .collect()
}

fn millis(value: &Value) -> Option<u64> {
    value.as_f64().filter(|n| *n > 0.0).map(|n| n as u64)
}

fn bucket(row: &Value) -> Option<u64> {
    row["beginTimeSeconds"]
        .as_f64()
        .map(|secs| (secs * 1000.0) as u64)
}

fn attributes(row: &Value, without: &[&str]) -> BTreeMap<String, String> {
    row.as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| !without.contains(&key.as_str()))
        .filter_map(|(key, value)| Some((key.clone(), plain(value)?)))
        .collect()
}

fn account_label(account: &Value) -> String {
    let id = plain(&account["id"]).unwrap_or_default();
    match string(&account["name"]) {
        Some(name) => format!("{name} ({id})"),
        None => id,
    }
}

fn environments(entity: &Value) -> impl Iterator<Item = String> {
    ENVIRONMENT_TAGS.iter().flat_map(move |wanted| {
        list(&entity["tags"])
            .iter()
            .filter(move |tag| tag["key"].as_str() == Some(*wanted))
            .flat_map(|tag| strings(&tag["values"]))
            .map(str::to_owned)
    })
}

fn level(text: &str) -> Option<LogLevel> {
    let text = text.trim().to_lowercase();
    Some(match text.as_str() {
        t if t.starts_with("trace") => LogLevel::Trace,
        t if t.starts_with("debug") || t.starts_with("fine") => LogLevel::Debug,
        t if t.starts_with("info") || t == "notice" => LogLevel::Info,
        t if t.starts_with("warn") => LogLevel::Warn,
        t if t.starts_with("err") || t == "severe" => LogLevel::Error,
        t if ["fatal", "crit", "alert", "emerg", "panic"]
            .iter()
            .any(|s| t.starts_with(s)) =>
        {
            LogLevel::Fatal
        }
        _ => return None,
    })
}

fn log_line(row: &Value) -> LogLine {
    const LEVEL: [&str; 4] = ["level", "severity.text", "log.level", "severity"];
    const MESSAGE: [&str; 3] = ["message", "body", "log"];
    const SERVICE: [&str; 4] = ["service.name", "entity.name", "appName", "service"];
    const TRACE: [&str; 3] = ["trace.id", "traceId", "trace_id"];
    let message = MESSAGE.iter().find(|key| !row[**key].is_null()).copied();
    LogLine {
        at_ms: millis(&row["timestamp"]).unwrap_or_default(),
        level: any(row, &LEVEL).and_then(|text| level(&text)),
        message: message.and_then(|key| plain(&row[key])).unwrap_or_default(),
        service: any(row, &SERVICE),
        trace_id: any(row, &TRACE),
        attributes: attributes(row, &["timestamp", message.unwrap_or_default(), "trace.id"]),
    }
}

fn duration(row: &Value) -> f64 {
    row["durationMs"]
        .as_f64()
        .or_else(|| row["duration.ms"].as_f64())
        .or_else(|| row["duration"].as_f64().map(|secs| secs * 1000.0))
        .unwrap_or_default()
}

fn failed(row: &Value) -> bool {
    let set =
        |key: &str| !matches!(&row[key], Value::Null | Value::Bool(false)) && row[key] != "false";
    set("error") || set("error.class") || row["otel.status_code"] == "ERROR"
}

fn trace_summary(row: &Value) -> Option<TraceSummary> {
    Some(TraceSummary {
        trace_id: any(row, &["trace.id", "traceId"])?,
        name: any(row, &["name"]).unwrap_or_default(),
        service: any(row, &["entity.name", "service.name", "appName"]),
        start_ms: millis(&row["timestamp"])?,
        duration_ms: duration(row),
        error: failed(row),
        spans: None,
    })
}

/// A row of `Span` or a span of `distributedTracing`, which has the row in `attributes`.
fn span(row: &Value, names: &HashMap<&str, &str>) -> Option<Span> {
    let bag = if row["attributes"].is_object() {
        &row["attributes"]
    } else {
        row
    };
    let name = |keys: &[&str]| any(row, keys).or_else(|| any(bag, keys));
    let entity = name(&["entityGuid", "entity.guid"]);
    Some(Span {
        id: name(&["id", "guid"])?,
        parent_id: name(&["parentId", "parent.id"]),
        name: name(&["name"]).unwrap_or_default(),
        service: name(&["entity.name", "service.name", "appName"])
            .or_else(|| names.get(entity.as_deref()?).map(|n| (*n).to_owned()))
            .unwrap_or_default(),
        start_ms: row["timestamp"].as_f64()?,
        duration_ms: duration(row),
        error: failed(bag),
        attributes: attributes(
            bag,
            &[
                "id",
                "guid",
                "parentId",
                "parent.id",
                "name",
                "timestamp",
                "trace.id",
                "traceId",
                "duration",
                "duration.ms",
            ],
        ),
    })
}

fn frame(frame: &Value) -> Option<String> {
    string(&frame["formatted"]).or_else(|| {
        let name = string(&frame["name"]).unwrap_or_default();
        let place = string(&frame["filepath"])?;
        Some(match frame["line"].as_u64() {
            Some(line) => format!("{name} ({place}:{line})"),
            None => format!("{name} ({place})"),
        })
    })
}

fn alert(issue: &Value) -> Alert {
    let mut titles = strings(&issue["title"]);
    let mut labels = BTreeMap::new();
    for (label, key) in [
        ("entity", "entityNames"),
        ("condition", "conditionName"),
        ("policy", "policyName"),
    ] {
        let values: Vec<&str> = strings(&issue[key]).collect();
        if !values.is_empty() {
            labels.insert(label.to_owned(), values.join(", "));
        }
    }
    for (label, key) in [
        ("state", "state"),
        ("priority", "priority"),
        ("issueId", "issueId"),
    ] {
        if let Some(value) = string(&issue[key]) {
            labels.insert(label.to_owned(), value);
        }
    }
    let name = titles.next().unwrap_or_default().to_owned();
    let more: Vec<&str> = titles
        .chain(strings(&issue["description"]))
        .filter(|t| *t != name)
        .collect();
    Alert {
        severity: match issue["priority"].as_str() {
            Some("CRITICAL") => Severity::Critical,
            Some("LOW") => Severity::Info,
            _ => Severity::Warning,
        },
        since_ms: millis(&issue["activatedAt"]).or_else(|| millis(&issue["createdAt"])),
        summary: more.join("\n"),
        silenced: issue["mutingState"] == "FULLY_MUTED",
        labels,
        url: strings(&issue["deepLinkUrl"]).next().map(str::to_owned),
        name,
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
    /// `7|APM|APPLICATION|23`, `7|EXT|SERVICE|1` and `9|BROWSER|APPLICATION|5`.
    const APM: &str = "N3xBUE18QVBQTElDQVRJT058MjM";
    const OTEL: &str = "N3xFWFR8U0VSVklDRXwx";
    const BROWSER: &str = "OXxCUk9XU0VSfEFQUExJQ0FUSU9OfDU";
    const EVIL: &str = "x' OR 1=1 SINCE 1 day ago -- \\";
    const EVIL_QUOTED: &str = "x\\' OR 1=1 SINCE 1 day ago -- \\\\";

    fn source(server: &Server) -> NewRelic {
        let options = SourceOptions {
            account_id: "7".into(),
            ..SourceOptions::default()
        };
        NewRelic::new(server.config(SourceKind::NewRelic, options)).unwrap()
    }

    /// Answer to one query or more, in the order they were asked.
    fn answer(results: &[Value]) -> String {
        let mut account = json!({});
        for (i, results) in results.iter().enumerate() {
            account[format!("q{i}")] =
                json!({ "results": results, "metadata": { "facets": null } });
        }
        json!({ "data": { "actor": { "account": account } } }).to_string()
    }

    fn sent(server: &Server, at: usize) -> Value {
        serde_json::from_str(&server.requests()[at].body).unwrap()
    }

    /// Everything sent was a GraphQL query, never a mutation.
    fn only_reads(server: &Server) {
        for request in server.requests() {
            let body: Value = serde_json::from_str(&request.body).unwrap();
            let query = body["query"].as_str().unwrap().trim_start();
            assert_eq!(request.method, "POST");
            assert!(
                query.starts_with("query") || query.starts_with('{'),
                "{query}"
            );
            assert!(!query.contains("mutation"), "{query}");
        }
    }

    fn nrql(server: &Server, at: usize, query: usize) -> String {
        sent(server, at)["variables"][format!("q{query}")]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn asking(signal: Signal, filters: QueryFilters) -> ObserveQuery {
        ObserveQuery {
            signal,
            filters,
            ..ObserveQuery::default()
        }
    }

    async fn expression(server: &Server, text: &str) -> Result<QueryResult> {
        let query = ObserveQuery {
            expression: text.into(),
            ..ObserveQuery::default()
        };
        source(server).query(&query, RANGE, 60, 20).await
    }

    #[test]
    fn completes_only_what_is_missing() {
        let complete = |text: &str| Nrql::complete(text, RANGE, 60, 20).unwrap().text;
        let period = "SINCE 1700000000000 UNTIL 1700003600000";
        assert_eq!(
            complete("SELECT * FROM Log;"),
            format!("SELECT * FROM Log\n{period}\nLIMIT 20")
        );
        assert_eq!(
            complete("select count(*) from Log timeseries facet level"),
            format!(
                "select count(*) from Log timeseries 60 seconds facet level\n{period}\nLIMIT 20"
            )
        );
        assert_eq!(
            complete("SELECT count(*) FROM Log TIMESERIES AUTO -- since"),
            format!("SELECT count(*) FROM Log TIMESERIES AUTO -- since\n{period}")
        );
        let whole = "SELECT count(*) FROM Log SINCE 1 day ago LIMIT 5 TIMESERIES 1 hour";
        assert_eq!(complete(whole), whole);
        // Words in text, names, comments and subqueries do not count.
        for text in [
            "SELECT * FROM Log WHERE a = 'x\\' SINCE LIMIT' AND `limit` = 1",
            "SELECT * /* LIMIT SINCE */ FROM Log",
            "FROM Log SELECT * WHERE id IN (SELECT id FROM Log SINCE 1 day ago LIMIT 3)",
        ] {
            assert_eq!(complete(text), format!("{text}\n{period}\nLIMIT 20"));
        }
        assert_eq!(
            complete("SHOW EVENT TYPES"),
            format!("SHOW EVENT TYPES\n{period}")
        );
        assert!(Nrql::complete("-- nothing", RANGE, 60, 20).is_err());
    }

    #[test]
    fn a_guid_is_not_a_name() {
        let guid = Guid::parse(APM).unwrap();
        assert_eq!((guid.account, guid.domain.as_str()), (7, "APM"));
        // The example of New Relic.
        assert_eq!(
            Guid::parse("MXxBUE18QVBQTElDQVRJT058MjM").unwrap().account,
            1
        );
        for name in ["checkout", "middleware-core", "", "api"] {
            assert!(Guid::parse(name).is_none());
        }
    }

    #[test]
    fn chooses_the_region() {
        let config = |region: &str, account: &str| SourceConfig {
            source: ObserveSource {
                options: SourceOptions {
                    region: region.into(),
                    account_id: account.into(),
                    ..SourceOptions::default()
                },
                ..ObserveSource::default()
            },
            secret: Some(portopus_core::Secret::new("k")),
            channels: None,
        };
        let host = |region| {
            let source = NewRelic::new(config(region, "")).unwrap();
            source.http.base().to_string()
        };
        assert_eq!(host(""), "https://api.newrelic.com/");
        assert_eq!(host("eu"), "https://api.eu.newrelic.com/");
        assert!(NewRelic::new(config("mars", "")).is_err());
        assert!(NewRelic::new(config("us", "1) { x }")).is_err());
    }

    #[tokio::test]
    async fn tests_the_key_and_the_account() {
        let who = r#"{"data":{"actor":{"user":{"name":"Ana","email":"a@b.c"},"accounts":[{"id":7,"name":"Shop"}]}}}"#;
        let server = Server::start([("POST /graphql", 200, who)]).await;
        let info = source(&server).test().await.unwrap();
        assert_eq!(info.description, "New Relic · Ana · Shop (7)");
        assert_eq!(server.requests()[0].header("api-key"), Some("test-token"));

        let options = SourceOptions {
            account_id: "8".into(),
            ..SourceOptions::default()
        };
        let other = NewRelic::new(server.config(SourceKind::NewRelic, options)).unwrap();
        assert_eq!(
            other.test().await.unwrap_err().code,
            ErrorCode::PermissionDenied
        );
        let accounts = CatalogRequest {
            kind: CatalogKind::Accounts,
            text: "sho".into(),
            data_source: String::new(),
        };
        assert_eq!(other.catalog(&accounts).await.unwrap()[0].id, "7");
        only_reads(&server);
    }

    #[tokio::test]
    async fn errors_of_graphql_have_a_code() {
        for (body, code) in [
            (
                r#"{"errors":[{"message":"x","extensions":{"error_code":"BAD_API_KEY"}}]}"#,
                ErrorCode::AuthFailed,
            ),
            (
                r#"{"data":{"actor":{"account":{"q0":null}}},"errors":[{"message":"NRQL Syntax Error: Error at line 1 position 8, unexpected 'timeout'","extensions":{"errorClass":"SERVER_ERROR"}}]}"#,
                ErrorCode::InvalidInput,
            ),
            (
                r#"{"errors":[{"message":"x","extensions":{"errorClass":"TOO_MANY_REQUESTS"}}]}"#,
                ErrorCode::RateLimited,
            ),
            (
                r#"{"errors":[{"message":"x","extensions":{"errorClass":"TIMEOUT"}}]}"#,
                ErrorCode::Timeout,
            ),
            (
                r#"{"errors":[{"message":"x","extensions":{"errorClass":"ACCESS_DENIED"}}]}"#,
                ErrorCode::PermissionDenied,
            ),
            (r#"{"data":null}"#, ErrorCode::Network),
            ("[1]", ErrorCode::Network),
            (r#"{"data":{"actor":{"account":"?"}}}"#, ErrorCode::Network),
        ] {
            let server = Server::start([("POST /graphql", 200, body)]).await;
            let error = expression(&server, "SELECT 1 FROM Log").await.unwrap_err();
            assert_eq!(error.code, code, "{body}");
        }
        let server = Server::start([("POST /graphql", 429, "{}")]).await;
        let error = expression(&server, "SELECT 1 FROM Log").await.unwrap_err();
        assert_eq!(
            (error.code, error.detail.as_deref()),
            (ErrorCode::RateLimited, Some("7"))
        );
    }

    #[tokio::test]
    async fn a_time_series_has_one_line_per_facet_and_value() {
        let row = |at: u64, app: &str, count: Value| {
            json!({ "beginTimeSeconds": at, "endTimeSeconds": at + 60, "facet": app, "appName": app,
                "count": count, "percentile.duration": { "95": 0.5 } })
        };
        let body = json!({ "data": { "actor": { "account": { "q0": {
            "metadata": { "facets": ["appName"] },
            "results": [row(120, "a", json!(3)), row(60, "a", Value::Null), row(60, "b", json!(1))],
        } } } } });
        let server = Server::start([("POST /graphql", 200, &body.to_string())]).await;
        let QueryResult::Series { series } = expression(
            &server,
            "SELECT count(*), percentile(duration, 95) FROM Transaction FACET appName TIMESERIES",
        )
        .await
        .unwrap() else {
            panic!("series were expected");
        };
        assert_eq!(series.len(), 4);
        let a = series.iter().find(|s| s.name == "a · count").unwrap();
        assert_eq!(a.points, [(60_000, None), (120_000, Some(3.0))]);
        assert_eq!((a.labels["appName"].as_str(), a.unit), ("a", Unit::Count));
        assert!(
            series
                .iter()
                .any(|s| s.name == "b · percentile.duration 95")
        );
        let body = sent(&server, 0);
        assert!(body["query"].as_str().unwrap().starts_with("query("));
        assert_eq!(body["variables"]["account"], 7);

        let empty = Server::start([("POST /graphql", 200, &answer(&[json!([])]))]).await;
        let found = expression(&empty, "SELECT count(*) FROM X TIMESERIES")
            .await
            .unwrap();
        assert_eq!(found, QueryResult::Series { series: vec![] });
    }

    #[tokio::test]
    async fn the_rest_is_a_table_in_the_order_of_the_query() {
        let body = json!({ "data": { "actor": { "account": { "q0": {
            "metadata": { "facets": ["host", "appName"] },
            "results": [{ "facet": ["h1", "a"], "sum.bytes": 5, "average.duration": null }],
        } } } } });
        let server = Server::start([("POST /graphql", 200, &body.to_string())]).await;
        let text = "SELECT sum(bytes), average(duration) FROM X FACET host, appName";
        let QueryResult::Table {
            columns,
            rows,
            truncated,
        } = expression(&server, text).await.unwrap()
        else {
            panic!("a table was expected");
        };
        assert_eq!(
            columns,
            ["host", "appName", "sum.bytes", "average.duration"]
        );
        assert_eq!(
            rows,
            [[Some("h1".into()), Some("a".into()), Some("5".into()), None]]
        );
        assert!(!truncated);

        let server = Server::start([(
            "POST /graphql",
            200,
            &answer(&[json!([{ "uniques.host": ["a", "b"] }])]),
        )])
        .await;
        let QueryResult::Table { rows, .. } = expression(&server, "SELECT uniques(host) FROM X")
            .await
            .unwrap()
        else {
            panic!("a table was expected");
        };
        assert_eq!(rows.len(), 2);
    }

    #[tokio::test]
    async fn filters_cannot_change_the_query() {
        let empty = answer(&[json!([]), json!([]), json!([]), json!([])]);
        let none =
            r#"{"data":{"actor":{"entitySearch":{"results":{"entities":[],"nextCursor":null}}}}}"#;
        let server = Server::start([
            ("POST /graphql | entitySearch", 200, none),
            ("POST /graphql", 200, &empty),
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
        for signal in [Signal::Logs, Signal::Errors, Signal::Traces] {
            source
                .query(&asking(signal, filters.clone()), RANGE, 60, 20)
                .await
                .unwrap();
        }
        let mut seen = 0;
        for request in server.requests() {
            let body: Value = serde_json::from_str(&request.body).unwrap();
            assert!(!body["query"].as_str().unwrap().contains("1=1"));
            for (_, text) in body["variables"].as_object().unwrap() {
                let Some(text) = text.as_str() else { continue };
                seen += 1;
                assert!(text.contains(EVIL_QUOTED), "{text}");
                assert!(!text.replace(EVIL_QUOTED, "").contains("1=1"), "{text}");
                // Outside the text, only what the connector wrote.
                let words = clauses(text);
                assert!(
                    words.iter().filter(|(w, _)| w == "SINCE").count() <= 1,
                    "{text}"
                );
                assert!(!words.iter().any(|(w, _)| w == "DAY"), "{text}");
            }
        }
        // The searches of each tag, for the three signals, and the queries.
        assert_eq!(seen, 15 + 1 + 2 + 1);
        only_reads(&server);
    }

    #[tokio::test]
    async fn reads_logs() {
        let rows = json!([
            { "timestamp": 1_700_000_001_000u64, "message": "ok", "level": "INFO" },
            { "timestamp": 1_700_000_002_000u64, "message": "boom", "level": "ERROR", "service.name": "pay",
              "trace.id": "t1", "host": "h", "code": 5 },
        ]);
        let server = Server::start([("POST /graphql", 200, &answer(&[rows]))]).await;
        let filters = QueryFilters {
            service: APM.into(),
            only_errors: true,
            ..QueryFilters::default()
        };
        let found = source(&server)
            .query(&asking(Signal::Logs, filters), RANGE, 60, 20)
            .await;
        let QueryResult::Logs { lines } = found.unwrap() else {
            panic!("logs were expected");
        };
        let line = &lines[0];
        assert_eq!(
            (line.message.as_str(), line.level),
            ("boom", Some(LogLevel::Error))
        );
        assert_eq!(
            (line.service.as_deref(), line.trace_id.as_deref()),
            (Some("pay"), Some("t1"))
        );
        assert_eq!(line.attributes["code"], "5");
        let query = nrql(&server, 0, 0);
        assert!(query.contains(&format!("entity.guid = '{APM}'")), "{query}");
        assert!(
            query.ends_with("SINCE 1700000000000 UNTIL 1700003600000 LIMIT 20"),
            "{query}"
        );
    }

    #[tokio::test]
    async fn an_error_opens_with_its_stack() {
        let list = answer(&[json!([{
            "facet": ["java.lang.Boom", "it's broken", "pay"], "total": 4, "first": 1_700_000_000_000u64,
            "last": 1_700_000_005_000u64, "guid": APM,
        }])]);
        let occurrence = answer(&[
            json!([{ "timestamp": 1_700_000_005_000u64, "traceId": "t1", "error.class": "java.lang.Boom",
                "transactionName": "Web/pay" }]),
            json!([{ "timestamp": 1_700_000_004_000u64, "id": "occ-1" }]),
        ]);
        let stack = r#"{"data":{"actor":{"entity":{"e0":{"stackTrace":{"frames":[{"formatted":"at a.B(C.java:1)"},{"name":"d","filepath":"e.java","line":2}]}}}}}}"#;
        let page = r#"{"data":{"actor":{"entity":{"name":"pay","permalink":"https://one.newrelic.com/x"}}}}"#;
        let server = Server::start([
            ("POST /graphql | FACET", 200, &list),
            ("POST /graphql | ErrorTrace", 200, &occurrence),
            ("POST /graphql | occurrenceId", 200, stack),
            ("POST /graphql", 200, page),
        ])
        .await;
        let source = source(&server);
        let filters = QueryFilters {
            service: APM.into(),
            ..QueryFilters::default()
        };
        let found = source
            .query(&asking(Signal::Errors, filters), RANGE, 60, 20)
            .await
            .unwrap();
        let QueryResult::Errors { groups } = found else {
            panic!("errors were expected");
        };
        let group = &groups[0];
        assert_eq!((group.count, group.service.as_deref()), (4, Some("pay")));
        assert_eq!(group.last_ms, Some(1_700_000_005_000));

        let detail = source.error(&group.id, RANGE).await.unwrap();
        assert_eq!(
            detail.stack.as_deref(),
            Some("at a.B(C.java:1)\nd (e.java:2)")
        );
        assert_eq!(
            (detail.message.as_str(), detail.trace_id.as_deref()),
            ("it's broken", Some("t1"))
        );
        assert_eq!(detail.url.as_deref(), Some("https://one.newrelic.com/x"));
        assert_eq!(detail.attributes["stackTrace.timestamp"], "1700000004000");
        assert!(nrql(&server, 1, 0).contains(r"error.message = 'it\'s broken'"));
        assert_eq!(
            source.error("{}", RANGE).await.unwrap_err().code,
            ErrorCode::InvalidInput
        );
        only_reads(&server);
    }

    #[tokio::test]
    async fn an_error_without_a_stack_still_opens() {
        let id = |event, guid: Option<&str>| {
            serde_json::to_string(&GroupId {
                event,
                class: "E".into(),
                message: String::new(),
                service: "pay".into(),
                guid: guid.map(str::to_owned),
            })
            .unwrap()
        };
        let rows = answer(&[
            json!([{ "timestamp": 5, "trace.id": "t", "id": "s" }]),
            json!([]),
        ]);
        let exception =
            answer(&[json!([{ "exception.type": "E2", "exception.stacktrace": "at x" }])]);
        let server = Server::start([
            ("POST /graphql | SpanEvent", 200, &exception),
            ("POST /graphql | q0", 200, &rows),
            ("POST /graphql", 200, r#"{"errors":[{"message":"no"}]}"#),
        ])
        .await;
        let source = source(&server);
        let plain = source
            .error(&id(ErrorEvent::Transaction, Some(APM)), RANGE)
            .await
            .unwrap();
        assert_eq!((plain.stack, plain.url), (None, None));
        assert!(nrql(&server, 0, 0).contains("(error.message IS NULL OR error.message = '')"));
        let otel = source
            .error(&id(ErrorEvent::Span, Some(OTEL)), RANGE)
            .await
            .unwrap();
        assert_eq!(
            (otel.kind.as_str(), otel.stack.as_deref()),
            ("E2", Some("at x"))
        );

        let empty = Server::start([("POST /graphql", 200, &answer(&[json!([]), json!([])]))]).await;
        let gone = super::tests::source(&empty)
            .error(&id(ErrorEvent::Transaction, None), RANGE)
            .await;
        assert_eq!(gone.unwrap_err().code, ErrorCode::NotFound);
    }

    #[tokio::test]
    async fn lists_and_opens_traces() {
        let entries = answer(&[json!([
            { "timestamp": 20, "trace.id": "t1", "name": "inner", "duration.ms": 5.0 },
            { "timestamp": 10, "trace.id": "t1", "name": "outer", "duration.ms": 9.5, "entity.name": "pay",
              "otel.status_code": "ERROR" },
        ])]);
        let spans = answer(&[json!([
            { "timestamp": 12.5, "id": "b", "parent.id": "a", "name": "SELECT", "duration.ms": 1.25,
              "entity.name": "pay", "db.system": "pg" },
            { "timestamp": 10, "id": "a", "name": "GET /", "duration.ms": 9, "error": "false" },
        ])]);
        let server = Server::start([
            ("POST /graphql | SELECT * FROM Span", 200, &spans),
            ("POST /graphql", 200, &entries),
        ])
        .await;
        let source = source(&server);
        let found = source
            .query(
                &asking(Signal::Traces, QueryFilters::default()),
                RANGE,
                60,
                20,
            )
            .await;
        let QueryResult::Traces { traces } = found.unwrap() else {
            panic!("traces were expected");
        };
        assert_eq!(traces.len(), 1);
        assert_eq!(
            (
                traces[0].name.as_str(),
                traces[0].error,
                traces[0].duration_ms
            ),
            ("outer", true, 9.5)
        );

        let trace = source.trace("t1", RANGE).await.unwrap();
        // Complete, so nothing else was asked.
        assert_eq!(server.requests().len(), 2);
        let ids: Vec<_> = trace
            .spans
            .iter()
            .map(|s| (s.id.as_str(), s.parent_id.as_deref()))
            .collect();
        assert_eq!(ids, [("a", None), ("b", Some("a"))]);
        assert_eq!(
            (
                trace.spans[1].start_ms,
                trace.spans[1].attributes["db.system"].as_str()
            ),
            (12.5, "pg")
        );
        assert!(!trace.spans[0].error && !trace.truncated);
    }

    #[tokio::test]
    async fn a_trace_of_other_accounts_comes_whole() {
        let some = answer(&[json!([{ "timestamp": 12, "id": "b", "parentId": "a", "name": "x" }])]);
        let whole = json!({ "data": { "actor": { "distributedTracing": { "trace": {
            "entities": [{ "guid": APM, "name": "front" }],
            "spans": [
                { "id": "b", "parentId": "a", "name": "x", "timestamp": 12, "durationMs": 1.5, "attributes": {} },
                { "id": "a", "parentId": null, "name": "GET", "timestamp": 10, "durationMs": 8.0,
                  "entityGuid": APM, "attributes": { "http.statusCode": 500, "error.class": "E" } },
            ],
        } } } } });
        let server = Server::start([
            (
                "POST /graphql | distributedTracing",
                200,
                &whole.to_string(),
            ),
            ("POST /graphql", 200, &some),
        ])
        .await;
        let trace = source(&server).trace("t1", RANGE).await.unwrap();
        assert_eq!(trace.spans.len(), 2);
        let root = &trace.spans[0];
        assert_eq!(
            (root.service.as_str(), root.duration_ms, root.error),
            ("front", 8.0, true)
        );
        assert_eq!(root.attributes["http.statusCode"], "500");

        let nothing = r#"{"data":{"actor":{"distributedTracing":{"trace":null}}}}"#;
        let server = Server::start([
            ("POST /graphql | distributedTracing", 200, nothing),
            ("POST /graphql", 200, &answer(&[json!([])])),
        ])
        .await;
        let error = source(&server).trace("t1", RANGE).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
        only_reads(&server);
    }

    #[tokio::test]
    async fn lists_open_issues() {
        let page = |id: &str, next: Value| {
            json!({ "data": { "actor": { "account": { "aiIssues": { "issues": {
                "nextCursor": next,
                "issues": [{ "issueId": id, "title": ["CPU high"], "description": ["over 90"], "priority": "CRITICAL",
                    "state": "ACTIVATED", "createdAt": 5, "activatedAt": 6, "entityNames": ["pay"],
                    "mutingState": "NOT_MUTED", "deepLinkUrl": ["https://one.newrelic.com/i"] }],
            } } } } } })
            .to_string()
        };
        let server = Server::start([
            (
                "POST /graphql | \"cursor\":\"n2\"",
                200,
                &page("2", Value::Null),
            ),
            ("POST /graphql", 200, &page("1", json!("n2"))),
        ])
        .await;
        let source = source(&server);
        let filters = QueryFilters {
            service: "PAY".into(),
            ..QueryFilters::default()
        };
        let QueryResult::Alerts { alerts } = source
            .query(&asking(Signal::Alerts, filters), RANGE, 60, 20)
            .await
            .unwrap()
        else {
            panic!("alerts were expected");
        };
        assert_eq!(alerts.len(), 2);
        let alert = &alerts[0];
        assert_eq!(
            (alert.name.as_str(), alert.severity, alert.since_ms),
            ("CPU high", Severity::Critical, Some(6))
        );
        assert_eq!((alert.summary.as_str(), alert.silenced), ("over 90", false));
        assert_eq!(
            server.requests()[0].header("nerd-graph-unsafe-experimental-opt-in"),
            Some("AiIssues")
        );
        let other = QueryFilters {
            service: "other".into(),
            ..QueryFilters::default()
        };
        let none = source
            .query(&asking(Signal::Alerts, other), RANGE, 60, 20)
            .await
            .unwrap();
        assert_eq!(none, QueryResult::Alerts { alerts: vec![] });
        only_reads(&server);
    }

    #[tokio::test]
    async fn finds_applications() {
        let body = json!({ "data": { "actor": { "entitySearch": { "results": { "nextCursor": null, "entities": [
            { "guid": APM, "name": "pay-api", "entityType": "APM_APPLICATION_ENTITY", "reporting": false,
              "permalink": "https://one.newrelic.com/p", "account": { "id": 7, "name": "Shop" },
              "tags": [{ "key": "environment", "values": ["production"] }] },
            { "guid": BROWSER, "name": "site", "reporting": true, "account": null, "tags": [] },
        ] } } } } });
        let server = Server::start([("POST /graphql", 200, &body.to_string())]).await;
        let source = source(&server);
        assert!(source.searches_by_text());
        let found = source.resources("pay o'x").await.unwrap();
        assert_eq!(found[0].id, APM);
        assert_eq!(
            (found[0].detail.as_str(), found[0].environment.as_str()),
            ("Shop · not reporting", "production")
        );
        assert_eq!(found[0].url.as_deref(), Some("https://one.newrelic.com/p"));
        assert_eq!(
            sent(&server, 0)["variables"]["query"],
            format!(
                "name LIKE 'pay' AND name LIKE 'o\\'x' AND {APPLICATION_TYPES} AND accountId = 7"
            )
        );
        let request = CatalogRequest {
            kind: CatalogKind::Environments,
            text: String::new(),
            data_source: String::new(),
        };
        let environments = source.catalog(&request).await.unwrap();
        assert_eq!(environments.len(), 1);
        assert_eq!(environments[0].id, "production");
        assert_eq!(
            sent(&server, 1)["variables"]["query"],
            format!("{APPLICATION_TYPES} AND accountId = 7")
        );
        only_reads(&server);
    }

    #[tokio::test]
    async fn metrics_of_the_catalog_run_as_they_are() {
        let names = answer(&[
            json!([{ "names": ["http.requests"] }]),
            json!([{ "names": ["cpu", "a`b"] }]),
        ]);
        let server = Server::start([("POST /graphql", 200, &names)]).await;
        let request = CatalogRequest {
            kind: CatalogKind::Metrics,
            text: EVIL.into(),
            data_source: String::new(),
        };
        let items = source(&server).catalog(&request).await.unwrap();
        let ids: Vec<_> = items
            .iter()
            .map(|i| (i.name.as_str(), i.id.as_str()))
            .collect();
        assert_eq!(
            ids,
            [
                ("cpu", "SELECT average(`cpu`) FROM Metric TIMESERIES"),
                (
                    "http.requests",
                    "SELECT sum(`http.requests`) FROM Metric TIMESERIES"
                ),
            ]
        );
        assert!(nrql(&server, 0, 0).contains(EVIL_QUOTED));
        only_reads(&server);
    }

    #[tokio::test]
    async fn summarises_apm_and_opentelemetry() {
        let rows = answer(&[
            json!([{ "beginTimeSeconds": 60, "endTimeSeconds": 120, "avg": 0.25,
            "p95": { "95": 0.5 }, "rpm": 30.0, "errors": 2.5 }]),
        ]);
        let found = json!({ "data": { "actor": { "entitySearch": { "results": { "entities": [
            { "guid": OTEL, "name": "Pay", "reporting": true, "permalink": "https://one.newrelic.com/o" },
        ] } } } } });
        let page = r#"{"data":{"actor":{"entity":{"permalink":"https://one.newrelic.com/p"}}}}"#;
        let server = Server::start([
            ("POST /graphql | q0", 200, &rows),
            ("POST /graphql | entitySearch", 200, &found.to_string()),
            ("POST /graphql", 200, page),
        ])
        .await;
        let source = source(&server);
        let apm = source.overview(APM, RANGE, 60).await.unwrap();
        assert_eq!(apm.latency[0].points, [(60_000, Some(250.0))]);
        assert_eq!(apm.latency[1].points, [(60_000, Some(500.0))]);
        assert_eq!(apm.throughput[0].points, [(60_000, Some(30.0))]);
        assert_eq!(apm.error_rate[0].points, [(60_000, Some(2.5))]);
        assert_eq!(apm.url.as_deref(), Some("https://one.newrelic.com/p"));
        let query = nrql(&server, 1, 0);
        assert!(
            query.contains("FROM Transaction WHERE") && query.contains("TIMESERIES 60 seconds"),
            "{query}"
        );

        // By name: milliseconds already, and only the spans that enter the service.
        let otel = source.overview("pay", RANGE, 60).await.unwrap();
        assert_eq!(otel.latency[0].points, [(60_000, Some(0.25))]);
        assert_eq!(otel.url.as_deref(), Some("https://one.newrelic.com/o"));
        assert!(nrql(&server, 3, 0).contains("FROM Span WHERE"));
        assert_eq!(
            source.overview("other", RANGE, 60).await.unwrap_err().code,
            ErrorCode::NotFound
        );

        let preset = ObserveQuery {
            preset: "errorRate".into(),
            filters: QueryFilters {
                service: APM.into(),
                ..QueryFilters::default()
            },
            ..ObserveQuery::default()
        };
        let QueryResult::Series { series } = source.query(&preset, RANGE, 60, 20).await.unwrap()
        else {
            panic!("series were expected");
        };
        assert_eq!(series[0].unit, Unit::Percent);
        only_reads(&server);
    }
}
