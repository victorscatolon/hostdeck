//! Dashboards in a file. It has no token, address or host; the queries go as they were written.
use portopus_core::observe::*;
use portopus_core::{Error, ErrorCode, Result};
use serde::{Deserialize, Serialize};

pub const MAX_FILE: u64 = 2 * 1024 * 1024;
const FORMAT: &str = "portopus-dashboard";
/// Format of the files written before the app was renamed.
const OLD_FORMAT: &str = "hostdeck-dashboard";
const VERSION: u32 = 1;
const MAX_WIDGETS: usize = 200;
const COLUMNS: u32 = 12;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    format: String,
    version: u32,
    name: String,
    #[serde(default)]
    range_minutes: u32,
    #[serde(default)]
    refresh_secs: u32,
    #[serde(default)]
    variables: Vec<DashboardVariable>,
    widgets: Vec<FileWidget>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileWidget {
    title: String,
    kind: WidgetKind,
    /// Name of the source, only to help choosing another.
    #[serde(default)]
    source: String,
    query: ObserveQuery,
    #[serde(default)]
    place: WidgetPlace,
}

/// `name_of` gives the name of a source or database. That of a host is left out.
pub fn export(
    dashboard: &Dashboard,
    widgets: &[Widget],
    name_of: impl Fn(&str) -> Option<String>,
) -> Result<String> {
    let hint = |w: &Widget| match &w.source {
        Some(SourceRef::Source { source_id }) => name_of(source_id).unwrap_or_default(),
        Some(SourceRef::Database { connection_id }) => name_of(connection_id).unwrap_or_default(),
        Some(SourceRef::Host { .. }) => "SSH".into(),
        None => w.source_hint.clone(),
    };
    let file = File {
        format: FORMAT.into(),
        version: VERSION,
        name: dashboard.name.clone(),
        range_minutes: dashboard.range_minutes,
        refresh_secs: dashboard.refresh_secs,
        variables: dashboard.variables.clone(),
        widgets: widgets
            .iter()
            .map(|w| FileWidget {
                title: w.title.clone(),
                kind: w.kind,
                source: hint(w),
                query: w.query.clone(),
                place: w.place,
            })
            .collect(),
    };
    Ok(serde_json::to_string_pretty(&file)?)
}

pub fn import(text: &str) -> Result<(Dashboard, Vec<Widget>)> {
    let unreadable = || Error::invalid("the file is not a Portopus dashboard");
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| unreadable())?;
    if value["format"] != FORMAT && value["format"] != OLD_FORMAT {
        return Err(unreadable());
    }
    if value["version"].as_u64().is_none_or(|v| v > VERSION.into()) {
        return Err(Error::new(
            ErrorCode::NewerFormat,
            "the dashboard comes from a newer version",
        ));
    }
    let file: File = serde_json::from_value(value).map_err(|_| unreadable())?;
    if file.widgets.len() > MAX_WIDGETS {
        return Err(Error::invalid("the dashboard has too many widgets"));
    }
    let dashboard = Dashboard {
        name: file.name,
        range_minutes: file.range_minutes,
        refresh_secs: file.refresh_secs,
        variables: file.variables,
        ..Dashboard::default()
    };
    let widgets = file
        .widgets
        .into_iter()
        .map(|w| Widget {
            title: w.title,
            kind: w.kind,
            source_hint: w.source,
            // Whatever the file says about the source, the user sees the text before it runs.
            needs_review: !w.query.expression.trim().is_empty(),
            query: w.query,
            place: clamp(w.place),
            ..Widget::default()
        })
        .collect();
    Ok((dashboard, widgets))
}

fn clamp(p: WidgetPlace) -> WidgetPlace {
    let w = p.w.clamp(1, COLUMNS);
    WidgetPlace {
        x: p.x.min(COLUMNS - w),
        y: p.y.min(2000),
        w,
        h: p.h.clamp(1, 40),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (Dashboard, Vec<Widget>) {
        let dashboard = Dashboard {
            id: "d1".into(),
            name: "Shop".into(),
            range_minutes: 60,
            ..Dashboard::default()
        };
        let widget = |source, expression: &str| Widget {
            id: "w1".into(),
            dashboard_id: "d1".into(),
            title: "CPU".into(),
            source: Some(source),
            host_id: Some("host-secret-id".into()),
            query: ObserveQuery {
                expression: expression.into(),
                ..ObserveQuery::default()
            },
            place: WidgetPlace {
                x: 11,
                y: 0,
                w: 6,
                h: 3,
            },
            ..Widget::default()
        };
        let widgets = vec![
            widget(
                SourceRef::Source {
                    source_id: "src-1".into(),
                },
                "up",
            ),
            widget(
                SourceRef::Host {
                    host_id: "host-secret-id".into(),
                },
                "",
            ),
        ];
        (dashboard, widgets)
    }

    #[test]
    fn the_file_has_names_but_no_ids_or_hosts() {
        let (dashboard, widgets) = sample();
        let text = export(&dashboard, &widgets, |id| {
            (id == "src-1").then(|| "Prom".into())
        })
        .unwrap();
        assert!(
            text.contains("Prom") && !text.contains("src-1") && !text.contains("host-secret-id")
        );
        let (dashboard, widgets) = import(&text).unwrap();
        assert_eq!(
            (dashboard.name.as_str(), dashboard.id.as_str()),
            ("Shop", "")
        );
        assert!(
            widgets
                .iter()
                .all(|w| w.source.is_none() && w.host_id.is_none())
        );
        assert_eq!(widgets[0].source_hint, "Prom");
        assert!(widgets[0].needs_review && !widgets[1].needs_review);
        // It did not fit in the grid.
        assert_eq!(widgets[0].place.x, 6);
    }

    #[test]
    fn refuses_other_files() {
        assert!(import("{}").is_err());
        assert!(import("nope").is_err());
        let newer = r#"{"format":"portopus-dashboard","version":9,"name":"x","widgets":[]}"#;
        assert_eq!(import(newer).unwrap_err().code, ErrorCode::NewerFormat);
    }

    #[test]
    fn reads_files_from_before_the_rename() {
        let old = r#"{"format":"hostdeck-dashboard","version":1,"name":"x","widgets":[]}"#;
        assert_eq!(import(old).unwrap().0.name, "x");
    }
}
