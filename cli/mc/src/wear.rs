//! SSD wear from swapping. A MacBook's SSD is soldered in, so every byte
//! written to swap wears a part that can't be replaced.

use serde::Serialize;
use std::process::Command;

#[derive(Serialize, Default, Clone)]
pub struct Wear {
    /// Bytes written to swap since boot.
    pub swap_written: u64,
    /// Seconds since boot.
    pub uptime_secs: u64,
    /// Lifetime SSD figures (read natively; smartctl only as a fallback).
    pub ssd: Option<Ssd>,
    /// True only when neither the native read nor smartctl worked.
    pub smartctl_missing: bool,
}

#[derive(Serialize, Default, Clone)]
pub struct Ssd {
    /// Total bytes ever written to the internal SSD.
    pub data_written: u64,
    /// Bytes ever read.
    pub data_read: u64,
    /// The drive's own estimate of rated endurance used, in percent.
    pub percent_used: Option<u32>,
    pub power_on_hours: Option<u64>,
    /// Where the figures came from: "nvme", "sata" or "smartctl".
    pub source: String,
}

#[cfg(target_os = "macos")]
mod native {
    #[repr(C)]
    #[derive(Default)]
    struct Info {
        kind: i32,
        bytes_written: u64,
        bytes_read: u64,
        percent_used: i32,
        power_on_hours: i64,
    }
    extern "C" {
        fn mc_read_ssd(out: *mut Info) -> i32;
    }

    /// Read SMART through IOKit, no extra tools needed.
    pub fn read() -> Option<super::Ssd> {
        let mut i = Info::default();
        // SAFETY: the C side fills a plain struct we own.
        if unsafe { mc_read_ssd(&mut i) } != 0 || i.bytes_written == 0 {
            return None;
        }
        Some(super::Ssd {
            data_written: i.bytes_written,
            data_read: i.bytes_read,
            percent_used: (i.percent_used >= 0).then_some(i.percent_used as u32),
            power_on_hours: (i.power_on_hours >= 0).then_some(i.power_on_hours as u64),
            source: if i.kind == 1 { "nvme" } else { "sata" }.into(),
        })
    }
}

fn out(cmd: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(cmd).args(args).output().ok()?;
    String::from_utf8(o.stdout).ok()
}

fn uptime_secs() -> u64 {
    // kern.boottime: "{ sec = 1765500000, usec = 0 } ..."
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    out("/usr/sbin/sysctl", &["-n", "kern.boottime"])
        .and_then(|s| {
            s.split("sec = ")
                .nth(1)?
                .split(',')
                .next()?
                .trim()
                .parse::<u64>()
                .ok()
        })
        .map(|boot| now.saturating_sub(boot))
        .or_else(|| {
            std::fs::read_to_string("/proc/uptime")
                .ok()?
                .split('.')
                .next()?
                .parse()
                .ok()
        })
        .unwrap_or(0)
}

fn find_smartctl() -> Option<&'static str> {
    [
        "/opt/homebrew/bin/smartctl",
        "/usr/local/bin/smartctl",
        "/usr/sbin/smartctl",
        "/usr/bin/smartctl",
    ]
    .into_iter()
    .find(|p| std::path::Path::new(p).exists())
}

/// NVMe "Data Units Written: 123,456 [63.2 TB]": units of 512,000 bytes.
fn units(text: &str, key: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.trim_start().starts_with(key))?;
    let n: u64 = line
        .split(':')
        .nth(1)?
        .split('[')
        .next()?
        .trim()
        .replace(',', "")
        .parse()
        .ok()?;
    Some(n * 512_000)
}

fn number(text: &str, key: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.trim_start().starts_with(key))?;
    line.split(':')
        .nth(1)?
        .trim()
        .trim_end_matches('%')
        .replace(',', "")
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// Swap and uptime only (cheap; no smartctl).
pub fn read_light() -> Wear {
    Wear {
        uptime_secs: uptime_secs(),
        ..Default::default()
    }
}

pub fn read(swapped_out: u64) -> Wear {
    let mut w = Wear {
        swap_written: swapped_out,
        uptime_secs: uptime_secs(),
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    if let Some(ssd) = native::read() {
        w.ssd = Some(ssd);
        return w;
    }
    match find_smartctl() {
        Some(bin) => {
            if let Some(text) =
                out(bin, &["-a", "disk0"]).or_else(|| out(bin, &["-a", "/dev/nvme0"]))
            {
                if let Some(data_written) = units(&text, "Data Units Written") {
                    w.ssd = Some(Ssd {
                        data_written,
                        data_read: units(&text, "Data Units Read").unwrap_or(0),
                        percent_used: number(&text, "Percentage Used").map(|v| v as u32),
                        power_on_hours: number(&text, "Power On Hours"),
                        source: "smartctl".into(),
                    });
                }
            }
        }
        None => w.smartctl_missing = cfg!(target_os = "macos"),
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_smartctl_nvme_output() {
        let t = "Percentage Used:                    3%\nData Units Read:                    98,765,432 [50.5 TB]\nData Units Written:                 123,456,789 [63.2 TB]\nPower On Hours:                     4,321\n";
        assert_eq!(units(t, "Data Units Written"), Some(123_456_789 * 512_000));
        assert_eq!(number(t, "Percentage Used"), Some(3));
        assert_eq!(number(t, "Power On Hours"), Some(4321));
    }
}
