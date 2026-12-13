//! The worker agent: accepts connections from paired Macs and runs jobs.

use anyhow::{bail, Result};
use mc_protocol::{MachineInfo, Message, RunRequest, Stream, PROTOCOL_VERSION};
use mc_security::{Identity, PairingCode, Peer, TrustStore};
use mc_sync::Workspace;
use mc_transport::{read_message, tls, write_message};
use std::collections::HashMap;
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
    /// Where synced projects live on this Mac.
    pub workspaces: PathBuf,
    jobs: Jobs,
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
        let workspaces = dirs_home()
            .unwrap_or_else(|| home.clone())
            .join("MacCluster")
            .join("workspaces");
        Ok(Self {
            identity,
            machine,
            home,
            workspaces,
            jobs: Jobs::default(),
            trust: Mutex::new(trust),
            pairing: Mutex::new(pairing),
            on_code,
        })
    }

    /// Use a different folder for synced workspaces.
    pub fn with_workspaces(mut self, dir: PathBuf) -> Self {
        self.workspaces = dir;
        self
    }

    /// The current pairing code (for tests and status output).
    pub fn pairing_code(&self) -> String {
        self.pairing.lock().unwrap().code().to_string()
    }

    pub async fn serve(self: Arc<Self>, listener: TcpListener) -> Result<()> {
        let acceptor = tls::acceptor(&self.identity)?;
        // Let a dashboard on this Mac show what it's hosting, without
        // having to pair with itself.
        let (jobs, file) = (self.jobs.clone(), self.home.join(HOSTING_FILE));
        tokio::spawn(async move {
            loop {
                let j = jobs.clone();
                if let Ok(snapshot) = tokio::task::spawn_blocking(move || j.snapshot()).await {
                    let _ = write_hosting(&file, snapshot);
                }
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
        });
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
        // `mc` checks the worker is reachable by opening a TCP connection and
        // closing it before any TLS. That's not an error: say nothing.
        let mut first = [0u8; 1];
        if matches!(tcp.peek(&mut first).await, Ok(0)) {
            tracing::debug!("reachability check (closed before TLS)");
            return Ok(());
        }
        let (mut stream, client_fp) = tls::accept(acceptor, tcp).await.map_err(|e| {
            e.context(
                "TLS handshake failed. If this repeats as soon as a client connects, the macOS \
                 firewall is probably cutting connections to mc-agent; see docs/try-foundation.md",
            )
        })?;
        let client = match read_message(&mut stream).await? {
            Some(Message::Hello { machine, .. }) => machine,
            other => bail!("expected Hello, got {other:?}"),
        };
        write_message(
            &mut stream,
            &Message::Hello {
                protocol_version: PROTOCOL_VERSION,
                machine: self.machine.clone(),
            },
        )
        .await?;
        let Some(first) = read_message(&mut stream).await? else {
            return Ok(());
        };
        let trusted = || self.trust.lock().unwrap().is_client(&client_fp);
        let refusal = |job_id| Message::Error {
            job_id,
            message: format!(
                "{} is not paired with {}; run `mc pair {}` first",
                client.name, self.machine.name, self.machine.name
            ),
        };

        if let Message::Forward { port } = first {
            if !trusted() {
                write_message(&mut stream, &refusal(None)).await?;
                return Ok(());
            }
            return forward(stream, port).await;
        }

        // Reading a frame is not cancel-safe, so one task owns the read half
        // and hands complete messages over a channel.
        let (mut rd, mut wr) = tokio::io::split(stream);
        let (in_tx, mut inbox) = mpsc::channel::<Message>(64);
        in_tx.send(first).await?;
        tokio::spawn(async move {
            while let Ok(Some(m)) = read_message(&mut rd).await {
                if in_tx.send(m).await.is_err() {
                    break;
                }
            }
        });

        let mut sync = SyncState::new(self.workspaces.clone(), self.jobs.clone());
        while let Some(msg) = inbox.recv().await {
            if let Message::Pair { proof } = msg {
                let reply = self.pair(&client, &client_fp, &proof)?;
                write_message(&mut wr, &reply).await?;
                continue;
            }
            if !trusted() {
                let job_id = match &msg {
                    Message::Run(r) => Some(r.job_id),
                    _ => None,
                };
                write_message(&mut wr, &refusal(job_id)).await?;
                continue;
            }
            match msg {
                Message::Run(req) => {
                    tracing::info!(client = %client.name, job = %req.job_id, program = %req.program, workspace = ?req.workspace, "running job");
                    run_job(req, &client.name, &mut inbox, &mut wr, &mut sync).await?;
                }
                other => {
                    if let Some(reply) = sync.handle(other) {
                        write_message(&mut wr, &reply).await?;
                    }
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
async fn run_job<W>(
    req: RunRequest,
    client: &str,
    inbox: &mut mpsc::Receiver<Message>,
    wr: &mut W,
    sync: &mut SyncState,
) -> Result<()>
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
    let cwd = match (&req.workspace, &req.cwd) {
        (Some(ws), cwd) => {
            let root = sync.root_of(ws);
            match cwd.as_deref() {
                None | Some("") | Some(".") => Ok(root),
                Some(rel) => mc_sync::safe_join(&root, rel),
            }
        }
        (None, Some(dir)) => Ok(PathBuf::from(dir)),
        (None, None) => Ok(dirs_home().unwrap_or_else(|| PathBuf::from("/"))),
    };
    let spawned = cwd.and_then(|dir| {
        if !dir.is_dir() {
            anyhow::bail!(
                "working folder {} does not exist on this Mac",
                dir.display()
            );
        }
        cmd.current_dir(&dir);
        cmd.spawn().map_err(Into::into)
    });
    let mut child = match spawned {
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
    let _registered = sync.jobs.register(&req, client, pid);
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
                // Keep syncing edits while the job (e.g. a dev server) runs.
                Some(other) => {
                    if let Some(reply) = sync.handle(other) {
                        write_message(wr, &reply).await?;
                    }
                }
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

/// File in the agent's home with what it's running for other Macs.
pub use mc_core::HOSTING_FILE;

fn write_hosting(file: &std::path::Path, jobs: Vec<mc_protocol::JobStats>) -> Result<()> {
    let mut clients: Vec<String> = jobs.iter().map(|j| j.client.clone()).collect();
    clients.sort();
    clients.dedup();
    let h = mc_protocol::Hosting {
        updated: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        pool_in: jobs.iter().map(|j| j.memory).sum(),
        jobs,
        clients,
    };
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(&h)?)?;
    std::fs::rename(&tmp, file)?;
    Ok(())
}

/// Jobs running on this agent, for `Stats`.
#[derive(Clone, Default)]
struct Jobs(Arc<Mutex<HashMap<mc_protocol::Uuid, RunningJob>>>);

struct RunningJob {
    client: String,
    program: String,
    workspace: Option<String>,
    pgid: Option<u32>,
    started: std::time::Instant,
}

/// Removes a job from the registry when dropped.
struct Registered(Jobs, mc_protocol::Uuid);

impl Drop for Registered {
    fn drop(&mut self) {
        self.0 .0.lock().unwrap().remove(&self.1);
    }
}

impl Jobs {
    fn register(&self, req: &RunRequest, client: &str, pid: Option<u32>) -> Registered {
        let program = std::iter::once(req.program.as_str())
            .chain(req.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        self.0.lock().unwrap().insert(
            req.job_id,
            RunningJob {
                client: client.to_string(),
                program,
                workspace: req.workspace.clone(),
                pgid: pid,
                started: std::time::Instant::now(),
            },
        );
        Registered(self.clone(), req.job_id)
    }

    fn snapshot(&self) -> Vec<mc_protocol::JobStats> {
        let jobs = self.0.lock().unwrap();
        let leaders: Vec<u32> = jobs.values().filter_map(|j| j.pgid).collect();
        let groups = mc_core::job_memory(&leaders);
        let mut v: Vec<_> = jobs
            .iter()
            .map(|(id, j)| {
                let (memory, processes) = j
                    .pgid
                    .and_then(|g| groups.get(&g).copied())
                    .unwrap_or((0, 0));
                mc_protocol::JobStats {
                    job_id: *id,
                    client: j.client.clone(),
                    program: j.program.chars().take(200).collect(),
                    workspace: j.workspace.clone(),
                    memory,
                    processes,
                    running_secs: j.started.elapsed().as_secs(),
                }
            })
            .collect();
        v.sort_by_key(|j| std::cmp::Reverse(j.memory));
        v
    }
}

/// Per-connection state: the workspaces this client has opened.
struct SyncState {
    jobs: Jobs,
    dir: PathBuf,
    open: HashMap<String, Workspace>,
    written: u64,
    deleted: u64,
    /// Last manifest, checked against what was written at commit.
    manifest: Option<Vec<mc_protocol::FileEntry>>,
}

impl SyncState {
    fn new(dir: PathBuf, jobs: Jobs) -> Self {
        Self {
            jobs,
            dir,
            open: HashMap::new(),
            written: 0,
            deleted: 0,
            manifest: None,
        }
    }

    fn root_of(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn ws(&mut self, name: &str) -> Result<&mut Workspace> {
        if !self.open.contains_key(name) {
            let ws = Workspace::open(&self.dir, name)?;
            self.open.insert(name.to_string(), ws);
        }
        Ok(self.open.get_mut(name).unwrap())
    }

    /// Apply a sync message; returns a reply if one is due.
    fn handle(&mut self, msg: Message) -> Option<Message> {
        let r: Result<Option<Message>> = (|| {
            Ok(match msg {
                Message::SyncManifest { workspace, files } => {
                    let (paths, deleted) = self.ws(&workspace)?.plan(&files)?;
                    self.manifest = Some(files);
                    self.written = 0;
                    self.deleted = deleted;
                    Some(Message::SyncNeed { paths })
                }
                Message::FilePut {
                    workspace,
                    path,
                    mode,
                    data,
                    append,
                    last,
                } => {
                    if self.ws(&workspace)?.put(&path, mode, &data, append, last)? {
                        self.written += 1;
                    }
                    None
                }
                Message::FileDelete { workspace, path } => {
                    self.ws(&workspace)?.delete(&path)?;
                    None
                }
                Message::SyncCommit { workspace } => {
                    let manifest = self.manifest.take().unwrap_or_default();
                    let ws = self.ws(&workspace)?;
                    ws.commit()?;
                    let mismatched = ws.verify(&manifest);
                    Some(Message::SyncDone {
                        written: self.written,
                        deleted: self.deleted,
                        snapshot: mc_sync::snapshot_id(&manifest),
                        mismatched,
                    })
                }
                Message::Cancel { .. } => None,
                Message::Stats => Some(Message::StatsReply {
                    memory: mc_core::memory_stats(),
                    jobs: self.jobs.snapshot(),
                }),
                other => Some(Message::Error {
                    job_id: None,
                    message: format!("unexpected message: {other:?}"),
                }),
            })
        })();
        match r {
            Ok(reply) => reply,
            Err(e) => Some(Message::Error {
                job_id: None,
                message: format!("sync: {e:#}"),
            }),
        }
    }
}

impl Drop for SyncState {
    fn drop(&mut self) {
        for ws in self.open.values() {
            let _ = ws.commit();
        }
    }
}

/// Turn this connection into a raw tunnel to `localhost:port`.
async fn forward<S>(mut stream: S, port: u16) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let target = match TcpStream::connect(("127.0.0.1", port)).await {
        Ok(t) => Ok(t),
        Err(_) => TcpStream::connect(("::1", port)).await,
    };
    match target {
        Ok(mut t) => {
            let _ = t.set_nodelay(true);
            write_message(&mut stream, &Message::ForwardReady).await?;
            let _ = tokio::io::copy_bidirectional(&mut stream, &mut t).await;
            Ok(())
        }
        Err(e) => {
            let message = format!("nothing is listening on port {port} on this Mac yet ({e})");
            write_message(
                &mut stream,
                &Message::Error {
                    job_id: None,
                    message,
                },
            )
            .await?;
            Ok(())
        }
    }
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
