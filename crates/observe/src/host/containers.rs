//! Containers of docker, or of podman, whose JSON has other names.
use super::command::{Tool, docker, read, sections};
use super::history::now_ms;
use portopus_core::Result;
use portopus_core::ssh::SshChannels;
use serde_json::Value;

/// With `full`, also the restarts and the use of CPU and memory, which takes a couple of seconds.
pub(super) const CONTAINERS: &str = docker!(
    r#"echo @date; date +%s
echo @containers; $D ps -a --no-trunc --format "{{json .}}" || exit $?
[ "$1" = full ] || exit 0
ids=$($D ps -aq --no-trunc)
[ -n "$ids" ] || exit 0
echo @restarts; $D container inspect --format "{{.Id}} {{.RestartCount}}" $ids 2>/dev/null
echo @stats; $D stats --no-stream --no-trunc --format "{{json .}}" 2>/dev/null
exit 0"#
);

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    /// "running", "exited"...
    pub state: String,
    /// "Up 2 hours (healthy)".
    pub status: String,
    pub restarts: Option<u64>,
    /// 100 is a whole core, as in `docker stats`.
    pub cpu: Option<f64>,
    /// Bytes.
    pub memory: Option<f64>,
}

pub(super) async fn list(channels: &dyn SshChannels, full: bool) -> Result<(u64, Vec<Container>)> {
    let detail = if full { "full" } else { "names" };
    let output = read(channels, Tool::Docker, CONTAINERS, &[detail]).await?;
    Ok(parse(&output.stdout))
}

fn parse(text: &str) -> (u64, Vec<Container>) {
    let sections = sections(text, &["date", "containers", "restarts", "stats"]);
    let find = |name: &str| {
        sections
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(&[][..], |(_, lines)| lines.as_slice())
    };
    let objects = |name| {
        find(name)
            .iter()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    };
    let at_ms = find("date")
        .first()
        .and_then(|d| d.trim().parse::<u64>().ok())
        .map_or_else(now_ms, |s| s * 1000);
    let mut all: Vec<Container> = objects("containers")
        .filter_map(|v| container(&v))
        .collect();
    for line in find("restarts") {
        if let Some((id, count)) = line.split_once(' ')
            && let Some(c) = all.iter_mut().find(|c| c.id == id)
        {
            c.restarts = count.trim().parse().ok();
        }
    }
    for v in objects("stats") {
        let id = text_of(&v, &["ID", "ContainerID", "Container"]);
        let name = text_of(&v, &["Name"]);
        let same = |c: &&mut Container| {
            (!id.is_empty() && c.id.starts_with(&id)) || (!name.is_empty() && c.name == name)
        };
        // A stopped container shows zeros.
        if let Some(c) = all.iter_mut().find(same).filter(|c| c.state == "running") {
            c.cpu = cpu(&v);
            c.memory = memory(&v);
        }
    }
    all.sort_by(|a, b| {
        let running = |c: &Container| c.state != "running";
        running(a)
            .cmp(&running(b))
            .then_with(|| a.name.cmp(&b.name))
    });
    (at_ms, all)
}

fn text_of(v: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|k| v.get(k)?.as_str())
        .unwrap_or_default()
        .to_owned()
}

fn container(v: &Value) -> Option<Container> {
    let name = match v.get("Names")? {
        Value::Array(names) => names.first()?.as_str()?.to_owned(),
        // Links of other containers appear as "other/alias".
        names => {
            let names = names.as_str()?;
            let mut all = names.split(',');
            all.find(|n| !n.contains('/')).unwrap_or(names).to_owned()
        }
    };
    let status = text_of(v, &["Status"]);
    let mut state = text_of(v, &["State"]).to_lowercase();
    if state.is_empty() {
        // Docker before 20.10 only has the text.
        state = if status.starts_with("Up") {
            "running"
        } else {
            "exited"
        }
        .into();
    }
    Some(Container {
        id: text_of(v, &["ID", "Id"]),
        name,
        image: text_of(v, &["Image"]),
        state,
        status,
        restarts: v.get("Restarts").and_then(Value::as_u64),
        ..Container::default()
    })
}

fn cpu(v: &Value) -> Option<f64> {
    match v.get("CPUPerc").and_then(Value::as_str) {
        Some(text) => text.trim().trim_end_matches('%').parse().ok(),
        None => v.get("CPU")?.as_f64(),
    }
}

fn memory(v: &Value) -> Option<f64> {
    match v.get("MemUsage")? {
        Value::String(text) => size(text.split('/').next()?),
        other => other.as_f64(),
    }
}

/// "19.15MiB", "1.2GB".
fn size(text: &str) -> Option<f64> {
    let text = text.trim();
    let at = text.find(|c: char| c.is_ascii_alphabetic())?;
    let (number, unit) = text.split_at(at);
    let (prefix, base) = match unit.strip_suffix("iB") {
        Some(prefix) => (prefix, 1024.0_f64),
        None => (unit.strip_suffix('B')?, 1000.0),
    };
    let power = match prefix.to_ascii_uppercase().as_str() {
        "" => 0,
        "K" => 1,
        "M" => 2,
        "G" => 3,
        "T" => 4,
        "P" => 5,
        _ => return None,
    };
    Some(number.trim().parse::<f64>().ok()? * base.powi(power))
}

pub(super) fn readable_size(bytes: f64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes / 1024.0;
    let mut unit = UNITS[0];
    for next in &UNITS[1..] {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    format!("{value:.1} {unit}")
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub const DOCKER: &str = r#"@date
1765000000
@containers
{"Command":"\"docker-entrypoint.s…\"","CreatedAt":"2026-12-01 10:00:00 +0000 UTC","ID":"aaaa1111bbbb","Image":"postgres:17-alpine","Labels":"a=b","LocalVolumes":"1","Mounts":"data","Names":"web/db,db","Networks":"app","Ports":"5432/tcp","RunningFor":"3 weeks ago","Size":"0B","State":"running","Status":"Up 2 hours (healthy)"}
{"Command":"\"/app\"","CreatedAt":"2026-12-01 10:00:00 +0000 UTC","ID":"cccc2222dddd","Image":"app:1.2","Names":"api","State":"exited","Status":"Exited (1) 5 minutes ago"}
@restarts
aaaa1111bbbb 0
cccc2222dddd 7
@stats
{"BlockIO":"0B / 0B","CPUPerc":"12.50%","Container":"aaaa1111bbbb","ID":"aaaa1111bbbb","MemPerc":"0.24%","MemUsage":"19.5MiB / 7.66GiB","Name":"db","NetIO":"1kB / 2kB","PIDs":"5"}
{"BlockIO":"0B / 0B","CPUPerc":"0.00%","Container":"cccc2222dddd","ID":"cccc2222dddd","MemPerc":"0.00%","MemUsage":"0B / 0B","Name":"api","NetIO":"0B / 0B","PIDs":"0"}
"#;

    #[test]
    fn docker_json() {
        let (at, all) = parse(DOCKER);
        assert_eq!(at, 1_765_000_000_000);
        let [db, api] = all.as_slice() else {
            panic!("{all:?}")
        };
        assert_eq!((db.name.as_str(), db.cpu), ("db", Some(12.5)));
        assert_eq!(db.memory, Some(19.5 * 1024.0 * 1024.0));
        assert_eq!((api.name.as_str(), api.restarts), ("api", Some(7)));
        assert_eq!(api.cpu, None, "stopped");
    }

    #[test]
    fn podman_json() {
        let text = r#"@date
1765000000
@containers
{"Command":["sleep"],"Id":"eeee","Image":"docker.io/library/alpine:3","Names":["box"],"State":"running","Status":"Up 5 minutes","Restarts":2}
@stats
{"AvgCPU":0.1,"ContainerID":"eeee","Name":"box","CPU":1.5,"MemUsage":2048,"MemLimit":100000,"MemPerc":2.0}
"#;
        let (_, all) = parse(text);
        assert_eq!(all[0].name, "box");
        assert_eq!((all[0].cpu, all[0].memory), (Some(1.5), Some(2048.0)));
        assert_eq!(all[0].restarts, Some(2));
    }

    #[test]
    fn sizes() {
        assert_eq!(size("1.5kB"), Some(1500.0));
        assert_eq!(size(" 2GiB "), Some(2_147_483_648.0));
        assert_eq!(size("0B"), Some(0.0));
        assert_eq!(size("--"), None);
        assert_eq!(readable_size(20_447_232.0), "19.5 MiB");
    }
}
