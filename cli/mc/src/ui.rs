//! `mc ui`: a live dashboard in the browser showing how much of this Mac's
//! memory load the worker is carrying.

use crate::open_paired;
use anyhow::{bail, Result};
use clap::Args;
use mc_protocol::{JobStats, MemoryStats, Message};
use mc_transport::session::Session;
use mc_transport::{read_message, write_message};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PAGE: &str = include_str!("ui.html");

#[derive(Args)]
pub struct UiArgs {
    /// Which paired Mac to show. Optional if only one is paired.
    #[arg(long)]
    on: Option<String>,
    /// Local port for the dashboard.
    #[arg(long, default_value_t = 7421)]
    port: u16,
    /// Don't open the browser.
    #[arg(long)]
    no_open: bool,
}

#[derive(Serialize, Default, Clone)]
struct Snapshot {
    local_name: String,
    local: MemoryStats,
    /// What's using this Mac's memory, grouped and classified.
    units: Vec<crate::procs::Unit>,
    /// SSD wear from swapping on this Mac.
    wear: crate::wear::Wear,
    /// Processes mc guard has paused.
    paused: Vec<crate::procs::Paused>,
    /// Result of the last "Move to worker" request.
    last_move: Option<String>,
    /// Last lines of the moved job's log (sync progress, errors).
    move_tail: Vec<String>,
    /// Stage and percent of the current move, read from its log.
    move_progress: Option<MoveProgress>,
    #[serde(skip)]
    move_log: Option<std::path::PathBuf>,
    worker: Option<WorkerView>,
    /// Moves whose background process died (force-quit, crash): the job
    /// runs nowhere until restarted here or moved again.
    interrupted_moves: Vec<crate::procs::ActiveMove>,
    /// When this Mac is itself a worker: what its agent runs for other Macs.
    hosting: Option<mc_protocol::Hosting>,
    /// mc guard's open "pause this app?" question; answer it with
    /// POST /api/pause_answer?id=&choice=once|always|never|skip.
    pause_request: Option<crate::policy::PauseRequest>,
    /// Per-app guard policy (apps not listed are "ask");
    /// change with POST /api/pause_policy?name=&policy=ask|always|never.
    pause_policy: std::collections::BTreeMap<String, crate::policy::Policy>,
    error: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
struct MoveProgress {
    /// scanning, sending, installing, running, failed
    stage: String,
    /// 0-100 while sending; None when unknown.
    percent: Option<u8>,
    /// The log line it came from.
    detail: String,
}

/// A query parameter, percent-decoded.
fn query(path: &str, key: &str) -> Option<String> {
    let q = path.split_once('?')?.1;
    let raw = q
        .split('&')
        .find_map(|kv| kv.strip_prefix(key)?.strip_prefix('='))?;
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                match u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?, 16) {
                    Ok(b) => {
                        out.push(b);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Where a move is, from the last lines of its log.
fn move_progress(tail: &[String]) -> Option<MoveProgress> {
    let p = |stage: &str, percent: Option<u8>, line: &str| {
        Some(MoveProgress {
            stage: stage.into(),
            percent,
            detail: line.trim_start_matches("mc: ").to_string(),
        })
    };
    for line in tail.iter().rev() {
        let l = line.as_str();
        if l.contains("MOVE FAILED") || l.starts_with("Error:") {
            return p("failed", None, l);
        }
        if l.contains("dependencies ready") || l.starts_with("mc: http://localhost") {
            return p("running", Some(100), l);
        }
        if l.contains("checking dependencies") {
            return p("installing", Some(100), l);
        }
        if l.contains("has exactly this Mac's files") || l.contains(" in sync; sent") {
            return p("starting", Some(100), l);
        }
        if l.starts_with("mc: sent ") {
            let pct = l
                .split('(')
                .nth(1)
                .and_then(|x| x.split('%').next())
                .and_then(|x| x.parse().ok());
            return p("sending", pct, l);
        }
        if l.starts_with("mc: sending ") {
            return p("sending", Some(0), l);
        }
        if l.starts_with("mc: scanning") || l.starts_with("mc: syncing") {
            return p("scanning", None, l);
        }
        if l.starts_with("mc: running `") {
            return p("connecting", None, l);
        }
    }
    // Lines from the job itself mean it's running.
    tail.last().and_then(|l| p("running", Some(100), l))
}

#[derive(Serialize, Clone)]
struct WorkerView {
    name: String,
    /// The worker's CPU, memory, macOS and Xcode, as it reported them.
    info: mc_protocol::MachineInfo,
    address: String,
    link: String,
    memory: MemoryStats,
    jobs: Vec<JobStats>,
    /// Memory of jobs this Mac sent to the worker (this Mac's pool out).
    offloaded: u64,
    /// Memory of every job the worker runs for other Macs (its pool in).
    pool_in: u64,
}

pub async fn ui(home: &Path, args: UiArgs) -> Result<i32> {
    let me = mc_core::local_name();
    let state = Arc::new(Mutex::new(Snapshot {
        local_name: me.clone(),
        ..Default::default()
    }));
    tokio::spawn(poll(home.to_path_buf(), args.on.clone(), me, state.clone()));
    // Refresh the process list and SSD figures less often than memory.
    let st = state.clone();
    tokio::spawn(async move {
        let mut n = 0u32;
        loop {
            if let Ok(u) = tokio::task::spawn_blocking(crate::procs::units).await {
                st.lock().unwrap().units = u;
            }
            // Anything paused by a guard that has since died is resumed.
            let _ = tokio::task::spawn_blocking(crate::procs::resume_orphans).await;
            if let Ok(p) = tokio::task::spawn_blocking(crate::procs::paused_list).await {
                st.lock().unwrap().paused = p;
            }
            if let Ok(m) = tokio::task::spawn_blocking(crate::procs::interrupted_moves).await {
                st.lock().unwrap().interrupted_moves = m;
            }
            let log = st.lock().unwrap().move_log.clone();
            if let Some(log) = log {
                let tail = log_tail(&log, 6);
                let mut g = st.lock().unwrap();
                g.move_progress = move_progress(&tail);
                g.move_tail = tail;
            }
            // smartctl once a minute; swap and uptime every pass.
            let swapped_out = st.lock().unwrap().local.swapped_out;
            let full = n.is_multiple_of(12);
            if let Ok(mut w) = tokio::task::spawn_blocking(move || {
                if full {
                    crate::wear::read(swapped_out)
                } else {
                    crate::wear::read_light()
                }
            })
            .await
            {
                let mut g = st.lock().unwrap();
                w.swap_written = swapped_out;
                if !full {
                    w.ssd = g.wear.ssd.clone();
                    w.smartctl_missing = g.wear.smartctl_missing;
                }
                g.wear = w;
            }
            n += 1;
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
    // Actions need this token, so other web pages can't trigger them.
    // An app embedding the dashboard (Studio) passes its own token.
    let token = match std::env::var("MC_UI_TOKEN") {
        Ok(t) if t.len() >= 16 => t,
        _ => mc_security::fingerprint(
            format!("{:?}{}", std::time::SystemTime::now(), std::process::id()).as_bytes(),
        )[..32]
            .to_string(),
    };
    let page = PAGE.replace("{{TOKEN}}", &token);

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", args.port)).await?;
    let url = format!("http://localhost:{}", args.port);
    eprintln!("mc: dashboard at {url} (Ctrl-C to stop)");
    if !args.no_open && cfg!(target_os = "macos") {
        let _ = std::process::Command::new("open").arg(&url).status();
    }
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (mut sock, _) = accepted?;
                let state = state.clone();
                let (page, token) = (page.clone(), token.clone());
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let mut first = req.split_whitespace();
                    let (method, path) = (first.next().unwrap_or("GET"), first.next().unwrap_or("/"));
                    let authed = req.lines().any(|l| l.eq_ignore_ascii_case(&format!("x-mc-token: {token}")));
                    let (ctype, body) = if method == "POST" && path.starts_with("/api/move") {
                        let pid = path.split("pid=").nth(1).and_then(|p| p.split('&').next()).and_then(|p| p.parse::<u32>().ok());
                        let msg = match (authed, pid) {
                            (false, _) => "not allowed".to_string(),
                            (true, None) => "missing pid".to_string(),
                            (true, Some(pid)) => start_move(pid, state.clone()).await,
                        };
                        ("application/json", serde_json::json!({ "message": msg }).to_string())
                    } else if method == "POST" && path.starts_with("/api/resume") {
                        let pid = path.split("pid=").nth(1).and_then(|p| p.split('&').next()).and_then(|p| p.parse::<u32>().ok());
                        let msg = match (authed, pid) {
                            (true, Some(pid)) => match tokio::task::spawn_blocking(move || crate::procs::resume(pid)).await {
                                Ok(Ok(name)) => {
                                    state.lock().unwrap().paused.retain(|p| p.pid != pid);
                                    format!("Resumed {name}")
                                }
                                Ok(Err(e)) => format!("Couldn't resume: {e:#}"),
                                Err(e) => format!("Couldn't resume: {e}"),
                            },
                            _ => "not allowed".to_string(),
                        };
                        ("application/json", serde_json::json!({ "message": msg }).to_string())
                    } else if method == "POST" && (path.starts_with("/api/restart_here") || path.starts_with("/api/dismiss_move")) {
                        let mover = path.split("mover=").nth(1).and_then(|p| p.split('&').next()).and_then(|p| p.parse::<u32>().ok());
                        let restart = path.starts_with("/api/restart_here");
                        let msg = match (authed, mover) {
                            (true, Some(m)) => {
                                let r = tokio::task::spawn_blocking(move || {
                                    if restart {
                                        crate::procs::restart_here(m)
                                    } else {
                                        crate::procs::dismiss_move(m);
                                        Ok("Dismissed".to_string())
                                    }
                                })
                                .await;
                                state.lock().unwrap().interrupted_moves.retain(|x| x.mover != m);
                                match r {
                                    Ok(Ok(m)) => m,
                                    Ok(Err(e)) => format!("Couldn't restart: {e:#}"),
                                    Err(e) => format!("Couldn't restart: {e}"),
                                }
                            }
                            _ => "not allowed".to_string(),
                        };
                        ("application/json", serde_json::json!({ "message": msg }).to_string())
                    } else if method == "POST" && path.starts_with("/api/kill") {
                        let pid = path.split("pid=").nth(1).and_then(|p| p.split('&').next()).and_then(|p| p.parse::<u32>().ok());
                        let force = path.contains("force=1");
                        let msg = match (authed, pid) {
                            (true, Some(pid)) => match tokio::task::spawn_blocking(move || crate::procs::kill_unit(pid, force)).await {
                                Ok(Ok(m)) => {
                                    if m.starts_with("Ended") || m.starts_with("Force") {
                                        state.lock().unwrap().units.retain(|u| u.pid != pid);
                                    }
                                    m
                                }
                                Ok(Err(e)) => format!("Couldn't end it: {e:#}"),
                                Err(e) => format!("Couldn't end it: {e}"),
                            },
                            _ => "not allowed".to_string(),
                        };
                        ("application/json", serde_json::json!({ "message": msg }).to_string())
                    } else if method == "POST" && path.starts_with("/api/stop") {
                        let pid = path.split("pid=").nth(1).and_then(|p| p.split('&').next()).and_then(|p| p.parse::<u32>().ok());
                        let msg = match (authed, pid) {
                            (true, Some(pid)) => match tokio::task::spawn_blocking(move || crate::procs::stop_daemon(pid)).await {
                                Ok(Ok(name)) => {
                                    state.lock().unwrap().units.retain(|u| u.pid != pid);
                                    format!("Stopped {name}")
                                }
                                Ok(Err(e)) => format!("Couldn't stop: {e:#}"),
                                Err(e) => format!("Couldn't stop: {e}"),
                            },
                            _ => "not allowed".to_string(),
                        };
                        ("application/json", serde_json::json!({ "message": msg }).to_string())
                    } else if method == "POST" && path.starts_with("/api/pause_answer") {
                        let id = query(path, "id");
                        let choice = query(path, "choice").and_then(|c| c.parse::<crate::policy::Choice>().ok());
                        let msg = match (authed, id, choice) {
                            (false, ..) => "not allowed".to_string(),
                            (true, Some(id), Some(c)) => crate::policy::answer(&id, c).unwrap_or_else(|e| format!("{e:#}")),
                            _ => "needs id and choice (once, always, never or skip)".to_string(),
                        };
                        ("application/json", serde_json::json!({ "message": msg }).to_string())
                    } else if method == "POST" && path.starts_with("/api/pause_policy") {
                        let name = query(path, "name");
                        let p = query(path, "policy").and_then(|c| c.parse::<crate::policy::Policy>().ok());
                        let msg = match (authed, name, p) {
                            (false, ..) => "not allowed".to_string(),
                            (true, Some(name), Some(p)) => {
                                let key = crate::policy::key_for(&name);
                                match crate::policy::set(&key, p) {
                                    Ok(()) => format!("{key}: {}", crate::policy::describe(p)),
                                    Err(e) => format!("Couldn't save: {e:#}"),
                                }
                            }
                            _ => "needs name and policy (ask, always or never)".to_string(),
                        };
                        ("application/json", serde_json::json!({ "message": msg }).to_string())
                    } else if path.starts_with("/api") {
                        // A client polling with the token is someone who can
                        // answer guard's questions, so guard asks here instead
                        // of with a dialog.
                        if authed {
                            crate::policy::ui_heartbeat();
                        }
                        let mut snap = state.lock().unwrap().clone();
                        snap.pause_request = crate::policy::pending();
                        snap.pause_policy = crate::policy::all();
                        ("application/json", serde_json::to_string(&snap).unwrap_or_default())
                    } else {
                        ("text/html; charset=utf-8", page)
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
            _ = tokio::signal::ctrl_c() => return Ok(0),
        }
    }
}

/// Plan a move, then stop the unit here and restart it on the worker.
async fn start_move(pid: u32, state: Arc<Mutex<Snapshot>>) -> String {
    let plan = match tokio::task::spawn_blocking(move || crate::procs::plan_move(pid)).await {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => return format!("Can't move it: {e:#}"),
        Err(e) => return format!("Can't move it: {e}"),
    };
    let msg = format!(
        "Moving `{} {}` from {} to the worker{}. Logs: {}",
        plan.tool,
        plan.args.join(" "),
        plan.cwd.display(),
        if plan.ports.is_empty() {
            String::new()
        } else {
            format!(
                " (port {} stays on localhost)",
                plan.ports
                    .iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        },
        plan.log.display()
    );
    {
        let mut g = state.lock().unwrap();
        g.last_move = Some(msg.clone());
        g.move_log = Some(plan.log.clone());
        g.move_tail.clear();
        g.move_progress = Some(MoveProgress {
            stage: "stopping".into(),
            percent: None,
            detail: "Stopping the local copy".into(),
        });
    }
    match tokio::task::spawn_blocking(move || crate::procs::execute_move(&plan)).await {
        Ok(Ok(())) => msg,
        Ok(Err(e)) => format!("Move failed: {e:#}"),
        Err(e) => format!("Move failed: {e}"),
    }
}

/// Refresh the snapshot every two seconds, reconnecting when needed.
async fn poll(home: PathBuf, on: Option<String>, me: String, state: Arc<Mutex<Snapshot>>) {
    let mut conn: Option<Session> = None;
    loop {
        let local = tokio::task::spawn_blocking(mc_core::memory_stats)
            .await
            .unwrap_or_default();
        state.lock().unwrap().hosting = mc_core::read_hosting(&home);
        if conn.is_none() {
            match open_paired(&home, on.clone()).await {
                Ok(w) => conn = Some(w.session),
                Err(e) => state.lock().unwrap().error = Some(format!("{e:#}")),
            }
        }
        let mut worker = None;
        if let Some(s) = conn.as_mut() {
            match tokio::time::timeout(Duration::from_secs(5), ask(s)).await {
                Ok(Ok((memory, jobs))) => {
                    let offloaded = jobs
                        .iter()
                        .filter(|j| j.client == me)
                        .map(|j| j.memory)
                        .sum();
                    let pool_in = jobs.iter().map(|j| j.memory).sum();
                    let link = match s.addr.ip() {
                        std::net::IpAddr::V4(v4) if v4.is_link_local() => "Thunderbolt Bridge",
                        std::net::IpAddr::V4(v4) if v4.is_loopback() => "This Mac",
                        _ => "Network",
                    };
                    worker = Some(WorkerView {
                        name: s.server.name.clone(),
                        info: s.server.clone(),
                        address: s.addr.to_string(),
                        link: link.into(),
                        memory,
                        jobs,
                        offloaded,
                        pool_in,
                    });
                }
                Ok(Err(e)) => {
                    state.lock().unwrap().error = Some(format!("{e:#}"));
                    conn = None;
                }
                Err(_) => {
                    state.lock().unwrap().error = Some("worker did not answer".into());
                    conn = None;
                }
            }
        }
        {
            let mut st = state.lock().unwrap();
            st.local = local;
            if worker.is_some() {
                st.error = None;
            }
            st.worker = worker;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn ask(s: &mut Session) -> Result<(MemoryStats, Vec<JobStats>)> {
    write_message(&mut s.stream, &Message::Stats).await?;
    match read_message(&mut s.stream).await? {
        Some(Message::StatsReply { memory, jobs }) => Ok((memory, jobs)),
        Some(Message::Error { message, .. }) => bail!("{message}"),
        other => bail!("unexpected reply: {other:?}"),
    }
}

/// Last `n` non-empty lines of a log file.
fn log_tail(path: &Path, n: usize) -> Vec<String> {
    let Ok(text) = std::fs::read(path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&text[text.len().saturating_sub(16 * 1024)..]);
    let lines: Vec<String> = text
        .lines()
        .flat_map(|l| l.rsplit('\r').next())
        .map(|l| l.trim_end().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    lines[lines.len().saturating_sub(n)..].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_decodes_names() {
        let p = "/api/pause_policy?name=Google%20Chrome+Helper&policy=never";
        assert_eq!(query(p, "name").as_deref(), Some("Google Chrome Helper"));
        assert_eq!(query(p, "policy").as_deref(), Some("never"));
        assert_eq!(query(p, "id"), None);
        assert_eq!(query("/api/x?name=100%", "name").as_deref(), Some("100%"));
    }

    #[test]
    fn move_progress_reads_the_log() {
        let t = |v: &[&str]| move_progress(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(
            t(&["mc: scanning... 10 files (1 MB)"]).unwrap().stage,
            "scanning"
        );
        let s = t(&[
            "mc: sending 3 changed files (2 GB) to x",
            "mc: sent 1.0 GB of 2.0 GB (50%), 200 MB/s, about 5s left",
        ])
        .unwrap();
        assert_eq!((s.stage.as_str(), s.percent), ("sending", Some(50)));
        assert_eq!(t(&["mc: MOVE FAILED: nope"]).unwrap().stage, "failed");
        assert_eq!(
            t(&["mc: http://localhost:3000 -> x:3000", "ready in 2s"])
                .unwrap()
                .stage,
            "running"
        );
        assert!(t(&[]).is_none());
    }
}
