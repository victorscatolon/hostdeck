//! systemd units.
use super::command::{Tool, read, script};
use hostdeck_core::Result;
use hostdeck_core::ssh::SshChannels;

pub(super) const UNITS: &str = script!(
    r#"command -v systemctl >/dev/null 2>&1 || exit 127
systemctl list-units --all --plain --no-legend --no-pager "$1""#
);
pub(super) const FAILED: &str = "--state=failed";
pub(super) const SERVICES: &str = "--type=service";

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Unit {
    pub name: String,
    pub load: String,
    /// "active", "failed"...
    pub active: String,
    /// "running", "exited"...
    pub sub: String,
    pub description: String,
}

/// `which` is one of the constants above.
pub(super) async fn list(channels: &dyn SshChannels, which: &str) -> Result<Vec<Unit>> {
    let output = read(channels, Tool::Systemd, UNITS, &[which]).await?;
    Ok(output.stdout.lines().filter_map(unit).collect())
}

fn unit(line: &str) -> Option<Unit> {
    // Old versions keep the mark of a failed unit.
    let line = line.trim_start_matches(['●', '*', '○', '×', ' ']);
    let mut fields = line.split_whitespace();
    let mut next = || fields.next().map(str::to_owned);
    Some(Unit {
        name: next()?,
        load: next()?,
        active: next()?,
        sub: next()?,
        description: fields.collect::<Vec<_>>().join(" "),
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub const SAMPLE: &str = "\
cron.service        loaded    active   running Regular background program processing daemon
nginx.service       loaded    failed   failed  A high performance web server and a reverse proxy server
ntp.service         not-found inactive dead    ntp.service
";

    #[test]
    fn reads_the_columns() {
        let all: Vec<Unit> = SAMPLE.lines().filter_map(unit).collect();
        assert_eq!(all.len(), 3);
        assert_eq!(
            (all[1].name.as_str(), all[1].active.as_str()),
            ("nginx.service", "failed")
        );
        assert_eq!(
            all[0].description,
            "Regular background program processing daemon"
        );
        assert_eq!(
            unit("● a.service loaded failed failed A").unwrap().name,
            "a.service"
        );
        assert_eq!(unit(""), None);
    }
}
