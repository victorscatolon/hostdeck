//! Logs of a container, of a systemd unit or of the whole journal.
use super::command::{Tool, checked_name, docker, failure, read, script};
use super::history::{is_live, now_ms};
use super::text::{exception, is_continuation, meaning, normalize, plain};
use portopus_core::observe::*;
use portopus_core::ssh::SshChannels;
use portopus_core::{Error, Result};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Lines examined when a filter is applied here.
const EXAMINED: u32 = 10_000;
const MAX_STACK: usize = 100;

/// Arguments: name, time here, start, end (0 for now) and lines. The period is moved to the clock of
/// the host. Docker picks the last lines before looking at the end of the period, so an end in the
/// past leaves the choice to `tail`.
pub(super) const CONTAINER_LOGS: &str = docker!(
    r#"n=$1; c=$5
$D container inspect --format x "$n" >/dev/null || exit $?
off=$(( $(date +%s) - $2 )); if [ $off -gt -6 ] && [ $off -lt 6 ]; then off=0; fi
s=$(( $3 + off ))
if [ "$4" = 0 ]; then set -- --tail "$c"; else set -- --until "$(( $4 + off ))"; fi
$D logs --timestamps --since "$s" "$@" "$n" 2>&1 | tail -n "$c" | tail -c 6000000"#
);

/// Same arguments; an empty name is the whole journal. In JSON `journalctl` does not say that it is
/// hiding the lines of others, so that is asked first.
pub(super) const JOURNAL: &str = script!(
    r#"command -v journalctl >/dev/null 2>&1 || exit 127
hint=$(journalctl -n 1 --no-pager 2>&1 >/dev/null)
case $hint in *"not seeing messages"*|*"insufficient permissions"*) echo "$hint" >&2; exit 77;; esac
n=$1; c=$5
off=$(( $(date +%s) - $2 )); if [ $off -gt -6 ] && [ $off -lt 6 ]; then off=0; fi
s=$(( $3 + off )); e=
if [ "$4" != 0 ]; then e=$(( $4 + off )); fi
set -- --since "@$s" -n "$c"
if [ -n "$e" ]; then set -- "$@" --until "@$e"; fi
if [ -n "$n" ]; then set -- "$@" -u "$n"; fi
if journalctl --help 2>/dev/null | grep -q output-fields; then set -- "$@" --output-fields=MESSAGE,PRIORITY,_SYSTEMD_UNIT,SYSLOG_IDENTIFIER,_PID; fi
journalctl --no-pager --all -o json "$@" | tail -c 6000000"#
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place<'a> {
    Container(&'a str),
    Unit(&'a str),
    Journal,
}

/// `container:name`, `unit:name`, or a plain name: a unit when it ends as one.
fn place(service: &str) -> Result<Place<'_>> {
    const UNIT_ENDS: [&str; 9] = [
        ".service", ".socket", ".timer", ".mount", ".target", ".path", ".scope", ".slice", ".swap",
    ];
    let service = service.trim();
    if service.is_empty() {
        return Ok(Place::Journal);
    }
    if let Some(name) = service.strip_prefix("container:") {
        return Ok(Place::Container(checked_name(name)?));
    }
    if let Some(name) = service.strip_prefix("unit:") {
        return Ok(Place::Unit(checked_name(name)?));
    }
    let name = checked_name(service)?;
    Ok(if UNIT_ENDS.iter().any(|e| name.ends_with(e)) {
        Place::Unit(name)
    } else {
        Place::Container(name)
    })
}

/// Last lines of the period, oldest first.
async fn fetch(
    channels: &dyn SshChannels,
    service: &str,
    range: TimeRange,
    lines: u32,
) -> Result<Vec<LogLine>> {
    let place = place(service)?;
    let (name, tool, script) = match place {
        Place::Container(name) => (name, Tool::Docker, CONTAINER_LOGS),
        Place::Unit(name) => (name, Tool::Journal, JOURNAL),
        Place::Journal => ("", Tool::Journal, JOURNAL),
    };
    let to = if is_live(range) {
        0
    } else {
        range.to_ms.div_ceil(1000)
    };
    let args = [now_ms() / 1000, range.from_ms / 1000, to, lines.into()].map(|n| n.to_string());
    let [now, from, to, count] = &args;
    let output = read(channels, tool, script, &[name, now, from, to, count]).await?;
    let mut found: Vec<LogLine> = if tool == Tool::Docker {
        output
            .stdout
            .lines()
            .filter_map(|l| container_line(l, name))
            .collect()
    } else {
        output.stdout.lines().filter_map(journal_line).collect()
    };
    // The code is the one of `tail`, so the reason is only in the text.
    let complaint = if tool == Tool::Docker {
        let mut lines = output.stdout.lines();
        lines
            .find(|l| l.starts_with("Error response from daemon:"))
            .unwrap_or_default()
    } else {
        output.stderr.as_str()
    };
    if found.is_empty() && !complaint.is_empty() {
        return Err(failure(tool, output.code, complaint));
    }
    found.sort_by_key(|l| l.at_ms);
    Ok(found)
}

/// `2026-12-24T10:00:00.123456789Z message`.
fn container_line(line: &str, name: &str) -> Option<LogLine> {
    let (at, message) = line.split_once(' ').unwrap_or((line, ""));
    let at = OffsetDateTime::parse(at, &Rfc3339).ok()?;
    let message = plain(message);
    let meaning = meaning(&message);
    Some(LogLine {
        at_ms: u64::try_from(at.unix_timestamp_nanos() / 1_000_000).ok()?,
        level: meaning.level,
        trace_id: meaning.trace_id,
        service: Some(name.to_owned()),
        message,
        attributes: BTreeMap::new(),
    })
}

fn journal_line(line: &str) -> Option<LogLine> {
    let v: Value = serde_json::from_str(line).ok()?;
    let text = |key: &str| v.get(key)?.as_str().map(str::to_owned);
    let message = match v.get("MESSAGE")? {
        Value::String(text) => plain(text),
        // Text with colours or in another encoding comes as bytes.
        Value::Array(bytes) => {
            let bytes: Vec<u8> = bytes
                .iter()
                .filter_map(|b| u8::try_from(b.as_u64()?).ok())
                .collect();
            plain(&String::from_utf8_lossy(&bytes))
        }
        _ => return None,
    };
    let meaning = meaning(&message);
    let level = match text("PRIORITY")?.parse::<u8>().unwrap_or(6) {
        0..=2 => Some(LogLevel::Fatal),
        3 => Some(LogLevel::Error),
        4 => Some(LogLevel::Warn),
        7 => Some(LogLevel::Debug),
        // What a service prints comes as this, whatever it says.
        _ => meaning.level.or(Some(LogLevel::Info)),
    };
    let identifier = text("SYSLOG_IDENTIFIER");
    let mut attributes = BTreeMap::new();
    for (name, value) in [("identifier", identifier.clone()), ("pid", text("_PID"))] {
        if let Some(value) = value {
            attributes.insert(name.to_owned(), value);
        }
    }
    Some(LogLine {
        at_ms: text("__REALTIME_TIMESTAMP")?.parse::<u64>().ok()? / 1000,
        level,
        message,
        service: text("_SYSTEMD_UNIT").or(identifier),
        trace_id: meaning.trace_id,
        attributes,
    })
}

fn is_error(line: &LogLine) -> bool {
    line.level.is_some_and(|l| l >= LogLevel::Error)
}

/// Newest first.
pub(super) async fn logs(
    channels: &dyn SshChannels,
    filters: &QueryFilters,
    range: TimeRange,
    limit: u32,
) -> Result<Vec<LogLine>> {
    let limit = limit.clamp(1, EXAMINED);
    let text = filters.text.trim().to_lowercase();
    let trace = filters.trace_id.trim();
    let filtered = filters.only_errors || !text.is_empty() || !trace.is_empty();
    let count = if filtered { EXAMINED } else { limit };
    let lines = fetch(channels, &filters.service, range, count).await?;
    Ok(lines
        .into_iter()
        .rev()
        .filter(|l| !filters.only_errors || is_error(l))
        .filter(|l| text.is_empty() || l.message.to_lowercase().contains(&text))
        .filter(|l| {
            trace.is_empty() || l.trace_id.as_deref() == Some(trace) || l.message.contains(trace)
        })
        .take(limit as usize)
        .collect())
}

/// What identifies the error in the line, which may be inside JSON.
fn error_text(line: &LogLine) -> String {
    meaning(&line.message)
        .message
        .unwrap_or_else(|| line.message.clone())
}

fn error_kind(line: &LogLine, text: &str) -> String {
    match exception(text) {
        Some(name) => name.to_owned(),
        None if line.level == Some(LogLevel::Fatal) => "Fatal".to_owned(),
        None => "Error".to_owned(),
    }
}

/// The most frequent first.
pub(super) async fn errors(
    channels: &dyn SshChannels,
    filters: &QueryFilters,
    range: TimeRange,
    limit: u32,
) -> Result<Vec<ErrorGroup>> {
    let only = QueryFilters {
        only_errors: true,
        ..filters.clone()
    };
    let lines = logs(channels, &only, range, EXAMINED).await?;
    let mut groups: HashMap<(Option<String>, String), ErrorGroup> = HashMap::new();
    for line in lines {
        let text = error_text(&line);
        let message = normalize(&text);
        let group = groups
            .entry((line.service.clone(), message.clone()))
            .or_insert_with(|| ErrorGroup {
                id: group_id(&filters.service, line.service.as_deref(), &message),
                kind: error_kind(&line, &text),
                message,
                service: line.service.clone(),
                last_ms: Some(line.at_ms),
                ..ErrorGroup::default()
            });
        group.count += 1;
        group.first_ms = Some(line.at_ms);
    }
    let mut groups: Vec<ErrorGroup> = groups.into_values().collect();
    groups.sort_by(|a, b| {
        (b.count.cmp(&a.count))
            .then_with(|| b.last_ms.cmp(&a.last_ms))
            .then_with(|| a.id.cmp(&b.id))
    });
    groups.truncate(limit as usize);
    Ok(groups)
}

/// Where it was read, who wrote it and the normalized message.
fn group_id(place: &str, service: Option<&str>, message: &str) -> String {
    serde_json::json!([place, service, message]).to_string()
}

pub(super) async fn error(
    channels: &dyn SshChannels,
    id: &str,
    range: TimeRange,
) -> Result<ErrorDetail> {
    let (place, service, message): (String, Option<String>, String) =
        serde_json::from_str(id).map_err(|_| Error::invalid("unknown error"))?;
    let lines = fetch(channels, &place, range, EXAMINED).await?;
    let at = lines
        .iter()
        .rposition(|l| is_error(l) && l.service == service && normalize(&error_text(l)) == message)
        .ok_or_else(|| Error::not_found("this error in the period"))?;
    let line = &lines[at];
    let text = error_text(line);
    let stack: Vec<&str> = lines[at + 1..]
        .iter()
        .filter(|l| l.service == service)
        .map(|l| l.message.as_str())
        .take_while(|l| is_continuation(l))
        .take(MAX_STACK)
        .collect();
    Ok(ErrorDetail {
        at_ms: line.at_ms,
        kind: error_kind(line, &text),
        message: text,
        service,
        stack: (!stack.is_empty()).then(|| stack.join("\n")),
        trace_id: line.trace_id.clone(),
        attributes: line.attributes.clone(),
        url: None,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::command::line;
    use super::*;
    use crate::testing::DirectChannels;
    use portopus_core::ErrorCode;

    const LINES: &str = "\
2026-12-24T10:00:00.100000000Z \u{1b}[32mINFO\u{1b}[0m started
2026-12-24T10:00:01.000000000Z ERROR order 12 failed: java.lang.IllegalStateException: no stock
2026-12-24T10:00:01.000100000Z \tat com.example.Orders.place(Orders.java:10)
2026-12-24T10:00:01.000200000Z Caused by: java.io.IOException: closed
2026-12-24T10:00:02.000000000Z {\"level\":\"info\",\"msg\":\"ok\",\"traceId\":\"abc\"}
2026-12-24T10:00:03.000000000Z ERROR order 13 failed: java.lang.IllegalStateException: no stock
";
    const JOURNAL_LINES: &str = r#"{"__REALTIME_TIMESTAMP":"1765000000123456","PRIORITY":"6","_SYSTEMD_UNIT":"app.service","SYSLOG_IDENTIFIER":"app","_PID":"12","MESSAGE":"ERROR boom"}
{"__REALTIME_TIMESTAMP":"1765000001000000","PRIORITY":"6","SYSLOG_IDENTIFIER":"kernel","MESSAGE":[27,91,51,49,109,104,105,27,91,48,109]}
{"__REALTIME_TIMESTAMP":"1765000002000000","PRIORITY":"3","_SYSTEMD_UNIT":"ssh.service","SYSLOG_IDENTIFIER":"sshd","MESSAGE":"cut of"#;

    fn range() -> TimeRange {
        TimeRange {
            from_ms: 1_000_000,
            to_ms: 2_000_000,
        }
    }

    fn of(service: &str) -> QueryFilters {
        QueryFilters {
            service: service.into(),
            ..QueryFilters::default()
        }
    }

    fn start(script: &str) -> String {
        let all = line(script, &[]);
        all.trim_end_matches(" sh").to_owned()
    }

    #[tokio::test]
    async fn container_lines_and_filters() {
        let channels = DirectChannels::with_commands([(&start(CONTAINER_LOGS), 0, LINES)]);
        let all = logs(&channels, &of("api"), range(), 50).await.unwrap();
        assert_eq!(all.len(), 6);
        assert_eq!(all[5].message, "INFO started");
        assert_eq!(
            (all[5].at_ms, all[5].level),
            (1_798_106_400_100, Some(LogLevel::Info))
        );
        assert_eq!(all[1].trace_id.as_deref(), Some("abc"));
        let ran = channels.ran();
        assert!(ran[0].ends_with("'1000' '2000' '50'"), "{}", ran[0]);
        assert!(ran[0].contains(" sh 'api' '"));

        let mut filters = of("container:api");
        filters.only_errors = true;
        filters.text = "ORDER 13".into();
        let found = logs(&channels, &filters, range(), 50).await.unwrap();
        assert_eq!(found.len(), 1);
    }

    #[tokio::test]
    async fn errors_are_grouped_and_open_with_the_stack() {
        let channels = DirectChannels::with_commands([(&start(CONTAINER_LOGS), 0, LINES)]);
        let groups = errors(&channels, &of("api"), range(), 10).await.unwrap();
        assert_eq!(groups.len(), 1, "{groups:?}");
        let g = &groups[0];
        assert_eq!((g.count, g.kind.as_str()), (2, "IllegalStateException"));
        assert!(g.first_ms < g.last_ms);
        let detail = error(&channels, &g.id, range()).await.unwrap();
        assert_eq!(Some(detail.at_ms), g.last_ms);
        assert_eq!(detail.stack, None);
        let first = LINES.lines().take(4).collect::<Vec<_>>().join("\n");
        let channels = DirectChannels::with_commands([(&start(CONTAINER_LOGS), 0, &first)]);
        let detail = error(&channels, &g.id, range()).await.unwrap();
        assert_eq!(detail.stack.unwrap().lines().count(), 2);
        let e = error(&channels, "x", range()).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidInput);
    }

    #[tokio::test]
    async fn journal_lines() {
        let channels = DirectChannels::with_commands([(&start(JOURNAL), 0, JOURNAL_LINES)]);
        let all = logs(&channels, &of(""), range(), 50).await.unwrap();
        assert_eq!(all.len(), 2, "a line cut in half is left out");
        assert_eq!(
            (all[0].message.as_str(), all[0].service.as_deref()),
            ("hi", Some("kernel"))
        );
        assert_eq!(
            (all[1].at_ms, all[1].level),
            (1_765_000_000_123, Some(LogLevel::Error))
        );
        assert!(channels.ran()[0].contains(" sh '' '"));

        let hint = "Hint: You are currently not seeing messages from other users and the system.";
        let channels = DirectChannels::with_commands([(&start(JOURNAL), 77, hint)]);
        let e = logs(&channels, &of(""), range(), 50).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::PermissionDenied);
    }

    #[test]
    fn a_name_says_what_it_is() {
        assert_eq!(place("container:a").unwrap(), Place::Container("a"));
        assert_eq!(place("unit:a").unwrap(), Place::Unit("a"));
        assert_eq!(
            place("nginx.service").unwrap(),
            Place::Unit("nginx.service")
        );
        assert_eq!(place("nginx").unwrap(), Place::Container("nginx"));
        assert_eq!(place(" ").unwrap(), Place::Journal);
        for bad in ["-f", "container:--follow", "unit:-M", "unit:"] {
            assert!(place(bad).is_err(), "{bad}");
        }
    }
}
