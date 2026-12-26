//! Dashboards: reading them with their data, and building them.
use super::access::find;
use super::call::Call;
use super::sources::id_of;
use super::{CONFIG, Inner, text};
use crate::state::now_ms;
use futures::{FutureExt, StreamExt};
use hostdeck_core::mcp::*;
use hostdeck_core::model::EntityKind;
use hostdeck_core::observe::*;
use hostdeck_core::{Error, Result};
use hostdeck_observe::agent::mask_all;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use tokio_util::sync::CancellationToken;

const MAX_WIDGETS: usize = 60;
const MAX_MINUTES: u32 = 7 * 24 * 60;
const POINTS: u32 = 40;
const ROWS: u32 = 50;
const PARALLEL: usize = 6;
const COLUMNS: u32 = 12;
const MAX_HEIGHT: u32 = 20;

#[derive(Deserialize)]
pub struct Read {
    dashboard: String,
    #[serde(default)]
    data: bool,
    minutes: Option<u32>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Save {
    dashboard: Option<String>,
    name: Option<String>,
    range_minutes: Option<u32>,
    refresh_seconds: Option<u32>,
    variables: Option<Vec<DashboardVariable>>,
    #[serde(default)]
    widgets: Vec<Change>,
}
/// What is missing stays as it was, or takes the default in a new widget.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Change {
    id: Option<String>,
    title: Option<String>,
    kind: Option<WidgetKind>,
    source: Option<String>,
    expression: Option<String>,
    preset: Option<String>,
    data_source: Option<String>,
    service: Option<String>,
    environment: Option<String>,
    text: Option<String>,
    only_errors: Option<bool>,
    place: Option<Place>,
}
#[derive(Deserialize, Clone, Copy)]
struct Place {
    x: Option<u32>,
    y: Option<u32>,
    w: Option<u32>,
    h: Option<u32>,
}
#[derive(Deserialize)]
pub struct DeleteWidget {
    dashboard: String,
    widget: String,
}
#[derive(Deserialize)]
pub struct Delete {
    dashboard: String,
}

fn signal_of(kind: WidgetKind) -> Signal {
    match kind {
        WidgetKind::Series | WidgetKind::Number | WidgetKind::Table => Signal::Metrics,
        WidgetKind::Logs => Signal::Logs,
        WidgetKind::Errors => Signal::Errors,
        WidgetKind::Traces => Signal::Traces,
        WidgetKind::Alerts => Signal::Alerts,
    }
}

/// The same sizes as `src/lib/observe/widgets.ts`.
fn size_of(kind: WidgetKind) -> (u32, u32) {
    match kind {
        WidgetKind::Number => (3, 2),
        WidgetKind::Logs => (12, 5),
        _ => (6, 4),
    }
}

fn collides(a: &WidgetPlace, b: &WidgetPlace) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

fn free_place(used: &[WidgetPlace], (w, h): (u32, u32)) -> WidgetPlace {
    let bottom = used.iter().map(|p| p.y + p.h).max().unwrap_or(0);
    let places =
        (0..bottom).flat_map(|y| (0..=COLUMNS - w).map(move |x| WidgetPlace { x, y, w, h }));
    places
        .into_iter()
        .find(|p| !used.iter().any(|u| collides(u, p)))
        .unwrap_or(WidgetPlace {
            x: 0,
            y: bottom,
            w,
            h,
        })
}

fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `$name` and `${name}`, as the interface fills them. A value that would need the quotes of the
/// language escaped is left to the interface, which knows how: here the query is only tried.
fn expand(text: &str, variables: &[DashboardVariable]) -> Result<String> {
    let mut out = String::with_capacity(text.len());
    let mut quote = None;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '$' {
            let after = &rest[1..];
            let braces = after.starts_with('{');
            let name: String = after[usize::from(braces)..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            let end = 1 + usize::from(braces) + name.len();
            let closed = !braces || rest[end..].starts_with('}');
            if let Some(v) = variables.iter().find(|v| v.name == name).filter(|_| closed) {
                let word = |c: char| c.is_alphanumeric() || "_.:-".contains(c);
                let fits = match quote {
                    Some(_) => !v.value.contains(['\'', '"', '`', '\\', '\n', '\r', '\0']),
                    None => !v.value.is_empty() && v.value.chars().all(word),
                };
                if !fits {
                    return Err(Error::invalid(format!(
                        "the value of ${name} does not fit where it is used"
                    )));
                }
                out.push_str(&v.value);
                rest = &rest[end + usize::from(braces)..];
                continue;
            }
        } else if matches!(c, '\'' | '"' | '`') {
            match quote {
                None => quote = Some(c),
                Some(q) if q == c => quote = None,
                Some(_) => {}
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    Ok(out)
}

impl Inner {
    async fn widgets_of(&self, dashboard_id: &str) -> Result<Vec<Widget>> {
        let mut widgets = self.parts.store.list::<Widget>().await?;
        widgets.retain(|w| w.dashboard_id == dashboard_id);
        widgets.sort_by_key(|w| (w.place.y, w.place.x));
        Ok(widgets)
    }

    /// What a widget shows now. Only from what the user allowed to the agents.
    async fn try_widget(
        &self,
        config: &McpConfig,
        dashboard: &Dashboard,
        widget: &Widget,
        minutes: u32,
    ) -> Result<QueryResult> {
        let source = widget
            .source
            .clone()
            .ok_or_else(|| Error::invalid("the widget has no source"))?;
        if !Self::may_read(config, &source) {
            return Err(Error::new(
                hostdeck_core::ErrorCode::PermissionDenied,
                "the user has not allowed the source of this widget",
            ));
        }
        if widget.needs_review {
            return Err(Error::invalid(
                "this imported query only runs after the user reviews it",
            ));
        }
        let fill = |text: &str| expand(text, &dashboard.variables);
        // The connectors escape the filters, so any value fits in them.
        let filter = |text: &str| {
            dashboard.variables.iter().fold(text.to_owned(), |t, v| {
                t.replace(&format!("${{{}}}", v.name), &v.value)
                    .replace(&format!("${}", v.name), &v.value)
            })
        };
        let q = &widget.query;
        let query = ObserveQuery {
            expression: fill(&q.expression)?,
            filters: QueryFilters {
                service: filter(&q.filters.service),
                environment: filter(&q.filters.environment),
                text: filter(&q.filters.text),
                only_errors: q.filters.only_errors,
                trace_id: filter(&q.filters.trace_id),
            },
            ..q.clone()
        };
        let to_ms = now_ms();
        let request = QueryRequest {
            source,
            query,
            range: TimeRange {
                from_ms: to_ms.saturating_sub(u64::from(minutes) * 60_000),
                to_ms,
            },
            max_points: POINTS,
            limit: ROWS,
        };
        let cancel = CancellationToken::new();
        let result = self.parts.observe.query(request, true, &cancel).await?;
        Ok((*result).clone())
    }

    /// In the order of `widgets`.
    async fn try_widgets(
        &self,
        config: &McpConfig,
        dashboard: &Dashboard,
        widgets: &[Widget],
        minutes: u32,
    ) -> Vec<Result<QueryResult>> {
        // Boxed one by one: the compiler cannot prove that the stream of plain futures is `Send`.
        let queries: Vec<_> = widgets
            .iter()
            .map(|w| self.try_widget(config, dashboard, w, minutes).boxed())
            .collect();
        futures::stream::iter(queries)
            .buffered(PARALLEL)
            .collect()
            .await
    }

    pub async fn read_dashboard(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Read,
    ) -> Result<String> {
        let dashboard = self
            .dashboard(call, config, &a.dashboard, McpAccess::Read)
            .await?;
        call.detail("");
        let widgets = self.widgets_of(&dashboard.id).await?;
        let sources: HashMap<String, String> = self
            .observe_tools
            .allowed()
            .await?
            .into_iter()
            .map(|s| (id_of(&s.source).to_owned(), s.name))
            .collect();
        let mut out: Vec<Value> = widgets
            .iter()
            .map(|w| {
                let source = w.source.as_ref().and_then(|s| sources.get(id_of(s)));
                json!({
                    "id": w.id, "title": w.title, "kind": w.kind, "place": w.place, "query": w.query,
                    "source": source.map_or("not allowed to agents", String::as_str),
                })
            })
            .collect();
        if a.data {
            let minutes = a
                .minutes
                .unwrap_or(dashboard.range_minutes)
                .clamp(1, MAX_MINUTES);
            let results = self
                .try_widgets(config, &dashboard, &widgets, minutes)
                .await;
            for (item, result) in out.iter_mut().zip(results) {
                match result {
                    Ok(data) => {
                        let mut data = serde_json::to_value(data)?;
                        mask_all(&mut data);
                        item["data"] = data;
                    }
                    Err(e) => item["error"] = e.message.into(),
                }
            }
        }
        text(&json!({
            "id": dashboard.id, "name": dashboard.name, "rangeMinutes": dashboard.range_minutes,
            "refreshSeconds": dashboard.refresh_secs, "variables": dashboard.variables, "widgets": out,
        }))
    }

    async fn apply(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        change: Change,
        saved: &[Widget],
        used: &mut Vec<WidgetPlace>,
    ) -> Result<Widget> {
        let mut w = match &change.id {
            Some(id) => saved
                .iter()
                .find(|w| w.id == *id)
                .cloned()
                .ok_or_else(|| Error::not_found(format!("widget {id}")))?,
            None => Widget::default(),
        };
        let new = w.id.is_empty();
        let named = change.title.clone().unwrap_or_else(|| w.title.clone());
        let missing =
            |what: &str| Error::invalid(format!("widget {named:?}: the {what} is missing"));
        w.title = change.title.unwrap_or(w.title);
        w.kind = match change.kind {
            Some(kind) => kind,
            None if new => return Err(missing("kind")),
            None => w.kind,
        };
        if w.title.trim().is_empty() {
            return Err(missing("title"));
        }
        if let Some(wanted) = &change.source {
            let source = self.source(call, wanted).await?;
            w.source_hint = source.name;
            w.source = Some(source.source);
        }
        let source = w.source.as_ref().ok_or_else(|| missing("source"))?;
        if !Self::may_read(config, source) {
            return Err(call.denied(format!(
                "widget {named:?}: the user has not allowed its source to agents"
            )));
        }
        w.query.signal = signal_of(w.kind);
        // One replaces the other.
        if let Some(expression) = change.expression {
            w.query.expression = expression;
            w.query.preset = String::new();
        }
        if let Some(preset) = change.preset.filter(|p| !p.is_empty()) {
            w.query.preset = preset;
            w.query.expression = String::new();
        }
        let f = &mut w.query.filters;
        for (field, value) in [
            (&mut w.query.data_source, change.data_source),
            (&mut f.service, change.service),
            (&mut f.environment, change.environment),
            (&mut f.text, change.text),
        ] {
            if let Some(value) = value {
                *field = value;
            }
        }
        f.only_errors = change.only_errors.unwrap_or(f.only_errors);
        let size = size_of(w.kind);
        if new || change.place.is_some() {
            let asked = change.place.unwrap_or(Place {
                x: None,
                y: None,
                w: None,
                h: None,
            });
            let base = if new {
                (size.0, size.1)
            } else {
                (w.place.w, w.place.h)
            };
            let width = asked.w.unwrap_or(base.0).clamp(2, COLUMNS);
            let height = asked.h.unwrap_or(base.1).clamp(2, MAX_HEIGHT);
            w.place = match (asked.x, asked.y) {
                (None, None) if new => free_place(used, (width, height)),
                (x, y) => WidgetPlace {
                    x: x.unwrap_or(w.place.x).min(COLUMNS - width),
                    y: y.unwrap_or(w.place.y).min(1000),
                    w: width,
                    h: height,
                },
            };
        }
        used.push(w.place);
        Ok(w)
    }

    pub async fn save_dashboard(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Save,
    ) -> Result<String> {
        let wanted = a.dashboard.as_deref().filter(|d| !d.is_empty());
        let mut dashboard = match wanted {
            Some(wanted) => {
                self.dashboard(call, config, wanted, McpAccess::Write)
                    .await?
            }
            None => {
                let name = a.name.clone().unwrap_or_default();
                call.about(McpArea::Dashboards, &name, false);
                if !config.new_dashboards {
                    return Err(call.denied(
                        "the user has not allowed agents to create dashboards. It is on the AI agents page of Hostdeck",
                    ));
                }
                Dashboard {
                    range_minutes: 60,
                    refresh_secs: 30,
                    ..Dashboard::default()
                }
            }
        };
        if let Some(name) = a.name {
            dashboard.name = name;
        }
        if dashboard.name.trim().is_empty() {
            return Err(Error::invalid("the name is missing"));
        }
        if let Some(minutes) = a.range_minutes {
            dashboard.range_minutes = minutes.clamp(1, MAX_MINUTES);
        }
        if let Some(seconds) = a.refresh_seconds {
            dashboard.refresh_secs = if seconds == 0 { 0 } else { seconds.max(10) };
        }
        if let Some(variables) = a.variables {
            if let Some(bad) = variables.iter().find(|v| !is_name(&v.name)) {
                return Err(Error::invalid(format!(
                    "{:?} is not a valid name of variable",
                    bad.name
                )));
            }
            dashboard.variables = variables;
        }
        let saved = match dashboard.id.as_str() {
            "" => Vec::new(),
            id => self.widgets_of(id).await?,
        };
        if saved.len() + a.widgets.len() > MAX_WIDGETS {
            return Err(Error::invalid(format!(
                "a dashboard has up to {MAX_WIDGETS} widgets"
            )));
        }
        let changed = |w: &&Widget| !a.widgets.iter().any(|c| c.id.as_ref() == Some(&w.id));
        let mut used: Vec<_> = saved.iter().filter(changed).map(|w| w.place).collect();
        let mut widgets = Vec::new();
        for change in a.widgets {
            widgets.push(self.apply(call, config, change, &saved, &mut used).await?);
        }
        let lines = widgets.iter().map(|w| {
            let query = match w.query.expression.as_str() {
                "" => &w.query.preset,
                expression => expression,
            };
            format!("• {} · {}\n  {query}", w.title, w.source_hint)
        });
        let ask = std::iter::once(dashboard.name.clone())
            .chain(lines)
            .collect::<Vec<_>>()
            .join("\n");
        call.detail(&ask);
        call.approve(config, McpArea::Dashboards, &dashboard.id, &ask, false)
            .await?;
        let store = &self.parts.store;
        if dashboard.id.is_empty() {
            dashboard = store.add_dashboard(&dashboard, &widgets).await?;
            self.allow_new(&dashboard.id).await?;
            widgets = self.widgets_of(&dashboard.id).await?;
        } else {
            dashboard = store.save(&dashboard).await?;
            for w in &mut widgets {
                w.dashboard_id.clone_from(&dashboard.id);
                *w = store.save(w).await?;
            }
        }
        let results = self
            .try_widgets(config, &dashboard, &widgets, dashboard.range_minutes)
            .await;
        let tried: Vec<_> = widgets
            .iter()
            .zip(results)
            .map(|(w, r)| {
                json!({
                    "id": w.id, "title": w.title, "place": w.place,
                    "result": match r {
                        Ok(data) => summary(&data),
                        Err(e) => format!("the query failed: {}", e.message),
                    },
                })
            })
            .collect();
        text(&json!({ "id": dashboard.id, "name": dashboard.name, "widgets": tried }))
    }

    /// The agents can go on changing the dashboard they made.
    async fn allow_new(&self, id: &str) -> Result<()> {
        let _turn = self.config_turn.lock().await;
        let mut config = self.config().await?;
        let area = config.grants.entry(McpArea::Dashboards).or_default();
        area.insert(id.to_owned(), McpAccess::Write);
        self.parts.store.state_set(CONFIG, &config).await?;
        self.announce();
        Ok(())
    }

    pub async fn delete_widget(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: DeleteWidget,
    ) -> Result<String> {
        let dashboard = self
            .dashboard(call, config, &a.dashboard, McpAccess::Write)
            .await?;
        let widgets = self.widgets_of(&dashboard.id).await?;
        let widget = find(&widgets, &a.widget, |w| &w.id, |w| &w.title)?
            .ok_or_else(|| Error::not_found(format!("widget {}", a.widget)))?;
        call.detail(&widget.title);
        call.approve(
            config,
            McpArea::Dashboards,
            &dashboard.id,
            &widget.title,
            true,
        )
        .await?;
        self.parts.store.delete::<Widget>(&widget.id).await?;
        Ok(format!("deleted: {}", widget.title))
    }

    pub async fn delete_dashboard(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Delete,
    ) -> Result<String> {
        let dashboard = self
            .dashboard(call, config, &a.dashboard, McpAccess::Write)
            .await?;
        call.detail("");
        call.approve(
            config,
            McpArea::Dashboards,
            &dashboard.id,
            &dashboard.name,
            true,
        )
        .await?;
        let store = &self.parts.store;
        store
            .delete_json(EntityKind::Dashboard, &dashboard.id)
            .await?;
        Ok(format!("deleted: {}", dashboard.name))
    }
}

/// Enough for the agent to know whether the widget has something to show.
fn summary(result: &QueryResult) -> String {
    match result {
        QueryResult::Series { series } => {
            let points: usize = series.iter().map(|s| s.points.len()).sum();
            format!("{} series, {points} points", series.len())
        }
        QueryResult::Table { columns, rows, .. } => {
            format!("{} rows with {}", rows.len(), columns.join(", "))
        }
        QueryResult::Logs { lines } => format!("{} lines", lines.len()),
        QueryResult::Alerts { alerts } => format!("{} alerts", alerts.len()),
        QueryResult::Errors { groups } => format!("{} errors", groups.len()),
        QueryResult::Traces { traces } => format!("{} traces", traces.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_widgets_take_the_next_free_place() {
        let mut used = Vec::new();
        for _ in 0..4 {
            used.push(free_place(&used, (3, 2)));
        }
        used.push(free_place(&used, (6, 4)));
        used.push(free_place(&used, (12, 5)));
        let at: Vec<_> = used.iter().map(|p| (p.x, p.y)).collect();
        assert_eq!(at, [(0, 0), (3, 0), (6, 0), (9, 0), (0, 2), (0, 6)]);
    }

    #[test]
    fn variables_are_filled_only_where_they_fit() {
        let variables = [("service", "My API"), ("env", "prod"), ("bad", "a'b")].map(|(n, v)| {
            DashboardVariable {
                name: n.into(),
                value: v.into(),
                choices: Vec::new(),
            }
        });
        let fill = |t: &str| expand(t, &variables);
        assert_eq!(
            fill("x='$service' and ${env} $1 $__interval é").unwrap(),
            "x='My API' and prod $1 $__interval é"
        );
        assert!(fill("x=$service").is_err());
        assert!(fill("x='$bad'").is_err());
        assert_eq!(fill("${env").unwrap(), "${env");
    }
}
