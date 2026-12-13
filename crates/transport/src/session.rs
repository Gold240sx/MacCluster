//! Client side of a connection to an agent: TLS plus the Hello exchange.

use crate::{read_message, tls, write_message};
use anyhow::{anyhow, bail, Context, Result};
use mc_protocol::{MachineInfo, Message, PROTOCOL_VERSION};
use mc_security::Identity;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;

pub struct Session {
    pub stream: TlsStream<TcpStream>,
    pub addr: SocketAddr,
    /// The agent's certificate fingerprint, as seen on this connection.
    pub server_fp: String,
    pub server: MachineInfo,
}

impl Session {
    /// Connect to the first address that answers, then exchange Hello.
    pub async fn open(id: &Identity, me: &MachineInfo, addrs: &[SocketAddr]) -> Result<Self> {
        let mut last = None;
        for &addr in addrs {
            match tokio::time::timeout(Duration::from_secs(3), connect_tcp(addr)).await {
                Ok(Ok(tcp)) => {
                    let _ = tcp.set_nodelay(true);
                    let (mut stream, server_fp) = tls::connect(&tls::connector(id)?, tcp)
                        .await
                        .with_context(|| {
                            format!(
                                "TLS handshake with {addr} (the other Mac closed the connection \
                                 straight away; on macOS that usually means its firewall is \
                                 blocking mc-agent)"
                            )
                        })?;
                    write_message(
                        &mut stream,
                        &Message::Hello {
                            protocol_version: PROTOCOL_VERSION,
                            machine: me.clone(),
                        },
                    )
                    .await?;
                    let server = match read_message(&mut stream).await? {
                        Some(Message::Hello {
                            protocol_version,
                            machine,
                        }) => {
                            if protocol_version != PROTOCOL_VERSION {
                                bail!("agent speaks protocol {protocol_version}, this mc speaks {PROTOCOL_VERSION}; update both Macs");
                            }
                            machine
                        }
                        Some(Message::Error { message, .. }) => bail!("agent refused: {message}"),
                        other => bail!("unexpected reply from agent: {other:?}"),
                    };
                    return Ok(Self {
                        stream,
                        addr,
                        server_fp,
                        server,
                    });
                }
                Ok(Err(e)) => last = Some(anyhow!("{addr}: {e}")),
                Err(_) => last = Some(anyhow!("{addr}: timed out")),
            }
        }
        let err = last.unwrap_or_else(|| anyhow!("no addresses to try"));
        if cfg!(target_os = "macos") {
            return Err(err.context(
                "couldn't connect. If `nc -vz <address> 7420` works but mc doesn't, macOS is \
                 blocking this app from the local network: turn on your terminal app (Terminal, \
                 iTerm, Cursor...) in System Settings > Privacy & Security > Local Network, \
                 then open a new terminal window",
            ));
        }
        Err(err)
    }
}

/// Connect, pinning link-local (169.254.x) traffic to the interface that owns
/// a link-local address (the Thunderbolt Bridge). macOS also adds a
/// 169.254/16 route on Wi-Fi, and without pinning it may send our traffic
/// there, which is many times slower.
pub async fn connect_tcp(addr: SocketAddr) -> std::io::Result<TcpStream> {
    #[cfg(target_os = "macos")]
    if let std::net::IpAddr::V4(v4) = addr.ip() {
        if v4.is_link_local() {
            if let Some(index) = link_local_interface() {
                let sock = tokio::net::TcpSocket::new_v4()?;
                use std::os::fd::AsRawFd;
                let idx = index as libc::c_int;
                // SAFETY: plain setsockopt on a socket we own.
                let rc = unsafe {
                    libc::setsockopt(
                        sock.as_raw_fd(),
                        libc::IPPROTO_IP,
                        libc::IP_BOUND_IF,
                        &idx as *const _ as *const libc::c_void,
                        std::mem::size_of::<libc::c_int>() as libc::socklen_t,
                    )
                };
                if rc == 0 {
                    if let Ok(s) = sock.connect(addr).await {
                        return Ok(s);
                    }
                }
            }
        }
    }
    TcpStream::connect(addr).await
}

/// Index of the interface holding a 169.254.x.x address, preferring a bridge.
#[cfg(target_os = "macos")]
pub fn link_local_interface() -> Option<u32> {
    let mut found: Vec<(String, u32)> = Vec::new();
    // SAFETY: standard getifaddrs walk; freed below.
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 {
            return None;
        }
        let mut cur = ifap;
        while !cur.is_null() {
            let ifa = &*cur;
            if !ifa.ifa_addr.is_null() && (*ifa.ifa_addr).sa_family as i32 == libc::AF_INET {
                let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                let ip = std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                if ip.is_link_local() {
                    let name = std::ffi::CStr::from_ptr(ifa.ifa_name)
                        .to_string_lossy()
                        .into_owned();
                    let index = libc::if_nametoindex(ifa.ifa_name);
                    if index != 0 {
                        found.push((name, index));
                    }
                }
            }
            cur = ifa.ifa_next;
        }
        libc::freeifaddrs(ifap);
    }
    found.sort_by_key(|(name, _)| !name.starts_with("bridge"));
    found.first().map(|f| f.1)
}
