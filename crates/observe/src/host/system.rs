//! `/proc` and `df`.
use super::command::{Tool, read, script, sections};
use hostdeck_core::Result;
use hostdeck_core::ssh::SshChannels;
use std::collections::HashMap;

/// With `2` it samples the counters twice, for a rate without an earlier reading. `df` goes last and
/// with a limit, because a network drive that is gone blocks it.
pub(super) const READING: &str = script!(
    r#"[ "$(uname -s)" = Linux ] || exit 97
echo @os; uname -sr
s() { echo @counters; date +%s; cat /proc/uptime; grep "^cpu" /proc/stat; echo @net; cat /proc/net/dev; }
s; if [ "$1" = 2 ]; then sleep 1; s; fi
echo @load; cat /proc/loadavg
echo @memory; cat /proc/meminfo
echo @disk
if timeout 5 true 2>/dev/null; then timeout 5 df -P -k 2>/dev/null; else df -P -k 2>/dev/null; fi
exit 0"#
);

/// The percentage of `ps` is the average since the process started, so the counters are sampled here.
pub(super) const PROCESSES: &str = script!(
    r#"[ "$(uname -s)" = Linux ] || exit 97
s() { echo @cpu; grep "^cpu" /proc/stat; echo @processes; cat /proc/[0-9]*/stat 2>/dev/null; }
s; sleep 1; s
echo @memory; cat /proc/meminfo
echo @page; getconf PAGESIZE 2>/dev/null || echo 4096
echo @owner; ls -ld /proc/[0-9]* 2>/dev/null
exit 0"#
);

#[derive(Debug, Clone, Copy, PartialEq)]
struct Cpu {
    busy: u64,
    total: u64,
    cores: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Counters {
    at_ms: u64,
    uptime: f64,
    cpu: Option<Cpu>,
    /// Bytes received and sent.
    net: Option<(u64, u64)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Reading {
    pub cpu: Option<f64>,
    pub memory: Option<f64>,
    /// `None` without swap.
    pub swap: Option<f64>,
    pub load: Option<[f64; 3]>,
    pub received: Option<f64>,
    pub sent: Option<f64>,
    pub uptime: Option<f64>,
    /// Mount point and percent, the fullest first.
    pub disks: Vec<(String, f64)>,
}

pub(super) struct Taken {
    pub os: String,
    pub at_ms: u64,
    pub reading: Reading,
    pub counters: Counters,
}

pub(super) async fn take(channels: &dyn SshChannels, before: Option<&Counters>) -> Result<Taken> {
    let samples = if before.is_some() { "1" } else { "2" };
    let output = read(channels, Tool::System, READING, &[samples]).await?;
    parse(&output.stdout, before)
        .ok_or_else(|| super::command::failure(Tool::System, output.code, ""))
}

fn parse(text: &str, before: Option<&Counters>) -> Option<Taken> {
    let sections = sections(text, &["os", "counters", "net", "load", "memory", "disk"]);
    let find = |name: &str| {
        sections
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(&[][..], |(_, lines)| lines.as_slice())
    };
    let mut samples: Vec<Counters> = Vec::new();
    for (name, lines) in &sections {
        match *name {
            "counters" => samples.push(counters(lines)?),
            "net" => {
                if let Some(last) = samples.last_mut() {
                    last.net = network(lines);
                }
            }
            _ => {}
        }
    }
    let now = samples.pop()?;
    let before = samples.first().or(before);
    let memory = Memory::parse(find("memory"));
    let (received, sent) = before.and_then(|b| net_rate(b, &now)).unzip();
    let reading = Reading {
        cpu: before.and_then(|b| cpu_percent(b.cpu?, now.cpu?)),
        memory: memory.used_percent(),
        swap: memory.swap_percent(),
        load: load(find("load")),
        received,
        sent,
        uptime: Some(now.uptime),
        disks: disks(find("disk")),
    };
    Some(Taken {
        os: find("os").first().copied().unwrap_or("Linux").to_owned(),
        at_ms: now.at_ms,
        reading,
        counters: now,
    })
}

fn counters(lines: &[&str]) -> Option<Counters> {
    Some(Counters {
        at_ms: lines.first()?.trim().parse::<u64>().ok()? * 1000,
        uptime: first_number(lines.get(1)?)?,
        cpu: cpu(lines),
        net: None,
    })
}

fn first_number(line: &str) -> Option<f64> {
    line.split_whitespace().next()?.parse().ok()
}

fn cpu(lines: &[&str]) -> Option<Cpu> {
    let all = lines.iter().find_map(|l| l.strip_prefix("cpu "))?;
    // user nice system idle iowait irq softirq steal; the guests are already inside user and nice.
    let fields: Vec<u64> = all
        .split_whitespace()
        .take(8)
        .filter_map(|f| f.parse().ok())
        .collect();
    let total: u64 = fields.iter().sum();
    let idle = fields.get(3)? + fields.get(4).unwrap_or(&0);
    let cores = lines
        .iter()
        .filter(|l| l.starts_with("cpu") && !l.starts_with("cpu "))
        .count();
    Some(Cpu {
        busy: total - idle,
        total,
        cores: u32::try_from(cores).unwrap_or(1).max(1),
    })
}

fn cpu_percent(before: Cpu, now: Cpu) -> Option<f64> {
    let total = now.total.checked_sub(before.total).filter(|t| *t > 0)?;
    // The time waiting for the disk may go back a little.
    let busy = now.busy.saturating_sub(before.busy);
    Some(percent(busy as f64, total as f64))
}

fn percent(part: f64, whole: f64) -> f64 {
    (part / whole * 100.0).clamp(0.0, 100.0)
}

/// Bytes per second. Nothing after a restart, or when an interface went away.
fn net_rate(before: &Counters, now: &Counters) -> Option<(f64, f64)> {
    let seconds = now.uptime - before.uptime;
    if seconds <= 0.0 {
        return None;
    }
    let (before, now) = (before.net?, now.net?);
    let rate = |a: u64, b: u64| b.checked_sub(a).map(|bytes| bytes as f64 / seconds);
    Some((rate(before.0, now.0)?, rate(before.1, now.1)?))
}

/// Traffic on these also goes through a physical interface, and would count twice.
fn is_virtual(interface: &str) -> bool {
    const STARTS: [&str; 17] = [
        "veth", "docker", "br-", "virbr", "vnet", "tap", "tun", "wg", "cni", "flannel", "cali",
        "vxlan", "kube", "dummy", "ifb", "bond", "lxc",
    ];
    STARTS.iter().any(|s| interface.starts_with(s))
        // VLAN.
        || interface.contains('.')
        || interface
            .strip_prefix("br")
            .is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()))
}

fn network(lines: &[&str]) -> Option<(u64, u64)> {
    let all: Vec<(&str, u64, u64)> = lines
        .iter()
        .filter_map(|line| {
            // An old kernel leaves no space after the colon.
            let (name, rest) = line.split_once(':')?;
            let fields: Vec<&str> = rest.split_whitespace().collect();
            Some((
                name.trim(),
                fields.first()?.parse().ok()?,
                fields.get(8)?.parse().ok()?,
            ))
        })
        .filter(|(name, _, _)| *name != "lo")
        .collect();
    let physical = all.iter().any(|(name, _, _)| !is_virtual(name));
    all.iter()
        .filter(|(name, _, _)| !physical || !is_virtual(name))
        .map(|(_, rx, tx)| (*rx, *tx))
        .reduce(|a, b| (a.0 + b.0, a.1 + b.1))
}

fn load(lines: &[&str]) -> Option<[f64; 3]> {
    let mut fields = lines.first()?.split_whitespace().map(str::parse);
    let mut next = || fields.next()?.ok();
    Some([next()?, next()?, next()?])
}

/// In kB.
struct Memory(HashMap<String, f64>);

impl Memory {
    fn parse(lines: &[&str]) -> Self {
        Self(
            lines
                .iter()
                .filter_map(|l| {
                    let (name, rest) = l.split_once(':')?;
                    Some((name.to_owned(), first_number(rest)?))
                })
                .collect(),
        )
    }

    fn get(&self, name: &str) -> Option<f64> {
        self.0.get(name).copied()
    }

    fn total(&self) -> Option<f64> {
        self.get("MemTotal").filter(|t| *t > 0.0)
    }

    fn used_percent(&self) -> Option<f64> {
        let total = self.total()?;
        // Kernels before 3.14 do not have the first.
        let available = self.get("MemAvailable").or_else(|| {
            let cache = self.get("Buffers").unwrap_or(0.0) + self.get("Cached").unwrap_or(0.0);
            Some(self.get("MemFree")? + cache)
        })?;
        Some(percent(total - available, total))
    }

    fn swap_percent(&self) -> Option<f64> {
        let total = self.get("SwapTotal").filter(|t| *t > 0.0)?;
        Some(percent(total - self.get("SwapFree")?, total))
    }
}

fn is_pseudo(device: &str, mount: &str) -> bool {
    const DEVICES: [&str; 23] = [
        "tmpfs",
        "devtmpfs",
        "udev",
        "dev",
        "run",
        "shm",
        "none",
        "proc",
        "sysfs",
        "devfs",
        "cgroup",
        "cgroup2",
        "cgmfs",
        "cgroup_root",
        "efivarfs",
        "ramfs",
        "rootfs",
        "squashfs",
        "portal",
        "drivers",
        "gvfsd-fuse",
        "lxcfs",
        "nsfs",
    ];
    // Read-only images are always full.
    let image = ["/dev/loop", "/dev/sr", "/dev/fuse"]
        .iter()
        .any(|d| device.starts_with(d));
    let layer = matches!(device, "overlay" | "fuse-overlayfs" | "aufs") && mount != "/";
    // In a container these files are mounted one by one from the disk of the host.
    let file = ["/etc/hosts", "/etc/hostname", "/etc/resolv.conf"].contains(&mount);
    let kernel = ["/proc/", "/sys/", "/dev/", "/run/"]
        .iter()
        .any(|d| mount.starts_with(d));
    DEVICES.contains(&device) || image || layer || file || kernel
}

fn disks(lines: &[&str]) -> Vec<(String, f64)> {
    let mut found: Vec<(String, String, f64)> = Vec::new();
    for line in lines {
        let Some((device, mount, used)) = disk(line) else {
            continue;
        };
        if is_pseudo(device, mount) {
            continue;
        }
        // The same file system in several places counts once, at the shortest path.
        match found.iter_mut().find(|(d, _, _)| d == device) {
            Some(known) if mount.len() < known.1.len() => known.1 = mount.to_owned(),
            Some(_) => {}
            None => found.push((device.to_owned(), mount.to_owned(), used)),
        }
    }
    found.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
    found.into_iter().map(|(_, m, used)| (m, used)).collect()
}

/// `Filesystem 1024-blocks Used Available Capacity Mounted on`; the mount point may have spaces.
fn disk(line: &str) -> Option<(&str, &str, f64)> {
    let (before, mount) = line.split_once("% ")?;
    let mut fields = before.split_whitespace().rev();
    fields.next()?;
    let available: f64 = fields.next()?.parse().ok()?;
    let used: f64 = fields.next()?.parse().ok()?;
    let blocks: f64 = fields.next()?.parse().ok()?;
    let device = fields.next_back()?;
    // As `df` does: what is reserved for root does not count as free.
    let usable = used + available.max(0.0);
    (blocks > 0.0 && usable > 0.0).then(|| (device, mount.trim(), percent(used, usable)))
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Process {
    pub pid: u32,
    pub user: String,
    pub name: String,
    /// 100 is a whole core, as in `top`.
    pub cpu: f64,
    pub memory: f64,
}

/// Ordered by CPU.
pub(super) async fn processes(channels: &dyn SshChannels) -> Result<Vec<Process>> {
    let output = read(channels, Tool::System, PROCESSES, &[]).await?;
    Ok(parse_processes(&output.stdout))
}

struct Stat<'a> {
    pid: u32,
    name: &'a str,
    ticks: u64,
    started: u64,
    pages: f64,
}

fn stat(line: &str) -> Option<Stat<'_>> {
    // The name may have spaces and parentheses.
    let (pid, rest) = line.split_once(" (")?;
    let (name, rest) = rest.rsplit_once(") ")?;
    let fields: Vec<&str> = rest.split(' ').collect();
    let number = |i: usize| fields.get(i)?.parse::<u64>().ok();
    Some(Stat {
        pid: pid.parse().ok()?,
        name,
        ticks: number(11)? + number(12)?,
        started: number(19)?,
        pages: number(21)? as f64,
    })
}

fn parse_processes(text: &str) -> Vec<Process> {
    let sections = sections(text, &["cpu", "processes", "memory", "page", "owner"]);
    let all = |name: &str| -> Vec<&[&str]> {
        sections
            .iter()
            .filter(|(n, _)| *n == name)
            .map(|(_, lines)| lines.as_slice())
            .collect()
    };
    let one = |name: &str| all(name).first().copied().unwrap_or(&[]);
    let (cpus, samples) = (all("cpu"), all("processes"));
    let (&[cpu_before, cpu_now], &[before, now]) = (cpus.as_slice(), samples.as_slice()) else {
        return Vec::new();
    };
    // Time each core had between the samples.
    let core = cpu(cpu_before).zip(cpu(cpu_now)).and_then(|(a, b)| {
        let ticks = b.total.checked_sub(a.total).filter(|t| *t > 0)?;
        Some(ticks as f64 / f64::from(b.cores))
    });
    let total = Memory::parse(one("memory")).total();
    let page = one("page")
        .first()
        .and_then(|l| first_number(l))
        .unwrap_or(4096.0)
        / 1024.0;
    let owners: HashMap<&str, &str> = one("owner")
        .iter()
        .filter_map(|l| {
            let pid = l.rsplit_once("/proc/")?.1.trim();
            Some((pid, l.split_whitespace().nth(2)?))
        })
        .collect();
    let earlier: HashMap<(u32, u64), u64> = before
        .iter()
        .filter_map(|l| stat(l))
        .map(|s| ((s.pid, s.started), s.ticks))
        .collect();
    let mut found: Vec<Process> = now
        .iter()
        .filter_map(|l| stat(l))
        .filter_map(|s| {
            let ticks = s.ticks.saturating_sub(*earlier.get(&(s.pid, s.started))?);
            Some(Process {
                pid: s.pid,
                user: owners
                    .get(s.pid.to_string().as_str())
                    .copied()
                    .unwrap_or_default()
                    .to_owned(),
                name: super::text::plain(s.name),
                cpu: core.map_or(0.0, |core| ticks as f64 / core * 100.0),
                memory: total.map_or(0.0, |total| percent(s.pages * page, total)),
            })
        })
        .collect();
    found.sort_by(|a, b| {
        (b.cpu.total_cmp(&a.cpu))
            .then_with(|| b.memory.total_cmp(&a.memory))
            .then_with(|| a.pid.cmp(&b.pid))
    });
    found
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub const DEBIAN: &str = include_str!("samples/debian.txt");
    pub const CONTAINER: &str = include_str!("samples/container.txt");

    #[test]
    fn debian_host() {
        let taken = parse(DEBIAN, None).unwrap();
        assert_eq!(taken.os, "Linux 6.1.0-28-amd64");
        assert_eq!(taken.at_ms, 1_765_000_001_000);
        let r = taken.reading;
        // 400 ticks passed, 100 of them not idle.
        assert_eq!(r.cpu, Some(25.0));
        assert_eq!(r.memory, Some(50.0));
        assert_eq!(r.swap, Some(25.0));
        assert_eq!(r.load, Some([0.52, 0.58, 0.59]));
        assert_eq!((r.received, r.sent), (Some(2000.0), Some(1000.0)));
        assert_eq!(r.uptime, Some(350_736.47));
        let mounts: Vec<&str> = r.disks.iter().map(|(m, _)| m.as_str()).collect();
        assert_eq!(mounts, ["/srv/my data", "/", "/boot/efi"]);
        assert_eq!(r.disks[0].1, 80.0);
    }

    #[test]
    fn a_later_reading_uses_the_earlier_one() {
        let first = parse(DEBIAN, None).unwrap();
        let single = DEBIAN.replacen("@counters", "@ignored", 1);
        assert_eq!(parse(&single, None).unwrap().reading.cpu, None);
        let mut before = first.counters.clone();
        before.uptime -= 10.0;
        before.net = before.net.map(|(rx, tx)| (rx - 500, tx));
        let second = parse(&single, Some(&before)).unwrap().reading;
        assert_eq!((second.received, second.sent), (Some(50.0), Some(0.0)));
        assert_eq!(second.cpu, None, "no time passed");
        // Restarted: the counters began again.
        before.uptime = 9e9;
        assert_eq!(
            parse(&single, Some(&before)).unwrap().reading.received,
            None
        );
    }

    #[test]
    fn inside_a_container() {
        let r = parse(CONTAINER, None).unwrap().reading;
        let disks: Vec<&str> = r.disks.iter().map(|(m, _)| m.as_str()).collect();
        assert_eq!(
            disks,
            ["/"],
            "only the root, not the files mounted from the host"
        );
        assert_eq!(r.swap, None);
        assert!(r.cpu.is_some() && r.received.is_some());
        assert!(parse("", None).is_none());
    }

    #[test]
    fn an_old_kernel_does_not_say_what_is_available() {
        let old = [
            "MemTotal: 1000 kB",
            "MemFree: 100 kB",
            "Buffers: 100 kB",
            "Cached: 300 kB",
        ];
        assert_eq!(Memory::parse(&old).used_percent(), Some(50.0));
    }

    #[test]
    fn processes_by_use_of_the_moment() {
        let line = |pid: u32, name: &str, ticks: u64, pages: u64| {
            format!(
                "{pid} ({name}) S 1 1 1 0 -1 4194560 1 0 0 0 {ticks} 0 0 0 20 0 1 0 77 1000000 {pages} 18446744073709551615 1 1"
            )
        };
        let text = [
            "@cpu",
            "cpu  0 0 0 0 0 0 0 0 0 0",
            "cpu0 0 0 0 0",
            "cpu1 0 0 0 0",
            "@processes",
            &line(1, "systemd", 500, 256),
            &line(42, "tmux: (server) x", 10, 0),
            "@cpu",
            "cpu  100 0 0 100 0 0 0 0 0 0",
            "cpu0 0 0 0 0",
            "cpu1 0 0 0 0",
            "@processes",
            &line(1, "systemd", 500, 256),
            &line(42, "tmux: (server) x", 60, 0),
            &line(99, "cat", 1, 1),
            "@memory",
            "MemTotal:       4096 kB",
            "@page",
            "4096",
            "@owner",
            "dr-xr-xr-x    9 root     root             0 Dec 24 20:00 /proc/1",
            "dr-xr-xr-x 9 deck deck 0 Dec 24 20:00 /proc/42",
        ]
        .join("\n");
        let found = parse_processes(&text);
        assert_eq!(
            found.len(),
            2,
            "a process of a single sample has no use yet"
        );
        assert_eq!(
            (found[0].name.as_str(), found[0].cpu),
            ("tmux: (server) x", 50.0)
        );
        assert_eq!((found[0].pid, found[0].user.as_str()), (42, "deck"));
        assert_eq!((found[1].user.as_str(), found[1].memory), ("root", 25.0));
    }
}
