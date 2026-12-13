//! `mc guard`: watch this Mac's memory and act before it swaps.
//!
//! Every few seconds it checks macOS's memory-free level and how fast pages
//! are going to and from swap. When memory gets tight it names the biggest
//! thing that could move to the worker in a notification, or with `--auto`
//! moves it straight away. `--install` runs it at login via launchd.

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
    let mut tight_for = 0u32;
    let mut quiet_until = Instant::now();
    loop {
        let m = tokio::task::spawn_blocking(mc_core::memory_stats)
            .await
            .unwrap_or_default();
        let traffic = m.swapped_in + m.swapped_out;
        let rate_mb = prev
            .map(|(t, v)| {
                traffic.saturating_sub(v) as f64 / t.elapsed().as_secs_f64().max(0.5) / 1_048_576.0
            })
            .unwrap_or(0.0);
        prev = Some((Instant::now(), traffic));
        let low = m.pressure_free_pct.is_some_and(|p| p < args.min_free);
        let swapping = rate_mb > args.swap_rate as f64;
        tight_for = if low || swapping { tight_for + 1 } else { 0 };

        // Two checks in a row, so a brief spike doesn't trigger anything.
        if tight_for >= 2 && Instant::now() >= quiet_until {
            let why = match (low, swapping) {
                (true, true) => format!(
                    "{}% free and swapping {rate_mb:.0} MB/s",
                    m.pressure_free_pct.unwrap_or(0)
                ),
                (true, false) => format!("only {}% memory free", m.pressure_free_pct.unwrap_or(0)),
                _ => format!("swapping {rate_mb:.0} MB/s"),
            };
            let units = tokio::task::spawn_blocking(procs::units)
                .await
                .unwrap_or_default();
            let movable = units
                .iter()
                .find(|u| u.kind == Kind::Movable && u.memory > 256 << 20);
            let biggest = units.first();
            match (movable, args.auto) {
                (Some(u), true) => {
                    let pid = u.pid;
                    let res = tokio::task::spawn_blocking(move || -> Result<procs::MovePlan> {
                        let plan = procs::plan_move(pid)?;
                        procs::execute_move(&plan)?;
                        Ok(plan)
                    })
                    .await?;
                    match res {
                        Ok(plan) => notify(
                            "Moved to your iMac",
                            &format!(
                                "{} ({}) — {why}. Log: {}",
                                u.name,
                                mc_core::format_gb(u.memory),
                                plan.log.display()
                            ),
                        ),
                        Err(e) => notify("Couldn't move", &format!("{}: {e:#}", u.name)),
                    }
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
                    if let Some(b) = biggest {
                        let what = match b.kind {
                            Kind::Restartable => "restarting it would help",
                            _ => "it has to stay on this Mac",
                        };
                        notify(
                            "Memory is tight",
                            &format!("{why}. Biggest: {} ({}), {what}.", b.name, mem(b.memory)),
                        );
                    }
                    quiet_until = Instant::now() + Duration::from_secs(300);
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(args.every)).await;
    }
}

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

fn plist_path() -> Result<std::path::PathBuf> {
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
