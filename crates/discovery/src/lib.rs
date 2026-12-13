//! Bonjour (mDNS / DNS-SD) discovery of MacCluster agents on the LAN.

use anyhow::Result;
use mc_protocol::MachineInfo;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

/// DNS-SD service type agents advertise.
pub const SERVICE_TYPE: &str = "_maccluster._tcp.local.";

/// An agent seen on the network.
#[derive(Debug, Clone)]
pub struct Found {
    pub name: String,
    pub fingerprint: Option<String>,
    pub arch: Option<String>,
    pub memory_bytes: Option<u64>,
    /// Reachable addresses, best first (Thunderbolt Bridge link-local first).
    pub addrs: Vec<SocketAddr>,
}

/// Keeps the advertisement alive while held.
pub struct Advertisement {
    daemon: ServiceDaemon,
}

impl Drop for Advertisement {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

/// Advertise this agent so `mc machines` can find it.
pub fn advertise(machine: &MachineInfo, port: u16, fingerprint: &str) -> Result<Advertisement> {
    let daemon = ServiceDaemon::new()?;
    let host = format!("{}.local.", sanitize(&machine.name));
    let arch = format!("{:?}", machine.arch).to_lowercase();
    let mem = machine.memory_bytes.to_string();
    let props = [
        ("fp", fingerprint),
        ("arch", arch.as_str()),
        ("mem", mem.as_str()),
        ("v", "1"),
    ];
    let info = ServiceInfo::new(SERVICE_TYPE, &machine.name, &host, "", port, &props[..])?
        .enable_addr_auto();
    daemon.register(info)?;
    Ok(Advertisement { daemon })
}

/// Look for agents for up to `wait`. Returns early once `stop_at` is found.
pub fn browse(wait: Duration, stop_at: Option<&str>) -> Result<Vec<Found>> {
    let daemon = ServiceDaemon::new()?;
    let rx = daemon.browse(SERVICE_TYPE)?;
    let deadline = Instant::now() + wait;
    let mut seen: HashMap<String, Found> = HashMap::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let Ok(ev) = rx.recv_timeout(left) else { break };
        if let ServiceEvent::ServiceResolved(s) = ev {
            let name = s
                .fullname
                .strip_suffix(&format!(".{SERVICE_TYPE}"))
                .unwrap_or(&s.fullname)
                .replace("\\032", " ");
            let mut ips: Vec<IpAddr> = s.addresses.iter().map(|a| a.to_ip_addr()).collect();
            ips.retain(|ip| !ip.is_loopback() && !is_v6_link_local(ip));
            // An agent can resolve several times as each of its addresses
            // is learned, so merge rather than replace.
            let entry = seen.entry(name.clone()).or_insert_with(|| Found {
                name: name.clone(),
                fingerprint: None,
                arch: None,
                memory_bytes: None,
                addrs: Vec::new(),
            });
            if let Some(fp) = s.get_property_val_str("fp") {
                entry.fingerprint = Some(fp.to_string());
            }
            if let Some(arch) = s.get_property_val_str("arch") {
                entry.arch = Some(arch.to_string());
            }
            if let Some(mem) = s.get_property_val_str("mem").and_then(|m| m.parse().ok()) {
                entry.memory_bytes = Some(mem);
            }
            for ip in ips {
                let a = SocketAddr::new(ip, s.port);
                if !entry.addrs.contains(&a) {
                    entry.addrs.push(a);
                }
            }
            entry.addrs.sort_by_key(|a| rank(&a.ip()));
            // Stop early only once the wanted agent has a usable address.
            if stop_at.is_some_and(|n| n.eq_ignore_ascii_case(&name)) && !entry.addrs.is_empty() {
                break;
            }
        }
    }
    let _ = daemon.shutdown();
    let mut v: Vec<Found> = seen.into_values().collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(v)
}

fn is_v6_link_local(ip: &IpAddr) -> bool {
    matches!(ip, IpAddr::V6(v6) if (v6.segments()[0] & 0xffc0) == 0xfe80)
}

/// Lower is better. A Thunderbolt Bridge normally self-assigns 169.254.x.x,
/// and it is far faster than Wi-Fi, so try it first.
fn rank(ip: &IpAddr) -> u8 {
    match ip {
        IpAddr::V4(v4) if v4.is_link_local() => 0,
        IpAddr::V4(_) => 1,
        IpAddr::V6(_) => 2,
    }
}

fn sanitize(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    s.trim_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thunderbolt_link_local_is_preferred() {
        let mut ips: Vec<IpAddr> = vec![
            "192.168.1.5".parse().unwrap(),
            "169.254.3.4".parse().unwrap(),
        ];
        ips.sort_by_key(rank);
        assert_eq!(ips[0].to_string(), "169.254.3.4");
    }

    #[test]
    fn host_names_are_dns_safe() {
        assert_eq!(sanitize("Michael's iMac"), "Michael-s-iMac");
    }
}
