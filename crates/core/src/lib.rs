//! Shared domain types used by the agent, CLI and scheduler.

pub use mc_protocol::{Arch, MachineInfo};

/// Default TCP port the agent listens on.
pub const DEFAULT_AGENT_PORT: u16 = 7420;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("protocol version mismatch: local {local}, remote {remote}")]
    VersionMismatch { local: u32, remote: u32 },
    #[error("machine {0} is not paired")]
    NotPaired(String),
}

/// This Mac's short name, e.g. `Michaels-iMac`.
pub fn local_name() -> String {
    let h = hostname::get()
        .ok()
        .and_then(|h| h.into_string().ok())
        .unwrap_or_else(|| "mac".into());
    h.trim_end_matches(".local").to_string()
}

/// Describe this Mac.
pub fn local_machine(name: &str) -> MachineInfo {
    MachineInfo {
        name: name.to_string(),
        arch: Arch::current(),
        cpu_cores: std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(1),
        memory_bytes: total_memory().unwrap_or(0),
        macos: toolchain().0.clone(),
        xcode: toolchain().1.clone(),
    }
}

/// File in the agent's home with what it's hosting for other Macs.
pub const HOSTING_FILE: &str = "agent-stats.json";

/// The local agent's hosting report, if it's running (written in the last 10 s).
pub fn read_hosting(home: &std::path::Path) -> Option<mc_protocol::Hosting> {
    let h: mc_protocol::Hosting =
        serde_json::from_slice(&std::fs::read(home.join(HOSTING_FILE)).ok()?).ok()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    (now.saturating_sub(h.updated) <= 10).then_some(h)
}

/// (macOS version, Xcode version), looked up once per process.
fn toolchain() -> &'static (Option<String>, Option<String>) {
    static T: std::sync::OnceLock<(Option<String>, Option<String>)> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        if !cfg!(target_os = "macos") {
            return (None, None);
        }
        let macos = run_out("sw_vers", &["-productVersion"]).map(|s| s.trim().to_string());
        // `xcodebuild -version` fails when only the Command Line Tools are selected.
        // Ask xcode-select first: on a Mac without developer tools, running
        // xcodebuild pops up an installer dialog.
        let dev_dir = run_out("/usr/bin/xcode-select", &["-p"]).unwrap_or_default();
        let xcode = if dev_dir.contains(".app/") {
            run_out("/usr/bin/xcodebuild", &["-version"]).and_then(|s| parse_xcode_version(&s))
        } else {
            None
        };
        (macos, xcode)
    })
}

/// "Xcode 26.3\nBuild version 17C529" -> "26.3 (17C529)".
pub fn parse_xcode_version(out: &str) -> Option<String> {
    let ver = out.lines().find_map(|l| l.strip_prefix("Xcode "))?.trim();
    match out.lines().find_map(|l| l.strip_prefix("Build version ")) {
        Some(b) => Some(format!("{ver} ({})", b.trim())),
        None => Some(ver.to_string()),
    }
}

fn total_memory() -> Option<u64> {
    if cfg!(target_os = "macos") {
        let out = std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()?;
        String::from_utf8(out.stdout).ok()?.trim().parse().ok()
    } else {
        let info = std::fs::read_to_string("/proc/meminfo").ok()?;
        let kb: u64 = info
            .lines()
            .find(|l| l.starts_with("MemTotal:"))?
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()?;
        Some(kb * 1024)
    }
}

/// Human-readable byte count, e.g. `128 GB`.
pub fn format_gb(bytes: u64) -> String {
    format!("{} GB", (bytes as f64 / 1_073_741_824.0).round() as u64)
}

pub use mc_protocol::MemoryStats;

/// Current memory picture of this Mac.
pub fn memory_stats() -> MemoryStats {
    if cfg!(target_os = "macos") {
        macos_memory().unwrap_or_default()
    } else {
        linux_memory().unwrap_or_default()
    }
}

fn run_out(cmd: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(cmd).args(args).output().ok()?;
    String::from_utf8(out.stdout).ok()
}

fn macos_memory() -> Option<MemoryStats> {
    let total = total_memory()?;
    let vm = run_out("/usr/bin/vm_stat", &[])?;
    let page: u64 = vm
        .lines()
        .next()?
        .split("page size of ")
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let get = |key: &str| -> u64 {
        vm.lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split(':').nth(1))
            .and_then(|v| v.trim().trim_end_matches('.').parse::<u64>().ok())
            .unwrap_or(0)
            * page
    };
    let wired = get("Pages wired down");
    let compressed = get("Pages occupied by compressor");
    let cached = get("File-backed pages");
    let purgeable = get("Pages purgeable");
    let free = get("Pages free") + get("Pages speculative");
    let internal = get("Anonymous pages");
    let app = internal.saturating_sub(purgeable);
    let (swap_used, swap_total) =
        parse_swapusage(&run_out("/usr/sbin/sysctl", &["-n", "vm.swapusage"]).unwrap_or_default());
    let pressure_free_pct = run_out("/usr/sbin/sysctl", &["-n", "kern.memorystatus_level"])
        .and_then(|s| s.trim().parse().ok());
    let swapped_in = get("Swapins");
    let swapped_out = get("Swapouts");
    Some(MemoryStats {
        swapped_in,
        swapped_out,
        total,
        app,
        wired,
        compressed,
        cached,
        free,
        swap_used,
        swap_total,
        pressure_free_pct,
    })
}

/// Parse `total = 13312.00M  used = 12294.50M  free = 1017.50M`.
fn parse_swapusage(s: &str) -> (u64, u64) {
    let field = |name: &str| -> u64 {
        s.split(&format!("{name} = "))
            .nth(1)
            .and_then(|r| r.split_whitespace().next())
            .map(|v| {
                let (num, unit) = v.split_at(v.len().saturating_sub(1));
                let n: f64 = num.parse().unwrap_or(0.0);
                let mult = match unit {
                    "G" => 1u64 << 30,
                    "M" => 1 << 20,
                    "K" => 1 << 10,
                    _ => 1,
                };
                (n * mult as f64) as u64
            })
            .unwrap_or(0)
    };
    (field("used"), field("total"))
}

fn linux_memory() -> Option<MemoryStats> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let get = |k: &str| -> u64 {
        info.lines()
            .find(|l| l.starts_with(k))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    let total = get("MemTotal:");
    let free = get("MemFree:");
    let cached = get("Cached:") + get("Buffers:");
    let swap_total = get("SwapTotal:");
    let swap_used = swap_total.saturating_sub(get("SwapFree:"));
    Some(MemoryStats {
        total,
        app: total.saturating_sub(free + cached),
        wired: 0,
        compressed: 0,
        cached,
        free,
        swap_used,
        swap_total,
        pressure_free_pct: Some((get("MemAvailable:") * 100 / total.max(1)) as u8),
        swapped_in: 0,
        swapped_out: 0,
    })
}

/// Resident memory and process count of each process group.
/// Memory of each job: every process in its process group plus every
/// descendant of its leader, even ones that started their own group
/// (setsid/detached workers). Keyed by the job's leader pid.
pub fn job_memory(leaders: &[u32]) -> std::collections::HashMap<u32, (u64, u32)> {
    let mut out = std::collections::HashMap::new();
    let Some(ps) = run_out("ps", &["-axo", "pid=,ppid=,pgid=,rss="]) else {
        return out;
    };
    let rows: Vec<(u32, u32, u32, u64)> = ps
        .lines()
        .filter_map(|l| {
            let f: Vec<_> = l.split_whitespace().collect();
            Some((
                f.first()?.parse().ok()?,
                f.get(1)?.parse().ok()?,
                f.get(2)?.parse().ok()?,
                f.get(3)?.parse().ok()?,
            ))
        })
        .collect();
    for &leader in leaders {
        let mut members: std::collections::HashSet<u32> = rows
            .iter()
            .filter(|r| r.2 == leader || r.0 == leader)
            .map(|r| r.0)
            .collect();
        loop {
            let before = members.len();
            for r in &rows {
                if members.contains(&r.1) {
                    members.insert(r.0);
                }
            }
            if members.len() == before {
                break;
            }
        }
        let rss = rows
            .iter()
            .filter(|r| members.contains(&r.0))
            .map(|r| r.3 * 1024)
            .sum();
        out.insert(leader, (rss, members.len() as u32));
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn job_memory_follows_detached_children() {
        use std::os::unix::process::CommandExt;
        let mut child = std::process::Command::new("sh")
            .args([
                "-c",
                "sleep 30 & perl -e 'use POSIX; POSIX::setsid(); sleep 30' & wait",
            ])
            .process_group(0)
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let pid = child.id();
        let (rss, count) = super::job_memory(&[pid])[&pid];
        let _ = std::process::Command::new("kill")
            .args(["-9", "--", &format!("-{pid}")])
            .status();
        let _ = std::process::Command::new("pkill")
            .args(["-f", "POSIX::setsid"])
            .status();
        let _ = child.wait();
        assert!(count >= 3, "found {count} processes");
        assert!(rss > 0);
    }

    #[test]
    fn xcode_version_parses() {
        assert_eq!(
            super::parse_xcode_version("Xcode 26.3\nBuild version 17C529\n").as_deref(),
            Some("26.3 (17C529)")
        );
        assert_eq!(super::parse_xcode_version("xcode-select: error"), None);
    }

    #[test]
    fn swapusage_parses() {
        let (used, total) = super::parse_swapusage(
            "total = 13312.00M  used = 12294.50M  free = 1017.50M  (encrypted)",
        );
        assert_eq!(total, 13312 << 20);
        assert_eq!(used, (12294.5 * 1048576.0) as u64);
    }

    #[test]
    fn this_machine_reports_memory() {
        let m = super::memory_stats();
        assert!(m.total > 0);
    }
}
