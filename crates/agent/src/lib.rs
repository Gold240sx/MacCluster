//! The worker agent: accepts connections from paired Macs and runs jobs.

use anyhow::{bail, Result};
use mc_protocol::{MachineInfo, Message, RunRequest, Stream, PROTOCOL_VERSION};
use mc_security::{Identity, PairingCode, Peer, TrustStore};
use mc_transport::{read_message, tls, write_message};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio::sync::mpsc;

pub struct Agent {
    pub identity: Identity,
    pub machine: MachineInfo,
    pub home: PathBuf,
    trust: Mutex<TrustStore>,
    pairing: Mutex<PairingCode>,
    /// Called with each new pairing code so it can be shown to the user.
    on_code: Box<dyn Fn(&str) + Send + Sync>,
}

impl Agent {
    pub fn new(
        identity: Identity,
        machine: MachineInfo,
        home: PathBuf,
        on_code: Box<dyn Fn(&str) + Send + Sync>,
    ) -> Result<Self> {
        let trust = TrustStore::load(&home)?;
        let pairing = PairingCode::generate();
        on_code(pairing.code());
        Ok(Self {
            identity,
            machine,
            home,
            trust: Mutex::new(trust),
            pairing: Mutex::new(pairing),
            on_code,
        })
    }

    /// The current pairing code (for tests and status output).
    pub fn pairing_code(&self) -> String {
        self.pairing.lock().unwrap().code().to_string()
    }

    pub async fn serve(self: Arc<Self>, listener: TcpListener) -> Result<()> {
        let acceptor = tls::acceptor(&self.identity)?;
        loop {
            let (tcp, peer) = listener.accept().await?;
            let me = self.clone();
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if let Err(e) = me.handle(&acceptor, tcp).await {
                    tracing::warn!(%peer, "connection ended: {e:#}");
                }
            });
        }
    }

    async fn handle(&self, acceptor: &tls::TlsAcceptor, tcp: TcpStream) -> Result<()> {
        let _ = tcp.set_nodelay(true);
        let (stream, client_fp) = tls::accept(acceptor, tcp).await.map_err(|e| {
            e.context(
                "TLS handshake failed. If this repeats as soon as a client connects, the macOS \
                 firewall is probably cutting connections to mc-agent; see docs/try-foundation.md",
            )
        })?;
        let (mut rd, mut wr) = tokio::io::split(stream);
        let client = match read_message(&mut rd).await? {
            Some(Message::Hello { machine, .. }) => machine,
            other => bail!("expected Hello, got {other:?}"),
        };
        write_message(
            &mut wr,
            &Message::Hello {
                protocol_version: PROTOCOL_VERSION,
                machine: self.machine.clone(),
            },
        )
        .await?;

        // Reading a frame is not cancel-safe, so one task owns the read half
        // and hands complete messages over a channel.
        let (in_tx, mut inbox) = mpsc::channel::<Message>(16);
        tokio::spawn(async move {
            while let Ok(Some(m)) = read_message(&mut rd).await {
                if in_tx.send(m).await.is_err() {
                    break;
                }
            }
        });

        while let Some(msg) = inbox.recv().await {
            match msg {
                Message::Pair { proof } => {
                    let reply = self.pair(&client, &client_fp, &proof)?;
                    write_message(&mut wr, &reply).await?;
                }
                Message::Run(req) => {
                    if !self.trust.lock().unwrap().is_client(&client_fp) {
                        let message = format!(
                            "{} is not paired with {}; run `mc pair {}` first",
                            client.name, self.machine.name, self.machine.name
                        );
                        write_message(
                            &mut wr,
                            &Message::Error {
                                job_id: Some(req.job_id),
                                message,
                            },
                        )
                        .await?;
                        continue;
                    }
                    tracing::info!(client = %client.name, job = %req.job_id, program = %req.program, "running job");
                    run_job(req, &mut inbox, &mut wr).await?;
                }
                other => {
                    write_message(
                        &mut wr,
                        &Message::Error {
                            job_id: None,
                            message: format!("unexpected message: {other:?}"),
                        },
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }

    fn pair(&self, client: &MachineInfo, client_fp: &str, proof: &str) -> Result<Message> {
        let mut code = self.pairing.lock().unwrap();
        match code.check(client_fp, &self.identity.fingerprint, proof) {
            Some(true) => {
                let mut trust = self.trust.lock().unwrap();
                TrustStore::upsert(
                    &mut trust.clients,
                    Peer {
                        name: client.name.clone(),
                        fingerprint: client_fp.to_string(),
                        address: None,
                    },
                );
                trust.save(&self.home)?;
                tracing::info!(client = %client.name, fp = mc_security::short(client_fp), "paired");
                *code = PairingCode::generate();
                (self.on_code)(code.code());
                Ok(Message::Paired)
            }
            Some(false) => Ok(Message::Error {
                job_id: None,
                message: "wrong pairing code".into(),
            }),
            None => {
                (self.on_code)(code.code());
                Ok(Message::Error {
                    job_id: None,
                    message: "too many wrong codes; the agent is showing a new one".into(),
                })
            }
        }
    }
}

/// Run one job, streaming its output, until it exits or the client cancels.
async fn run_job<W>(req: RunRequest, inbox: &mut mpsc::Receiver<Message>, wr: &mut W) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    let id = req.job_id;
    let mut cmd = Command::new(&req.program);
    cmd.args(&req.args)
        .envs(req.env.iter().cloned())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    match &req.cwd {
        Some(dir) => {
            cmd.current_dir(dir);
        }
        None => {
            if let Some(h) = dirs_home() {
                cmd.current_dir(h);
            }
        }
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            write_message(
                wr,
                &Message::Error {
                    job_id: Some(id),
                    message: format!("could not start {}: {e}", req.program),
                },
            )
            .await?;
            write_message(
                wr,
                &Message::Exit {
                    job_id: id,
                    code: Some(127),
                },
            )
            .await?;
            return Ok(());
        }
    };
    let pid = child.id();
    let (tx, mut rx) = mpsc::channel::<(Stream, String)>(64);
    tokio::spawn(pump(
        child.stdout.take().unwrap(),
        Stream::Stdout,
        tx.clone(),
    ));
    tokio::spawn(pump(child.stderr.take().unwrap(), Stream::Stderr, tx));

    let mut cancelled = false;
    loop {
        tokio::select! {
            chunk = rx.recv() => match chunk {
                Some((stream, data)) => write_message(wr, &Message::Output { job_id: id, stream, data }).await?,
                None => break, // both pipes closed
            },
            incoming = inbox.recv(), if !cancelled => match incoming {
                Some(Message::Cancel { .. }) | None => {
                    cancelled = true;
                    kill_group(pid);
                }
                Some(_) => {}
            },
        }
    }
    let status = child.wait().await?;
    write_message(
        wr,
        &Message::Exit {
            job_id: id,
            code: status.code(),
        },
    )
    .await?;
    Ok(())
}

/// Stop the job and everything it started (test runners spawn workers):
/// SIGTERM the process group, then SIGKILL it if it is still there after
/// a grace period.
fn kill_group(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    let pgid = pid as libc::pid_t;
    // SAFETY: plain syscall; a negative pid targets the job's own process group.
    unsafe { libc::kill(-pgid, libc::SIGTERM) };
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        // SAFETY: as above.
        unsafe { libc::kill(-pgid, libc::SIGKILL) };
    });
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Read a pipe in chunks and forward it as UTF-8, never splitting a character.
async fn pump(mut r: impl AsyncRead + Unpin, stream: Stream, tx: mpsc::Sender<(Stream, String)>) {
    let mut buf = vec![0u8; 16 * 1024];
    let mut carry: Vec<u8> = Vec::new();
    loop {
        let n = match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        carry.extend_from_slice(&buf[..n]);
        let text = take_utf8(&mut carry);
        if !text.is_empty() && tx.send((stream, text)).await.is_err() {
            return;
        }
    }
    if !carry.is_empty() {
        let _ = tx
            .send((stream, String::from_utf8_lossy(&carry).into_owned()))
            .await;
    }
}

/// Take the longest valid UTF-8 prefix, leaving an incomplete trailing
/// character in `carry`. Invalid bytes are replaced.
fn take_utf8(carry: &mut Vec<u8>) -> String {
    match std::str::from_utf8(carry) {
        Ok(s) => {
            let s = s.to_string();
            carry.clear();
            s
        }
        Err(e) if e.error_len().is_none() => {
            let tail = carry.split_off(e.valid_up_to());
            String::from_utf8(std::mem::replace(carry, tail)).unwrap()
        }
        Err(_) => {
            let s = String::from_utf8_lossy(carry).into_owned();
            carry.clear();
            s
        }
    }
}

#[cfg(test)]
mod tests {
    use super::take_utf8;

    #[test]
    fn utf8_split_across_reads_is_kept_whole() {
        let bytes = "héllo".as_bytes();
        let mut carry = bytes[..2].to_vec(); // "h" + first byte of "é"
        assert_eq!(take_utf8(&mut carry), "h");
        carry.extend_from_slice(&bytes[2..]);
        assert_eq!(take_utf8(&mut carry), "éllo");
        assert!(carry.is_empty());
    }
}
