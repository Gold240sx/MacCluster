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
            match tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(addr)).await {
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
