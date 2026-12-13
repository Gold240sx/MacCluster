//! `mc guard`: watch this Mac's memory and act before it swaps.
//!
//! Every few seconds it checks macOS's memory-free level and how fast pages
//! are going to and from swap. When memory gets tight it names the biggest
//! thing that could move to the worker in a notification, or with `--auto`
//! moves it straight away. `--install` runs it at login via launchd.

use crate::policy;
use crate::procs::{self, Kind};
use anyhow::{Context, Result};
use clap::Args;
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Args)]
pub struct GuardArgs {
    /// Move dev servers and test runs to the worker automatically.
    #[arg(long)]
    auto: bool,
    /// Act when macOS reports less than this % of memory free.
    #[arg(long, default_value_t = 25)]
    min_free: u8,
    /// Act when swap traffic exceeds this many MB/s.
    #[arg(long, default_value_t = 8)]
    swap_rate: u64,
    /// Critical below this % free: pause the runaway process.
    #[arg(long, default_value_t = 12)]
    critical_free: u8,
    /// Treat swap above 90% of this many GB as critical (default: installed RAM).
    #[arg(long)]
    swap_cap_gb: Option<u64>,
    /// A process growing faster than this (MB per minute) counts as runaway.
    #[arg(long, default_value_t = 500)]
    runaway_mb_per_min: u64,
    /// Seconds between checks.
    #[arg(long, default_value_t = 5)]
    every: u64,
    /// Start guard at login (launchd) with these settings, then exit.
    #[arg(long)]
    install: bool,
    /// Stop starting guard at login, then exit.
    #[arg(long)]
    uninstall: bool,
}

const LABEL: &str = "com.maccluster.guard";

pub async fn guard(home: &Path, args: GuardArgs) -> Result<i32> {
    if args.install {
        return install(&args);
    }
    if args.uninstall {
        return uninstall();
    }
    let _ = home;
    // A previous guard that crashed or was force-quit may have left
    // processes paused with no one watching them.
    for name in procs::resume_orphans() {
        println!("mc guard: resumed {name} (paused by a guard that is no longer running)");
    }
    // On a normal stop, never leave anything frozen behind.
    tokio::spawn(async {
        use tokio::signal::unix::{signal, SignalKind};
        let (mut t, mut h) = (
            signal(SignalKind::terminate()).expect("signal"),
            signal(SignalKind::hangup()).expect("signal"),
        );
        tokio::select! {
            _ = t.recv() => {}
            _ = h.recv() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
        for name in procs::resume_mine() {
            println!("mc guard: resumed {name} before exiting");
        }
        std::process::exit(0);
    });
    println!(
        "mc guard: watching memory (act below {}% free or above {} MB/s swap){}",
        args.min_free,
        args.swap_rate,
        if args.auto {
            ", moving dev servers and tests automatically"
        } else {
            ", notifying only"
        }
    );
    let mut prev: Option<(Instant, u64)> = None;
    let mut swap_hist: std::collections::VecDeque<(Instant, u64)> = Default::default();
    let mut growth = procs::Growth::default();
    let mut tight_for = 0u32;
    let mut quiet_until = Instant::now();
    let mut critical_quiet_until = Instant::now();
    let mut tick = 0u64;
    loop {
        tick += 1;
        let m = tokio::task::spawn_blocking(mc_core::memory_stats)
            .await
            .unwrap_or_default();
        let cap = args.swap_cap_gb.map(|g| g << 30).unwrap_or(m.total.max(1));
        let traffic = m.swapped_in + m.swapped_out;
        let rate_mb = prev
            .map(|(t, v)| {
                traffic.saturating_sub(v) as f64 / t.elapsed().as_secs_f64().max(0.5) / 1_048_576.0
            })
            .unwrap_or(0.0);
        prev = Some((Instant::now(), traffic));

        // Swap growth over the last minute -> time until the cap.
        swap_hist.push_back((Instant::now(), m.swap_used));
        while swap_hist.len() > 2 && swap_hist[1].0.elapsed().as_secs() >= 60 {
            swap_hist.pop_front();
        }
        let swap_growth = swap_hist
            .front()
            .map(|(t, v)| (m.swap_used as f64 - *v as f64) / t.elapsed().as_secs_f64().max(1.0))
            .unwrap_or(0.0);
        let mins_to_cap = (swap_growth > 1_000_000.0)
            .then(|| (cap as f64 * 0.95 - m.swap_used as f64).max(0.0) / swap_growth / 60.0);

        let free = m.pressure_free_pct;
        let low = free.is_some_and(|p| p < args.min_free);
        let swapping = rate_mb > args.swap_rate as f64;
        let critical = free.is_some_and(|p| p < args.critical_free)
            || m.swap_used as f64 >= cap as f64 * 0.9
            || mins_to_cap.is_some_and(|t| t < 5.0);
        tight_for = if low || swapping || critical {
            tight_for + 1
        } else {
            0
        };

        // Watch per-process growth closely once memory is under strain.
        let strained =
            low || swapping || critical || free.is_some_and(|p| p < 50) || m.swap_used > cap / 2;
        let ranked = if strained || tick.is_multiple_of(6) {
            let units = tokio::task::spawn_blocking(procs::units)
                .await
                .unwrap_or_default();
            growth.sample(&units)
        } else {
            vec![]
        };
        let runaway = ranked
            .iter()
            .find(|(u, rate)| {
                *rate >= (args.runaway_mb_per_min << 20) as f64 && u.memory > 256 << 20
            })
            .cloned();
        if std::env::var_os("MC_GUARD_DEBUG").is_some() {
            let top: Vec<String> = ranked
                .iter()
                .take(3)
                .map(|(u, r)| {
                    format!(
                        "{}={}MB {:+.0}MB/min",
                        u.name,
                        u.memory >> 20,
                        r / 1_048_576.0
                    )
                })
                .collect();
            eprintln!("debug: free={free:?} swap={} critical={critical} tight_for={tight_for} top={top:?}", mem(m.swap_used));
        }
        let eta = mins_to_cap
            .map(|t| format!(", swap cap in ~{t:.0} min"))
            .unwrap_or_default();

        // Act once a runaway has been measured (needs ~15 s of samples), or
        // after a few critical checks even without one.
        if critical
            && tight_for >= 2
            && Instant::now() >= critical_quiet_until
            && (runaway.is_some() || tight_for >= 6)
        {
            // Re-check soon if nothing could be done yet; a runaway may
            // only become measurable a few seconds later.
            critical_quiet_until =
                Instant::now() + Duration::from_secs(if runaway.is_some() { 60 } else { 20 });
            let why = format!(
                "memory critical ({}% free, {} swap{eta})",
                free.unwrap_or(0),
                mem(m.swap_used)
            );
            if args.auto {
                if let Some((u, _)) = ranked
                    .iter()
                    .find(|(u, _)| u.kind == Kind::Movable && u.memory > 256 << 20)
                {
                    move_unit(u, &why).await;
                }
            }
            match &runaway {
                Some((u, rate)) => pause_runaway(u, *rate, &why).await,
                None => {
                    if let Some((b, _)) = ranked.first() {
                        notify(
                            "Memory critical",
                            &format!(
                                "{why}. Biggest: {} ({}). Save your work.",
                                b.name,
                                mem(b.memory)
                            ),
                        );
                    }
                }
            }
            quiet_until = Instant::now() + Duration::from_secs(120);
        } else if tight_for >= 2 && Instant::now() >= quiet_until {
            // Two checks in a row, so a brief spike doesn't trigger anything.
            let why = match (low, swapping) {
                (true, true) => format!(
                    "{}% free and swapping {rate_mb:.0} MB/s{eta}",
                    free.unwrap_or(0)
                ),
                (true, false) => format!("only {}% memory free{eta}", free.unwrap_or(0)),
                _ => format!("swapping {rate_mb:.0} MB/s{eta}"),
            };
            let units: Vec<_> = if ranked.is_empty() {
                tokio::task::spawn_blocking(procs::units)
                    .await
                    .unwrap_or_default()
            } else {
                let mut v: Vec<_> = ranked.iter().map(|(u, _)| u.clone()).collect();
                v.sort_by_key(|u| std::cmp::Reverse(u.memory));
                v
            };
            let movable = units
                .iter()
                .find(|u| u.kind == Kind::Movable && u.memory > 256 << 20);
            match (movable, args.auto) {
                (Some(u), true) => {
                    move_unit(u, &why).await;
                    quiet_until = Instant::now() + Duration::from_secs(120);
                }
                (Some(u), false) => {
                    notify(
                        "Memory is tight",
                        &format!(
                            "{why}. {} ({}) can run on your iMac: open mc ui and press Move.",
                            u.name,
                            mem(u.memory)
                        ),
                    );
                    quiet_until = Instant::now() + Duration::from_secs(300);
                }
                (None, _) => {
                    let grower = runaway
                        .as_ref()
                        .map(|(u, r)| format!(" {} is growing {}/min.", u.name, mem(*r as u64)))
                        .unwrap_or_default();
                    if let Some(b) = units.first() {
                        let what = match b.kind {
                            Kind::Restartable => "restarting it would help",
                            _ => "it has to stay on this Mac",
                        };
                        notify(
                            "Memory is tight",
                            &format!(
                                "{why}. Biggest: {} ({}), {what}.{grower}",
                                b.name,
                                mem(b.memory)
                            ),
                        );
                    }
                    quiet_until = Instant::now() + Duration::from_secs(300);
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(args.every)).await;
    }
}

async fn move_unit(u: &procs::Unit, why: &str) {
    let pid = u.pid;
    let res = tokio::task::spawn_blocking(move || -> Result<procs::MovePlan> {
        let plan = procs::plan_move(pid)?;
        procs::execute_move(&plan)?;
        Ok(plan)
    })
    .await;
    match res {
        Ok(Ok(plan)) => notify(
            "Moved to your iMac",
            &format!(
                "{} ({}): {why}. Log: {}",
                u.name,
                mem(u.memory),
                plan.log.display()
            ),
        ),
        Ok(Err(e)) => notify("Couldn't move", &format!("{}: {e:#}", u.name)),
        Err(e) => notify("Couldn't move", &format!("{}: {e}", u.name)),
    }
}

/// Pause the runaway: directly for background processes, after asking for apps.
async fn pause_runaway(u: &procs::Unit, rate: f64, why: &str) {
    let (pid, name, memory) = (u.pid, u.name.clone(), u.memory);
    let is_app = procs::is_app(&procs::args_of(pid));
    let key = policy::key_for(&name);
    match policy::get(&key) {
        policy::Policy::Never => {
            notify(
                &format!("{name} is close to the swap limit"),
                &format!(
                    "It grew {}/min ({why}). Not paused: you chose never to auto-pause {key}.",
                    mem(rate as u64)
                ),
            );
            return;
        }
        policy::Policy::Always => {}
        policy::Policy::Ask => {
            let req = policy::new_request(pid, &name, is_app, memory, rate as u64, why, ASK_SECS);
            let choice = ask_pause(req).await;
            println!("mc guard: {name}: answer {choice:?}");
            if !matches!(choice, Some(policy::Choice::Once | policy::Choice::Always)) {
                println!("mc guard: left {name} running");
                return;
            }
        }
    }
    match tokio::task::spawn_blocking(move || procs::pause(pid, &name, memory)).await {
        Ok(Ok(p)) => notify(
            &format!("Paused {}", p.name),
            &format!(
                "It grew {}/min ({why}). Resume: mc ui or `mc resume {}`.",
                mem(rate as u64),
                p.pid
            ),
        ),
        Ok(Err(e)) => notify("Couldn't pause", &format!("{e:#}")),
        Err(e) => notify("Couldn't pause", &format!("{e}")),
    }
}

/// How long guard waits for an answer before leaving the process running.
const ASK_SECS: u64 = 45;

/// Ask whether to pause. The dashboard/Studio answers when one is open
/// (through /api/pause_answer); otherwise a macOS dialog asks. `None` means
/// nobody answered in time.
async fn ask_pause(req: policy::PauseRequest) -> Option<policy::Choice> {
    if let Err(e) = policy::post(&req) {
        eprintln!("mc guard: couldn't post the question: {e:#}");
    }
    let mut answer = None;
    if policy::ui_alive() {
        notify(
            &format!("Pause {}?", req.name),
            "It's close to the swap limit. Answer in MacCluster.",
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(ASK_SECS);
        while std::time::Instant::now() < deadline {
            if let Some(c) = policy::answer_of(&req.id) {
                answer = Some(c);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    } else {
        let question = format!(
            "{} is using {} and growing {} a minute: {}.\n\nPause it? Its windows freeze, but nothing is lost. Resume it from mc ui or with `mc resume {}`.",
            req.name,
            mem(req.memory),
            mem(req.growth_per_min),
            req.reason,
            req.pid
        );
        let picked = tokio::task::spawn_blocking(move || dialog(&question))
            .await
            .ok()
            .flatten();
        if let Some(c) = picked {
            // Records "always"/"never" as the app's policy.
            let _ = policy::answer(&req.id, c);
            answer = Some(c);
        }
    }
    policy::clear();
    answer
}

/// The three-button macOS dialog; `None` if it timed out or failed.
fn dialog(question: &str) -> Option<policy::Choice> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let buttons = [
        (DONT, policy::Choice::Never),
        (ALWAYS, policy::Choice::Always),
        (ONCE, policy::Choice::Once),
    ];
    let script = format!(
        "display dialog \"{}\" with title \"MacCluster\" buttons {{\"{DONT}\", \"{ALWAYS}\", \"{ONCE}\"}} default button \"{ONCE}\" with icon caution giving up after {ASK_SECS}",
        q(question)
    );
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .output()
        .ok()?;
    let out = String::from_utf8_lossy(&out.stdout);
    if out.contains("gave up:true") {
        return None;
    }
    buttons
        .iter()
        .find(|(b, _)| out.contains(&format!("button returned:{b}")))
        .map(|(_, c)| *c)
}

const DONT: &str = "Don't auto-pause this app";
const ALWAYS: &str = "Always auto-pause";
const ONCE: &str = "Pause just this once";

fn mem(b: u64) -> String {
    if b >= 1 << 30 {
        format!("{:.1} GB", b as f64 / (1u64 << 30) as f64)
    } else {
        format!("{} MB", b >> 20)
    }
}

/// Print and show a macOS notification.
fn notify(title: &str, body: &str) {
    println!("mc guard: {title}: {body}");
    if cfg!(target_os = "macos") {
        let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!(
            "display notification \"{}\" with title \"MacCluster\" subtitle \"{}\"",
            q(body),
            q(title)
        );
        let _ = std::process::Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .status();
    }
}

pub(crate) fn plist_path() -> Result<std::path::PathBuf> {
    Ok(std::path::PathBuf::from(std::env::var("HOME")?)
        .join("Library/LaunchAgents")
        .join(format!("{LABEL}.plist")))
}

fn install(args: &GuardArgs) -> Result<i32> {
    let mc = std::env::current_exe()?.canonicalize()?;
    let mut prog = vec![
        mc.display().to_string(),
        "guard".into(),
        "--min-free".into(),
        args.min_free.to_string(),
        "--swap-rate".into(),
        args.swap_rate.to_string(),
    ];
    if args.auto {
        prog.push("--auto".into());
    }
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let log = mc_security::default_home().join("logs").join("guard.log");
    std::fs::create_dir_all(log.parent().unwrap())?;
    // Keep this shell's PATH so moved jobs find node, pnpm and friends.
    let path = std::env::var("PATH").unwrap_or_default();
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key><array>{}</array>
  <key>EnvironmentVariables</key><dict><key>PATH</key><string>{}</string></dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>{}</string>
  <key>StandardErrorPath</key><string>{}</string>
</dict>
</plist>
"#,
        prog.iter()
            .map(|a| format!("<string>{}</string>", esc(a)))
            .collect::<String>(),
        esc(&path),
        esc(&log.display().to_string()),
        esc(&log.display().to_string()),
    );
    let p = plist_path()?;
    std::fs::create_dir_all(p.parent().unwrap())?;
    let uid = unsafe { libc::getuid() };
    let _ = std::process::Command::new("launchctl")
        .args(["bootout", &format!("gui/{uid}/{LABEL}")])
        .status();
    std::fs::write(&p, plist)?;
    let ok = std::process::Command::new("launchctl")
        .args(["bootstrap", &format!("gui/{uid}"), &p.display().to_string()])
        .status()
        .context("running launchctl")?
        .success();
    if ok {
        println!(
            "mc guard now runs in the background and at login{}.\nLog: {}",
            if args.auto { " (auto-moving)" } else { "" },
            log.display()
        );
        Ok(0)
    } else {
        println!("Wrote {}, but launchctl couldn't start it.", p.display());
        Ok(1)
    }
}

fn uninstall() -> Result<i32> {
    let uid = unsafe { libc::getuid() };
    let _ = std::process::Command::new("launchctl")
        .args(["bootout", &format!("gui/{uid}/{LABEL}")])
        .status();
    let _ = std::fs::remove_file(plist_path()?);
    println!("mc guard stopped and won't start at login.");
    Ok(0)
}
