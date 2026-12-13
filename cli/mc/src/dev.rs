//! `mc dev`: run a project's dev server (or any long job) on another Mac.
//!
//! 1. Sync the project to the worker (only changed files travel).
//! 2. Start the command there, in the same sub-folder you ran `mc dev` from.
//! 3. Keep syncing as you save.
//! 4. Forward ports so `localhost:3000` on this Mac reaches the worker.

use crate::{open_paired, Worker};
use anyhow::{anyhow, bail, Context, Result};
use clap::Args;
use mc_protocol::{Message, RunRequest, Stream};
use mc_sync::{chunks, entry_for, scan, Filter};
use mc_transport::session::Session;
use mc_transport::{read_message, write_message};
use notify_debouncer_mini::{new_debouncer, notify::RecursiveMode};
use std::collections::HashMap;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

#[derive(Args)]
pub struct DevArgs {
    /// Which paired Mac to use. Optional if only one is paired.
    #[arg(long)]
    pub(crate) on: Option<String>,
    /// Port to forward, as PORT or LOCAL:REMOTE. Repeatable.
    #[arg(short, long = "port", value_name = "PORT")]
    pub(crate) ports: Vec<String>,
    /// Project root to sync (default: the enclosing git repository).
    #[arg(long)]
    pub(crate) root: Option<PathBuf>,
    /// Sync once and run, without watching for changes.
    #[arg(long)]
    pub(crate) no_watch: bool,
    /// Environment variables for the job, as KEY=VALUE.
    #[arg(long = "env", value_name = "KEY=VALUE")]
    pub(crate) env: Vec<String>,
    /// The command to run, e.g. `pnpm dev`.
    #[arg(trailing_var_arg = true, required = true, allow_hyphen_values = true)]
    pub(crate) command: Vec<String>,
}

pub async fn dev(home: &Path, args: DevArgs) -> Result<i32> {
    let here = std::env::current_dir()?.canonicalize()?;
    let root = match &args.root {
        Some(r) => r
            .canonicalize()
            .with_context(|| format!("opening {}", r.display()))?,
        None => find_root(&here),
    };
    let ports = args
        .ports
        .iter()
        .map(|p| parse_port(p))
        .collect::<Result<Vec<_>>>()?;
    let env = args
        .env
        .iter()
        .map(|kv| {
            kv.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .ok_or_else(|| anyhow!("--env needs KEY=VALUE, got {kv}"))
        })
        .collect::<Result<Vec<_>>>()?;

    let Worker {
        session,
        target,
        id,
        me,
    } = open_paired(home, args.on.clone()).await?;
    let worker_name = session.server.name.clone();
    let worker_desc = session.server.describe();
    // An Intel worker can't link Apple-silicon-only frameworks: say so up
    // front instead of after a long build.
    let cmdline = args.command.join(" ");
    if session.server.arch == mc_protocol::Arch::X86_64
        && (cmdline.contains("xcodebuild")
            || cmdline.contains("swift test")
            || cmdline.contains("swift build"))
        && !cmdline.contains("iOS Simulator")
    {
        let blockers = arm64_only_frameworks(&root);
        if !blockers.is_empty() {
            eprintln!(
                "mc: warning: {worker_name} is an Intel Mac, and these frameworks have no Intel (x86_64) macOS build, so a Mac build there will fail to link:"
            );
            for b in &blockers {
                eprintln!("mc:   {b}");
            }
            eprintln!(
                "mc: iOS Simulator tests and Swift packages without them can still run there."
            );
        }
    }
    let (addr, server_fp) = (session.addr, session.server_fp.clone());
    let filter = Filter::new(&root)?;
    let workspace = workspace_name(&root);
    let rel_cwd = if here.starts_with(filter.root()) {
        filter.rel(&here)
    } else {
        None
    };

    // One task writes, one task reads, so neither side can lose a frame.
    let (mut rd, mut wr) = tokio::io::split(session.stream);
    let (out, mut out_rx) = mpsc::channel::<Message>(256);
    tokio::spawn(async move {
        while let Some(m) = out_rx.recv().await {
            if write_message(&mut wr, &m).await.is_err() {
                break;
            }
        }
    });
    let (in_tx, mut inbox) = mpsc::channel::<Result<Option<Message>>>(256);
    tokio::spawn(async move {
        loop {
            let m = read_message(&mut rd).await;
            let end = !matches!(m, Ok(Some(_)));
            if in_tx.send(m).await.is_err() || end {
                break;
            }
        }
    });

    // 1. Sync, then check the worker holds exactly what we scanned. Files
    // edited while we were sending show up as mismatches; sync again until
    // the worker matches, so a run never starts on a stale or mixed tree.
    let started = Instant::now();
    eprintln!("mc: syncing {} to {worker_name}...", root.display());
    let filter = Arc::new(std::sync::Mutex::new(filter));
    let cache = mc_security::default_home()
        .join("cache")
        .join(format!("{workspace}.json"));
    let mut round = 0;
    let (files, snapshot) = loop {
        round += 1;
        let r = sync_round(&filter, &cache, &out, &mut inbox, &workspace, &worker_name).await?;
        if r.mismatched.is_empty() {
            eprintln!(
                "mc: {} files ({}) in sync; sent {} changed ({}), removed {}, in {:.1}s",
                r.files.len(),
                human(r.files.iter().map(|f| f.size).sum()),
                r.written,
                human(r.sent_bytes),
                r.deleted,
                started.elapsed().as_secs_f64()
            );
            break (r.files, r.snapshot);
        }
        if round >= 5 {
            bail!(
                "{} files kept changing while syncing (e.g. {}); not running on a half-updated copy. Try again once they settle, or add them to .mcignore",
                r.mismatched.len(),
                r.mismatched[0]
            );
        }
        eprintln!(
            "mc: {} files changed while syncing; syncing again so the worker has the latest",
            r.mismatched.len()
        );
    };
    eprintln!(
        "mc: {worker_name} ({worker_desc}) has exactly this Mac's files: snapshot {}{}",
        &snapshot[..12.min(snapshot.len())],
        git_label(filter.lock().unwrap().root())
    );
    let synced: HashMap<String, String> = files
        .iter()
        .map(|f| (f.path.clone(), f.hash.clone()))
        .collect();

    // 2. Keep syncing.
    let _watcher = if args.no_watch {
        None
    } else {
        Some(watch(
            filter.clone(),
            out.clone(),
            workspace.clone(),
            cache.clone(),
            synced,
        )?)
    };

    // 3. Forward ports.
    for (local, remote) in ports {
        // Something still serving the port here (often a dev server on
        // IPv6 `::`) would quietly answer `localhost` instead of the worker.
        if let Some(who) = local_listener(local).await {
            bail!(
                "port {local} is still served on this Mac{who}; stop it first or use --port {}:{remote}",
                local + 1
            );
        }
        let mut listeners = vec![tokio::net::TcpListener::bind(("127.0.0.1", local))
            .await
            .with_context(|| format!("port {local} is already in use on this Mac; stop the local dev server or use --port {}:{remote}", local + 1))?];
        // Browsers try ::1 first for `localhost`.
        if let Ok(l) = tokio::net::TcpListener::bind(("::1", local)).await {
            listeners.push(l);
        }
        eprintln!("mc: http://localhost:{local} -> {worker_name}:{remote}");
        for listener in listeners {
            let (id, me, fp) = (id.clone_identity(), me.clone(), server_fp.clone());
            tokio::spawn(async move {
                while let Ok((sock, _)) = listener.accept().await {
                    let (id, me, fp) = (id.clone_identity(), me.clone(), fp.clone());
                    tokio::spawn(async move {
                        if let Err(e) = tunnel(sock, &id, &me, addr, &fp, remote).await {
                            eprintln!("mc: port {local}: {e:#}");
                        }
                    });
                }
            });
        }
    }

    // 4. Run.
    let job_id = uuid::Uuid::new_v4();
    let (program, rest) = args.command.split_first().context("no command given")?;
    out.send(Message::Run(RunRequest {
        job_id,
        workspace: Some(workspace.clone()),
        program: program.clone(),
        args: rest.to_vec(),
        cwd: rel_cwd,
        env,
    }))
    .await?;

    let mut cancelled = false;
    let (mut stdout, mut stderr) = (std::io::stdout(), std::io::stderr());
    // Quit/kill (SIGTERM) or a closed terminal (SIGHUP): stop the job on the
    // worker cleanly. For a move this is an error, so the caller restarts
    // the job on this Mac instead of leaving it running nowhere.
    let moving = std::env::var_os("MC_MOVE").is_some();
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut hup = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())?;
    loop {
        tokio::select! {
            _ = term.recv() => {
                let _ = out.send(Message::Cancel { job_id }).await;
                tokio::time::sleep(Duration::from_millis(300)).await;
                if moving { bail!("mc was asked to quit (SIGTERM)"); }
                return Ok(143);
            }
            _ = hup.recv() => {
                let _ = out.send(Message::Cancel { job_id }).await;
                tokio::time::sleep(Duration::from_millis(300)).await;
                if moving { bail!("mc's terminal closed (SIGHUP)"); }
                return Ok(129);
            }
            m = inbox.recv() => match m {
                Some(Ok(Some(Message::Output { stream, data, .. }))) => match stream {
                    Stream::Stdout => { stdout.write_all(data.as_bytes())?; stdout.flush()?; }
                    Stream::Stderr => { stderr.write_all(data.as_bytes())?; stderr.flush()?; }
                },
                Some(Ok(Some(Message::Exit { code, .. }))) => {
                    if args.no_watch {
                        eprintln!(
                            "mc: ran on {worker_name} ({worker_desc}), snapshot {}, exit {}",
                            &snapshot[..12.min(snapshot.len())],
                            code.map(|c| c.to_string()).unwrap_or_else(|| "signal".into())
                        );
                        report_changes_since(&filter, &cache, &snapshot).await;
                    }
                    return Ok(if cancelled { 130 } else { code.unwrap_or(1) });
                }
                Some(Ok(Some(Message::Error { message, .. }))) => eprintln!("mc: {message}"),
                Some(Ok(Some(_))) => {}
                Some(Ok(None)) | None => bail!("connection to {target} closed"),
                Some(Err(e)) => return Err(e),
            },
            _ = tokio::signal::ctrl_c() => {
                if cancelled { return Ok(130); }
                cancelled = true;
                eprintln!("\nmc: stopping on {worker_name} (Ctrl-C again to leave it running)");
                out.send(Message::Cancel { job_id }).await?;
            }
        }
    }
}

/// Wait for the next message, surfacing agent errors.
async fn expect(inbox: &mut mpsc::Receiver<Result<Option<Message>>>) -> Result<Message> {
    match inbox.recv().await {
        Some(Ok(Some(Message::Error { message, .. }))) => bail!("{message}"),
        Some(Ok(Some(m))) => Ok(m),
        Some(Err(e)) => Err(e),
        _ => bail!("connection closed"),
    }
}

/// Send one file in chunks. Returns bytes sent.
async fn put_file(
    out: &mpsc::Sender<Message>,
    workspace: &str,
    rel: &str,
    abs: &Path,
) -> Result<u64> {
    let abs2 = abs.to_path_buf();
    let meta = std::fs::metadata(abs)?;
    let mode = {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            meta.permissions().mode() & 0o777
        }
        #[cfg(not(unix))]
        {
            0o644
        }
    };
    let parts = tokio::task::spawn_blocking(move || chunks(&abs2)).await??;
    for (data, append, last) in parts {
        out.send(Message::FilePut {
            workspace: workspace.into(),
            path: rel.into(),
            mode,
            data,
            append,
            last,
        })
        .await?;
    }
    Ok(meta.len())
}

/// Watch the project and stream changes to the worker.
fn watch(
    filter: Arc<std::sync::Mutex<Filter>>,
    out: mpsc::Sender<Message>,
    workspace: String,
    cache: PathBuf,
    mut synced: HashMap<String, String>,
) -> Result<notify_debouncer_mini::Debouncer<notify_debouncer_mini::notify::RecommendedWatcher>> {
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<PathBuf>>();
    let mut debouncer = new_debouncer(
        Duration::from_millis(150),
        move |res: notify_debouncer_mini::DebounceEventResult| match res {
            Ok(notify_debouncer_mini::DebouncedEventBatch::Events(events)) => {
                let _ = tx.send(events.into_iter().map(|e| e.path).collect());
            }
            // Too many events (e.g. a big build or branch switch): rescan.
            Ok(_) => {
                let _ = tx.send(Vec::new());
            }
            Err(e) => eprintln!("mc: file watching error: {e}"),
        },
    )?;
    let root = filter.lock().unwrap().root().to_path_buf();
    debouncer.watcher().watch(&root, RecursiveMode::Recursive)?;
    tokio::spawn(async move {
        while let Some(mut paths) = rx.recv().await {
            if paths.is_empty() {
                match resync(&filter, &out, &workspace, &cache, &mut synced).await {
                    Ok((sent, deleted)) => eprintln!(
                        "mc: lots changed at once; rescanned and synced {sent} changed, removed {deleted}"
                    ),
                    Err(e) => eprintln!("mc: resync failed: {e:#}"),
                }
                continue;
            }
            paths.sort();
            paths.dedup();
            if paths.iter().any(|p| {
                p.file_name()
                    .is_some_and(|n| n == ".gitignore" || n == mc_sync::MC_IGNORE)
            }) {
                let _ = filter.lock().unwrap().reload();
            }
            let mut changed = 0;
            for p in paths {
                let (rel, wanted, is_dir) = {
                    let f = filter.lock().unwrap();
                    let is_dir = p.is_dir();
                    (f.rel(&p), f.wanted(&p, is_dir), is_dir)
                };
                let (Some(rel), true) = (rel, wanted) else {
                    continue;
                };
                if rel.is_empty() {
                    continue;
                }
                let res = if is_dir {
                    // A folder appeared (e.g. moved in): send everything in it.
                    let f = filter.clone();
                    let entries = tokio::task::spawn_blocking(move || {
                        let f = f.lock().unwrap();
                        let mut v = Vec::new();
                        for e in scan(&f).unwrap_or_default() {
                            if e.path.starts_with(&format!("{rel}/")) {
                                v.push(e.path);
                            }
                        }
                        v
                    })
                    .await
                    .unwrap_or_default();
                    let root = filter.lock().unwrap().root().to_path_buf();
                    let mut r = Ok(0);
                    for rel in entries {
                        r = put_file(&out, &workspace, &rel, &root.join(&rel)).await;
                        if r.is_err() {
                            break;
                        }
                    }
                    r
                } else if p.is_file() {
                    let exists = entry_for(&filter.lock().unwrap(), &p)
                        .ok()
                        .flatten()
                        .is_some();
                    if exists {
                        put_file(&out, &workspace, &rel, &p).await
                    } else {
                        Ok(0)
                    }
                } else {
                    out.send(Message::FileDelete {
                        workspace: workspace.clone(),
                        path: rel,
                    })
                    .await
                    .map(|_| 0)
                    .map_err(Into::into)
                };
                if res.is_ok() {
                    changed += 1;
                }
            }
            if changed > 0 {
                eprintln!(
                    "mc: synced {changed} change{}",
                    if changed == 1 { "" } else { "s" }
                );
            }
        }
    });
    Ok(debouncer)
}

struct Round {
    files: Vec<mc_protocol::FileEntry>,
    snapshot: String,
    written: u64,
    deleted: u64,
    sent_bytes: u64,
    mismatched: Vec<String>,
}

/// One scan, manifest, upload and commit.
async fn sync_round(
    filter: &Arc<std::sync::Mutex<Filter>>,
    cache: &Path,
    out: &mpsc::Sender<Message>,
    inbox: &mut mpsc::Receiver<Result<Option<Message>>>,
    workspace: &str,
    worker_name: &str,
) -> Result<Round> {
    let (f2, cache2) = (filter.clone(), cache.to_path_buf());
    let files = tokio::task::spawn_blocking(move || {
        let mut last = Instant::now();
        mc_sync::scan_progress(&f2.lock().unwrap(), Some(&cache2), &mut |n, b| {
            if last.elapsed() >= Duration::from_secs(2) {
                last = Instant::now();
                eprintln!("mc: scanning... {n} files ({})", human(b));
            }
        })
    })
    .await??;
    let sizes: HashMap<String, u64> = files.iter().map(|f| (f.path.clone(), f.size)).collect();
    out.send(Message::SyncManifest {
        workspace: workspace.into(),
        files: files.clone(),
    })
    .await?;
    let need = match expect(inbox).await? {
        Message::SyncNeed { paths } => paths,
        other => bail!("unexpected reply to sync: {other:?}"),
    };
    let need_bytes: u64 = need.iter().filter_map(|p| sizes.get(p)).sum();
    if !need.is_empty() {
        eprintln!(
            "mc: sending {} changed files ({}) to {worker_name}",
            need.len(),
            human(need_bytes)
        );
    }
    if need_bytes > 1 << 30 {
        eprintln!(
            "mc: biggest folders being sent (add any the dev server doesn't need to .mcignore):"
        );
        for (dir, size) in biggest_dirs(&need, &sizes, 8) {
            eprintln!("mc:   {:>9}  {dir}", human(size));
        }
    }
    let mut sent_bytes = 0u64;
    let send_started = Instant::now();
    let mut last = Instant::now();
    for rel in &need {
        let abs = filter.lock().unwrap().root().join(rel);
        match put_file(out, workspace, rel, &abs).await {
            Ok(n) => sent_bytes += n,
            // Deleted since the scan: the check below catches it.
            Err(_) if !abs.exists() => {}
            Err(e) => return Err(e),
        }
        if last.elapsed() >= Duration::from_secs(2) {
            last = Instant::now();
            let rate = sent_bytes as f64 / send_started.elapsed().as_secs_f64().max(0.1);
            let left = need_bytes.saturating_sub(sent_bytes) as f64 / rate.max(1.0);
            eprintln!(
                "mc: sent {} of {} ({}%), {}/s, about {}s left",
                human(sent_bytes),
                human(need_bytes),
                sent_bytes * 100 / need_bytes.max(1),
                human(rate as u64),
                left.round()
            );
        }
    }
    out.send(Message::SyncCommit {
        workspace: workspace.into(),
    })
    .await?;
    let (written, deleted, snapshot, mut mismatched) = match expect(inbox).await? {
        Message::SyncDone {
            written,
            deleted,
            snapshot,
            mismatched,
        } => (written, deleted, snapshot, mismatched),
        other => bail!("unexpected reply to sync: {other:?}"),
    };
    // An older agent doesn't verify: fall back to our own snapshot id.
    let snapshot = if snapshot.is_empty() {
        mc_sync::snapshot_id(&files)
    } else {
        snapshot
    };
    // Anything edited after the scan also counts, even if it was never sent.
    let (f3, cache3) = (filter.clone(), cache.to_path_buf());
    let now = tokio::task::spawn_blocking(move || {
        mc_sync::scan_cached(&f3.lock().unwrap(), Some(&cache3))
    })
    .await??;
    if mc_sync::snapshot_id(&now) != mc_sync::snapshot_id(&files) {
        mismatched.extend(changed_paths(&files, &now));
    }
    mismatched.sort();
    mismatched.dedup();
    Ok(Round {
        files,
        snapshot,
        written,
        deleted,
        sent_bytes,
        mismatched,
    })
}

/// Paths that differ between two scans.
fn changed_paths(a: &[mc_protocol::FileEntry], b: &[mc_protocol::FileEntry]) -> Vec<String> {
    let am: HashMap<&str, &str> = a
        .iter()
        .map(|f| (f.path.as_str(), f.hash.as_str()))
        .collect();
    let bm: HashMap<&str, &str> = b
        .iter()
        .map(|f| (f.path.as_str(), f.hash.as_str()))
        .collect();
    let mut v: Vec<String> = am
        .iter()
        .filter(|(p, h)| bm.get(*p) != Some(*h))
        .map(|(p, _)| p.to_string())
        .collect();
    v.extend(
        bm.keys()
            .filter(|p| !am.contains_key(*p))
            .map(|p| p.to_string()),
    );
    v
}

/// " (git 1a2b3c4 + 3 uncommitted changes)", or "" outside git.
fn git_label(root: &Path) -> String {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let Some(head) = git(&["rev-parse", "--short", "HEAD"]) else {
        return String::new();
    };
    let dirty = git(&["status", "--porcelain"])
        .map(|s| s.lines().count())
        .unwrap_or(0);
    if dirty == 0 {
        format!(" (git {head}, clean)")
    } else {
        format!(" (git {head} + {dirty} uncommitted changes)")
    }
}

/// After a finished run, say if the project changed while it ran.
async fn report_changes_since(
    filter: &Arc<std::sync::Mutex<Filter>>,
    cache: &Path,
    snapshot: &str,
) {
    let (f, c) = (filter.clone(), cache.to_path_buf());
    let Ok(Ok(now)) =
        tokio::task::spawn_blocking(move || mc_sync::scan_cached(&f.lock().unwrap(), Some(&c)))
            .await
    else {
        return;
    };
    let id = mc_sync::snapshot_id(&now);
    if id != snapshot {
        eprintln!(
            "mc: note: files changed while this ran. These results are for snapshot {}, not the latest (now {}). Run again to test the current files.",
            &snapshot[..12.min(snapshot.len())],
            &id[..12]
        );
    }
}

/// Rescan the whole project and send what differs from the last scan.
async fn resync(
    filter: &Arc<std::sync::Mutex<Filter>>,
    out: &mpsc::Sender<Message>,
    workspace: &str,
    cache: &Path,
    synced: &mut HashMap<String, String>,
) -> Result<(usize, usize)> {
    let (f, c) = (filter.clone(), cache.to_path_buf());
    let files = tokio::task::spawn_blocking(move || {
        let f = f.lock().unwrap();
        mc_sync::scan_cached(&f, Some(&c))
    })
    .await??;
    let root = filter.lock().unwrap().root().to_path_buf();
    let now: HashMap<String, String> = files.into_iter().map(|e| (e.path, e.hash)).collect();
    let mut sent = 0;
    for (rel, hash) in &now {
        if synced.get(rel) != Some(hash) {
            put_file(out, workspace, rel, &root.join(rel)).await?;
            sent += 1;
        }
    }
    let gone: Vec<String> = synced
        .keys()
        .filter(|k| !now.contains_key(*k))
        .cloned()
        .collect();
    for rel in &gone {
        out.send(Message::FileDelete {
            workspace: workspace.into(),
            path: rel.clone(),
        })
        .await?;
    }
    *synced = now;
    Ok((sent, gone.len()))
}

/// Carry one local TCP connection to `remote_port` on the worker.
async fn tunnel(
    mut sock: tokio::net::TcpStream,
    id: &mc_security::Identity,
    me: &mc_protocol::MachineInfo,
    addr: SocketAddr,
    expected_fp: &str,
    remote_port: u16,
) -> Result<()> {
    let _ = sock.set_nodelay(true);
    let mut s = Session::open(id, me, &[addr]).await?;
    if s.server_fp != expected_fp {
        bail!("worker identity changed; refusing to forward");
    }
    write_message(&mut s.stream, &Message::Forward { port: remote_port }).await?;
    match read_message(&mut s.stream).await? {
        Some(Message::ForwardReady) => {}
        Some(Message::Error { message, .. }) => bail!("{message}"),
        other => bail!("unexpected reply: {other:?}"),
    }
    let _ = tokio::io::copy_bidirectional(&mut sock, &mut s.stream).await;
    Ok(())
}

fn parse_port(p: &str) -> Result<(u16, u16)> {
    let parse = |x: &str| {
        x.parse::<u16>()
            .map_err(|_| anyhow!("bad port {p:?}; use PORT or LOCAL:REMOTE"))
    };
    Ok(match p.split_once(':') {
        Some((l, r)) => (parse(l)?, parse(r)?),
        None => (parse(p)?, parse(p)?),
    })
}

/// The enclosing git repository, or the current folder.
pub(crate) fn find_root(here: &Path) -> PathBuf {
    here.ancestors()
        .find(|d| d.join(".git").exists())
        .unwrap_or(here)
        .to_path_buf()
}

/// Stable, safe folder name for this project on the worker.
fn workspace_name(root: &Path) -> String {
    let base: String = root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("project")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(60)
        .collect();
    let h = mc_security::fingerprint(root.to_string_lossy().as_bytes());
    format!("{}-{}", base.trim_start_matches(['.', '_', '-']), &h[..8])
}

fn human(b: u64) -> String {
    match b {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.0} KB", b as f64 / 1024.0),
        b => format!("{b} B"),
    }
}

/// If anything on this Mac answers on `port`, describe it (" by node, pid 123").
async fn local_listener(port: u16) -> Option<String> {
    let mut answered = false;
    for host in ["127.0.0.1", "::1"] {
        if let Ok(Ok(_)) = tokio::time::timeout(
            Duration::from_millis(300),
            tokio::net::TcpStream::connect((host, port)),
        )
        .await
        {
            answered = true;
        }
    }
    if !answered {
        return None;
    }
    let who = std::process::Command::new("lsof")
        .args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-Fpc"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .and_then(|out| {
            let pid = out.lines().find_map(|l| l.strip_prefix('p'))?.to_string();
            let cmd = out.lines().find_map(|l| l.strip_prefix('c')).unwrap_or("?");
            Some(format!(" by {cmd} (pid {pid})"))
        });
    Some(who.unwrap_or_default())
}

/// `.xcframework`s under `root` whose macOS slice lacks x86_64.
pub(crate) fn arm64_only_frameworks(root: &Path) -> Vec<String> {
    frameworks_without_x86(root, false)
}

/// `.xcframework`s under `root` with no x86_64 slice for the macOS (or,
/// with `simulator`, the iOS Simulator) platform.
pub(crate) fn frameworks_without_x86(root: &Path, simulator: bool) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, depth: u32, sim: bool, out: &mut Vec<String>) {
        if depth > 8 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if mc_sync::ALWAYS_SKIP.contains(&name.as_str()) || name == ".mc-build" {
                continue;
            }
            if name.ends_with(".xcframework") {
                if let Ok(plist) = std::fs::read_to_string(p.join("Info.plist")) {
                    if lacks_x86(&plist, sim) {
                        out.push(p.strip_prefix(root).unwrap_or(&p).display().to_string());
                    }
                }
                continue;
            }
            walk(&p, root, depth + 1, sim, out);
        }
    }
    let mut out = Vec::new();
    walk(root, root, 0, simulator, &mut out);
    out.sort();
    out
}

/// True if the XML Info.plist of an xcframework has macOS libraries and
/// none of them include x86_64 (Mac Catalyst slices don't count).
#[cfg(test)]
fn macos_lacks_x86(plist: &str) -> bool {
    lacks_x86(plist, false)
}

fn lacks_x86(plist: &str, simulator: bool) -> bool {
    let mut has_platform = false;
    for lib in plist.split("<dict>").skip(1) {
        let matches = if simulator {
            lib.contains("<string>ios</string>") && lib.contains("<string>simulator</string>")
        } else {
            lib.contains("<string>macos</string>") && !lib.contains("SupportedPlatformVariant")
        };
        if matches {
            has_platform = true;
            if lib.contains("<string>x86_64</string>") {
                return false;
            }
        }
    }
    has_platform
}

/// Folders (two levels deep) holding the most bytes among `paths`.
fn biggest_dirs(
    paths: &[String],
    sizes: &std::collections::HashMap<String, u64>,
    n: usize,
) -> Vec<(String, u64)> {
    let mut by: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    for p in paths {
        let parts: Vec<&str> = p.split('/').collect();
        let key = if parts.len() <= 1 {
            "(top level files)".to_string()
        } else {
            parts[..parts.len().saturating_sub(1).min(2)].join("/") + "/"
        };
        *by.entry(key).or_default() += sizes.get(p).copied().unwrap_or(0);
    }
    let mut v: Vec<_> = by.into_iter().collect();
    v.sort_by_key(|e| std::cmp::Reverse(e.1));
    v.truncate(n);
    v
}

#[cfg(test)]
mod tests {
    #[test]
    fn spots_arm64_only_mac_frameworks() {
        let arm = "<plist><dict><key>AvailableLibraries</key><array><dict><key>SupportedArchitectures</key><array><string>arm64</string></array><key>SupportedPlatform</key><string>macos</string></dict><dict><key>SupportedArchitectures</key><array><string>arm64</string></array><key>SupportedPlatform</key><string>ios</string></dict></array></dict></plist>";
        let fat = arm.replacen(
            "<string>arm64</string>",
            "<string>arm64</string><string>x86_64</string>",
            1,
        );
        let ios_only = arm.replace("<string>macos</string>", "<string>ios</string>");
        assert!(super::macos_lacks_x86(arm));
        assert!(!super::macos_lacks_x86(&fat));
        assert!(!super::macos_lacks_x86(&ios_only));
        let sim = arm.replace(
            "<string>macos</string>",
            "<string>ios</string><key>SupportedPlatformVariant</key><string>simulator</string>",
        );
        assert!(super::lacks_x86(&sim, true));
    }

    #[test]
    fn biggest_dirs_groups_two_levels() {
        let paths: Vec<String> = [
            "apps/web/a.mov",
            "apps/web/b.ts",
            "packages/ui/x/y.ts",
            "README.md",
        ]
        .map(String::from)
        .into();
        let sizes = paths.iter().cloned().zip([100, 1, 50, 2]).collect();
        let v = super::biggest_dirs(&paths, &sizes, 8);
        assert_eq!(v[0], ("apps/web/".to_string(), 101));
        assert_eq!(v[1], ("packages/ui/".to_string(), 50));
        assert_eq!(v[2], ("(top level files)".to_string(), 2));
    }

    use super::*;

    #[test]
    fn ports_parse() {
        assert_eq!(parse_port("3000").unwrap(), (3000, 3000));
        assert_eq!(parse_port("3001:3000").unwrap(), (3001, 3000));
        assert!(parse_port("x").is_err());
    }

    #[test]
    fn workspace_names_are_safe_and_stable() {
        let n = workspace_name(Path::new("/Users/m/2026 Projects/Business_In_A_Box"));
        assert!(n.starts_with("Business_In_A_Box-"));
        assert!(mc_sync::safe_name(&n).is_ok());
        assert_eq!(
            n,
            workspace_name(Path::new("/Users/m/2026 Projects/Business_In_A_Box"))
        );
    }
}
