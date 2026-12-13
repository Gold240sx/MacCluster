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
