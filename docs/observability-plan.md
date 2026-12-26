# Observability dashboards: plan

> **Status:** phases 0 to 3 and the generic HTTP source of phase 4 are implemented on `feature/observability`. The contract
> and the reasons for each choice are in the ADRs [0100](decisions/0100-one-contract-for-every-source.md) to
> [0104](decisions/0104-tools-for-agents.md), which win over this text where they differ. What was not tested against a real
> service is listed under [What is left](#what-is-left).

## Goal

Show metrics, logs, errors, traces and alerts from several tools inside Portopus, and connect them to the hosts already saved:

- **dashboards** made of widgets from different sources, to follow what is happening;
- an **Explore** screen, to investigate an error down to its trace, its logs and the server;
- the same queries offered to AI agents through **MCP**, without giving them the tokens.

Putting charts together is something Grafana already does. What Portopus adds is the host:

- from a CPU peak in a chart to the terminal of that server in one click;
- a Prometheus or Grafana without a public port, reached through the host's SSH tunnel;
- CPU, memory, disk, containers and services read over SSH, with no agent to install;
- the health of the saved databases, and widgets that are SQL queries on them.

### Out of scope

- Creating or editing alerts, marking deploys, installing agents or managing cloud resources. Sources are read-only, so the
  tools' own CLIs are still needed for that.
- Collecting or storing telemetry. Portopus queries what other tools keep, or reads the current state of a host.
- Replacing an uptime monitor. HTTP checks only run while the app is open.
- Embedding the original web interfaces. The CSP blocks frames ([ADR 0054](decisions/0054-csp-and-frozen-prototype.md)) and
  stays that way; widgets offer "open in Grafana" (or the equivalent) in the browser instead.

## Decisions

| Question | Decision |
|---|---|
| Order of the sources | Grafana and Prometheus, then SigNoz and New Relic, then the clouds. All can be tested for real |
| Size of the first delivery | all of phase 1, including Docker and database health |
| Metrics on the deck cards | yes, only for hosts already connected; the deck never opens a connection to get them |
| Sharing | personal sync, plus export to a file without credentials. No team dashboards |
| Investigation | an Explore screen for every source, with errors and traces from phase 2 |
| Search | the existing command palette (`Mod+K`) also finds what exists in the sources |
| MCP | shares the connectors and the limits of the dashboards; read-only |
| Widgets in sync | one record per widget, to be confirmed by the ADR in phase 0 |

## Sources

### Without a new credential

These reuse the connections already saved.

| Source | What it shows | How | Phase |
|---|---|---|---|
| Host over SSH | CPU, memory, disk, network | fixed read-only commands (`/proc`, `df`) | 1 |
| Docker over SSH | containers, CPU and memory, restarts, logs | the `docker` CLI on the host | 1, logs in 2 |
| Saved database | any SQL result | SQL, always read-only | 1 |
| Database health | connections, slow queries, locks, size, replication lag | fixed queries per database engine | 1 |
| systemd and journald over SSH | failed services, logs | `systemctl` and `journalctl` | 2 |
| HTTP and TLS check | up or down, response time, days until the certificate expires | a request from this computer or through the host | 2 |

### External tools

| Source | Query | Authentication | Phase |
|---|---|---|---|
| Grafana | its query API, which forwards to the data sources configured there | service account token | 1 |
| Prometheus and compatible | PromQL over HTTP | none, basic or bearer token | 1 |
| SigNoz | query API: metrics, logs, errors, traces | API key | 2 |
| New Relic | NRQL through NerdGraph (US and EU regions): metrics, logs, errors, traces | user key | 2 |
| Loki | LogQL over HTTP | none, basic or bearer token | 2 |
| Alertmanager | active alerts over HTTP | none, basic or bearer token | 2 |
| Google Cloud | Cloud Monitoring (PromQL), Cloud Logging, Error Reporting and Cloud Trace | token from the `gcloud` CLI | 3 |
| Azure | Azure Monitor metrics, Log Analytics (KQL) and Application Insights | token from the `az` CLI | 3 |
| AWS | CloudWatch metrics and logs, X-Ray | profile from the `aws` CLI | 3 |

VictoriaMetrics, Mimir and Thanos offer an API compatible with Prometheus and should work with the same connector. Each needs
a test before being announced as supported.

### What each source can offer

| Source | Metrics | Logs | Errors | Traces |
|---|---|---|---|---|
| New Relic, SigNoz | yes | yes | yes | yes |
| Grafana | yes | through Loki and others | from logs | through Tempo and others |
| Google Cloud | yes | yes | Error Reporting | Cloud Trace |
| Azure | yes | yes | Application Insights | Application Insights |
| AWS | yes | yes | from logs | X-Ray |
| Prometheus | yes | no | no | no |
| Loki | from logs | yes | from logs | no |
| Host and Docker over SSH | yes | yes | from logs | no |

A connector declares what it supports, and the interface hides the rest.

### On demand

Not scheduled; each one waits for someone who needs it.

| Source | Note |
|---|---|
| Generic HTTP | URL, token and the JSON field to show. Covers internal APIs without a connector for each |
| Sentry | recent errors per project |
| Zabbix | its hosts can be matched to the ones in Portopus |
| Datadog, Elastic and OpenSearch | each brings its own query language |
| GitHub Actions and GitLab CI | only deploy markers on the charts, not a CI panel |
| Kubernetes | pods, logs, exec and contexts are almost a product of their own: needs a separate plan |

### OpenTelemetry

It is not in the tables because it is not a queryable source: it defines how telemetry is produced and sent. The data is read
from the backend that receives it, so it is covered from phase 1 with Prometheus and from phase 2 with SigNoz.

## User experience

**Adding a source.** Choose the tool, paste the URL and the token, optionally choose the SSH host to go through, and test the
connection. For the clouds, Portopus uses the existing CLI login and lists projects, subscriptions or profiles. Sources that
reuse a saved host or database need no setup: they appear in the picker.

**Creating a dashboard.** Start from a template (host, web service, database) or from an empty one. Writing the query by hand
is the advanced mode; the usual path is choosing a metric from a list.

**Using it.**

- Each widget has its own source and query: New Relic latency, Google Cloud CPU and SigNoz errors on the same screen.
- Time range, refresh interval and variables (`environment`, `service`, `host`) belong to the dashboard and apply to all.
- Widget types: time series, single number, table, logs and alert list.
- A source that fails shows the error in its own widgets only. The last data stays visible, marked as old.
- A widget linked to a host offers its terminal, files and databases.
- A dashboard opens as a pane, so it can sit beside a terminal and be saved in a workspace.

**Exploring.** Choose a source and a signal (logs, errors or traces), filter, and go deeper:

1. errors grouped by type and message, with count and first and last occurrence;
2. one occurrence, with its stack trace and attributes;
3. its trace, as a waterfall of spans;
4. the logs of that trace, from the same source or another one;
5. the linked host: terminal, files, databases.

Simple filters (service, environment, period, only errors, text) are the same for every source, and Portopus translates them.
Advanced queries are written in the tool's own language: NRQL, PromQL, LogQL, KQL. A query can become a widget.

Moving between sources needs something in common. A `trace_id` present on both sides gives an exact match; without it,
Portopus suggests the same service and time, and says that the match is approximate.

**Searching.** The command palette already finds hosts, databases and snippets. It also finds what exists in the sources:
typing `middleware-core` lists, for example:

| Result | Opens |
|---|---|
| middleware-core · application · New Relic · production | its page |
| middleware-core · service · SigNoz · staging | its page |
| middleware-core · dashboard · Grafana | the dashboard in the browser |
| middleware-core · container · host `app-01` | its state, and its logs from phase 2 |

- The page of an application shows response time, throughput and error rate, with its errors, logs and traces: it is Explore
  filtered by that service.
- Each result shows its source, account and environment, because names repeat. The same service in two sources stays as two
  results; joining them is a choice of the user, never a guess from the name.
- Results already saved in Portopus appear at once. Names from the sources come from a list kept in memory, renewed in the
  background; sources with too many items are searched on their own API, after a pause in typing.
- A slow or failing source does not hold the others: the palette says which one did not answer.
- Searching never opens an SSH connection. Containers and sources behind a tunnel appear only when the host is connected.
- It finds names, not the content of logs. For that, the last result is "search for this text in the logs", which opens Explore.
- An application can be marked as a favourite and linked to a host.

**On the deck.** The card of a connected host shows a short summary of CPU, memory and disk. It reuses the open connection, and
the summary goes away when the host disconnects. It can be turned off in the settings.

**Sharing.** Exporting writes a file with the dashboard, its widgets and the name and kind of each source. It never includes
tokens, addresses or hosts. Queries go as written, so the export warns that they may contain internal names. On import, the
person links each source to one of their own; widgets left without a source say so.

## Architecture

A new crate, `crates/observe`, depends only on `core` and knows nothing about Tauri. Like `db` and `transfer`, it reaches
hosts through the `SshChannels` trait. SQL and database health widgets are connected to `crates/db` in `src-tauri`, so the
crates stay independent.

All requests leave from Rust. The frontend never receives a token, and the CSP does not change.

### Connector contract

```rust
#[async_trait]
pub trait TelemetrySource: Send + Sync {
    fn capabilities(&self) -> Capabilities;
    async fn test(&self, cancel: CancellationToken) -> Result<SourceInfo>;
    /// Applications, dashboards, containers: feeds the command palette.
    async fn search(&self, request: SearchRequest, cancel: CancellationToken) -> Result<Vec<Resource>>;
    /// Metrics, labels, data sources: feeds the pickers.
    async fn catalog(&self, request: CatalogRequest, cancel: CancellationToken) -> Result<Vec<CatalogItem>>;
    async fn query(&self, request: QueryRequest, cancel: CancellationToken) -> Result<QueryResult>;
}

pub enum QueryResult {
    Series(Vec<Series>), // name, labels, unit, points
    Table(Table),        // values as text, as in ADR 0042
    Logs(Vec<LogLine>),
    Alerts(Vec<Alert>),
    Errors(Vec<ErrorGroup>),
    Trace(Trace),        // spans, parents, durations, attributes
}
```

Charts only know `QueryResult`, so a new source does not touch the interface beyond its form and query editor. The dashboard
sends the time range and a maximum number of points; each connector turns them into the step its API expects.

### Saved records

| Record | Main fields | Syncs |
|---|---|---|
| `Source` | name, kind, URL, `host_id` for the tunnel, `secret_id`, kind-specific options | yes |
| `Dashboard` | name, group, time range, refresh interval, variables | yes |
| `Widget` | `dashboard_id`, position, type, source, query, linked host | yes |

- Tokens are `Secret` records: they follow the existing rule and only sync if the user turns that on.
- All three are new `EntityKind`s. The store already tolerates unknown kinds when syncing; a test must confirm that an older
  version carries these records without losing them.
- Merge is per top-level field, so a list of widgets inside the dashboard would conflict when two devices edit different
  widgets. With one record each, both edits survive. The cost is handling widgets whose dashboard was deleted on another
  device, and positions that overlap after a merge: the first are removed, the second are rearranged when drawn.
- Favourite applications and their links to hosts are saved and synced. The ADR decides whether they are a record of their own.
- Query results and the names used by the search are cached in memory only and never written to disk.

### Running queries

One scheduler in Rust serves every open dashboard:

- identical queries are made once and shared between widgets;
- there is a concurrency limit and a minimum interval per source;
- refreshing pauses when the pane is hidden or the window is minimised;
- rate-limit answers cause backoff, honouring `Retry-After`;
- closing the pane or changing the time range cancels what is running.

### Interface

- A `dashboard` pane kind in `src/lib/layout.ts`, a view and a sources page.
- A chart library drawing on canvas, loaded only when a dashboard opens. uPlot is the first candidate: compare bundle size,
  CSP compatibility and accessibility before choosing.
- Series colours come from the design tokens and work in every theme.
- The simulator (`dev/mock/ipc.ts`) answers with sample data for every widget type.

## MCP

Portopus is expected to have an MCP server. This plan does not cover the server, only what observability offers through it. Its
tools call the same `crates/observe` as the interface, so every source works without extra code per tool.

| Tool | What it does |
|---|---|
| `list_sources` | sources the agent may use and what each supports |
| `search_resources` | applications, dashboards and containers by name |
| `search_logs`, `list_errors` | common filters, any source |
| `get_error`, `get_trace` | details of one item |
| `query` | a query in the source's own language, read-only |

With them an agent can answer "why is checkout returning 500?" by crossing New Relic errors, container logs and database locks.

- **Off by default.** The user allows each source, host and database. Hosts marked as production need their own permission.
- **No credentials.** Tokens never appear in answers. With the vault locked, every tool refuses.
- **Limits.** Maximum rows and period, and the same cache and rate limits as the dashboards.
- **Record.** The user can see which queries the agent made, when and on which source. Results are not kept.
- **Privacy.** Results go to the model's provider and may contain personal data. The permission screen says so, and common
  secrets (tokens, passwords, authorization headers) are masked. Masking is a help, not a guarantee.
- **Prompt injection.** Logs may contain text written by an attacker. Results are marked as untrusted data, and these tools
  cannot change anything. Other MCP tools, such as running commands, must ask for confirmation on their own.

## Security

- Ask for the least privilege: a Viewer token in Grafana, read-only roles in the clouds. The form says which one.
- Plain HTTP with a token is refused, unless it goes through an SSH tunnel or to the local machine, or the user confirms it.
- TLS certificates are always verified. A private CA can be given; there is no "ignore errors" option. Through a tunnel, the
  real server name is still the one checked.
- Tokens are never sent to another origin on a redirect, and never appear in errors or logs.
- `gcloud`, `az` and `aws` run with fixed arguments and no shell. Their credentials stay in memory until they expire.
- Commands on a host are fixed and read-only, and names of containers and services are escaped. Portopus never uses `sudo`:
  without permission, the widget says what is missing. Access to Docker is usually equivalent to root on that server, so the
  documentation must not suggest granting it only for a dashboard.
- Database health uses fixed queries. Text of running queries may contain personal data and is not cached.
- Text from logs and labels is untrusted: always shown as text, never as HTML.
- An imported dashboard is untrusted too. Its SQL widgets do not run until the user has seen the query and chosen the database.
- Locking the vault hides dashboards and stops refreshing.
- `security.md` states which servers the app connects to. It has to include the configured sources.

## Phases

### 0. Decisions

- [x] ADR: connector contract and result format
- [x] ADR: dashboard, widget and favourite application records, merge and export format
- [x] ADR: chart library, with a measured prototype
- [x] ADR: MCP permissions and limits, agreed with whoever builds the server

### 1. Useful dashboard

Base:

- [x] `crates/observe`, `Source`, `Dashboard` and `Widget` records, commands and scheduler
- [x] Grafana and Prometheus, direct or through an SSH tunnel
- [x] Host metrics over SSH (Linux first) and SQL widgets
- [x] Time series, number and table; time range, refresh and variables
- [x] Layout editing, host template, host shortcuts
- [x] Prometheus and Grafana in `docker/compose.yml` for the tests

Then, on the same base:

- [x] Docker over SSH: state and usage; its logs wait for the log widget in phase 2
- [x] Database health for MySQL/MariaDB and PostgreSQL, with a database template
- [x] Command palette: dashboards of Portopus and Grafana, and containers of connected hosts
- [x] Metrics summary on the cards of connected hosts
- [x] Exporting and importing a dashboard

**Done when** one dashboard shows Grafana, Prometheus, host and SQL widgets together, one source can go down without
affecting the others, and no token reaches the frontend or an exported file. Docker, database health, the deck summary and
export are part of this delivery; the split above is only the order of work.

### 2. Investigation: SigNoz, New Relic, logs, errors and traces

- [x] SigNoz and New Relic, with metrics, logs, errors and traces
- [x] Explore screen, with links between error, trace, logs and host
- [x] Command palette: applications of New Relic and SigNoz, with their page, favourites and link to a host
- [x] Log and alert widgets, including Docker logs
- [x] Loki and Alertmanager
- [x] systemd and journald over SSH
- [x] HTTP and TLS checks
- [x] Web service template
- [x] MCP tools: they exist in `crates/observe/src/agent.rs`, but nothing reaches them until there is a server

**Done when** typing the name of an application in the palette opens its page, a dashboard combines SigNoz and New Relic with phase 1 sources, someone can go from an error to its trace, its
logs and the host without leaving Portopus, and rate limiting is covered by tests. If the phase grows too much, Loki,
Alertmanager, systemd and HTTP checks are released separately; Explore and traces are not postponed.

### 3. Clouds

- [x] Login through the CLIs, with clear messages for a missing CLI or an expired session
- [x] Choosing projects, subscriptions, workspaces, profiles and regions
- [x] Metrics and logs for Google Cloud, Azure and AWS
- [x] Command palette: cloud services and resources
- [x] Errors and traces: Error Reporting, Cloud Trace, Application Insights and X-Ray, all available in Explore

**Done when** someone already logged in to the CLI can add a source without creating a credential.

### 4. Later, if there is demand

- [x] Generic HTTP: one value from a JSON answer
- [ ] The other sources listed under [On demand](#on-demand)
- [ ] Partial import of Grafana dashboards, listing what was not converted
- [ ] Comparing traces and a service map
- [ ] Cloud login without the CLI

Each phase can be released on its own. Grafana comes first because it already reaches many other sources. Connectors are
independent of each other, so one used every day can be moved forward.

## Risks

| Risk | Response |
|---|---|
| Queries that cost money or hit limits | shared cache, minimum interval, pause when hidden, warning in the form |
| External APIs change | one module per connector, contract tests with recorded answers |
| Real accounts needed to test New Relic and the clouds | recorded answers in CI, manual check before release, stated in the README |
| Agents make too many queries, or sensitive logs reach the model | permission per source, limits, masking, record of queries |
| Too many connectors to maintain | on-demand sources need a real user first; generic HTTP covers the rest |
| Output of remote commands varies by system | machine-readable formats when available, tests against several distributions |
| Scope grows towards a Grafana clone | anything not tied to hosts or to combining sources waits for phase 4 |
| Charts make the app heavier | lazy loading, point limit, targets in [performance.md](performance.md) |

## What is left

- **Real accounts.** New Relic, SigNoz, Google Cloud, Azure and AWS were written from their documentation and tested with
  recorded answers only. Check each one with a real account before announcing it.
- **Compatible APIs.** VictoriaMetrics, Mimir and Thanos were not tested.
- **MCP.** The server, its permission screen and the visible record of queries do not exist yet. Whoever builds it decides
  when it arrives.
- **Known limits.** AWS errors come from at most 2,000 log lines, so their counts are a minimum. Azure only covers the public
  cloud. New Relic errors are grouped by a query, so they do not match the Errors Inbox one to one. Prometheus shows firing
  alerts only.
