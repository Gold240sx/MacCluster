//! What is using this Mac's memory, and what could move to the worker.
//!
//! Processes are grouped into units (a dev server and all its workers count
//! as one) and sorted into:
//! - `movable`: dev servers, test runners, watchers and builds started from a
//!   project folder. `mc` can stop them here and restart them on the worker.
//! - `restartable`: helper servers (MCP servers, language servers) that are
//!   often duplicated per editor window; restarting or closing windows helps.
//! - `local`: apps and everything else, which have to stay on this Mac.

use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;

#[derive(Debug, Clone)]
struct Proc {
    pid: u32,
    ppid: u32,
    /// Footprint where available (includes compressed and swapped memory),
    /// otherwise resident size.
    mem: u64,
    args: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Movable,
    Restartable,
    Local,
}

#[derive(Debug, Clone, Serialize)]
pub struct Unit {
    pub pid: u32,
    pub name: String,
    pub detail: String,
    pub kind: Kind,
    pub memory: u64,
    pub processes: u32,
    /// Why it's in this group / what to do about it.
    pub hint: String,
}

fn out(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd)
        .args(args)
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_default()
}

/// Parse top's MEM column: `6411M`, `25G`, `758K+`, `1653M-`.
fn parse_mem(s: &str) -> Option<u64> {
    let s = s.trim_end_matches(['+', '-']);
    let (num, unit) = s.split_at(s.len().checked_sub(1)?);
    let n: f64 = num.parse().ok()?;
    Some(match unit {
        "G" => n * (1u64 << 30) as f64,
        "M" => n * (1u64 << 20) as f64,
        "K" => n * 1024.0,
        "B" => n,
        _ => return None,
    } as u64)
}

fn processes() -> Vec<Proc> {
    // Footprints from top (macOS); ps gives the full command lines.
    let mut footprint: HashMap<u32, u64> = HashMap::new();
    if cfg!(target_os = "macos") {
        for line in out(
            "/usr/bin/top",
            &["-l", "1", "-o", "mem", "-n", "300", "-stats", "pid,mem"],
        )
        .lines()
        {
            let mut it = line.split_whitespace();
            if let (Some(p), Some(m)) = (it.next(), it.next()) {
                if let (Ok(p), Some(m)) = (p.parse(), parse_mem(m)) {
                    footprint.insert(p, m);
                }
            }
        }
    }
    out("ps", &["-axww", "-o", "pid=,ppid=,rss=,args="])
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let pid: u32 = it.next()?.parse().ok()?;
            let ppid: u32 = it.next()?.parse().ok()?;
            let rss: u64 = it.next()?.parse().ok()?;
            let args = it.collect::<Vec<_>>().join(" ");
            let mem = footprint.get(&pid).copied().unwrap_or(rss * 1024);
            Some(Proc {
                pid,
                ppid,
                mem,
                args,
            })
        })
        .collect()
}

const PM: &[&str] = &["pnpm", "npm", "yarn", "bun"];

/// `node /x/pnpm/bin/pnpm dev` -> Some(("pnpm", ["dev"])).
fn package_manager_call(args: &str) -> Option<(String, Vec<String>)> {
    let words: Vec<&str> = args.split_whitespace().collect();
    for (i, w) in words.iter().enumerate().take(3) {
        let base = w.rsplit('/').next().unwrap_or(w);
        let base = base.trim_end_matches(".js").trim_end_matches(".cjs");
        let base = if base == "npm-cli" { "npm" } else { base };
        if PM.contains(&base) {
            return Some((
                base.to_string(),
                words[i + 1..].iter().map(|s| s.to_string()).collect(),
            ));
        }
    }
    None
}

fn is_dev_like(args: &str) -> bool {
    let a = args.to_ascii_lowercase();
    [
        "next dev",
        "next-server",
        "next start",
        "vite",
        "vitest",
        "jest",
        "webpack serve",
        "webpack-dev-server",
        "tsc --watch",
        "tsc -w",
        "tsx watch",
        "nodemon",
        "storybook",
        "astro dev",
        "playwright",
        "turbo run",
        "turbo dev",
        "remix dev",
        "react-router dev",
        "nuxt dev",
        "svelte-kit dev",
        "ts-node-dev",
        "expo start",
        "pool_entry-[turbopack",
    ]
    .iter()
    .any(|p| a.contains(p))
}

fn is_helper(args: &str) -> Option<&'static str> {
    let a = args.to_ascii_lowercase();
    let mcp = a.split_whitespace().any(|w| {
        let base = w.rsplit('/').next().unwrap_or(w);
        !w.starts_with("--")
            && (base == "mcp"
                || base.ends_with("-mcp")
                || base.contains("mcp-server")
                || base.contains("mcp_server")
                || base.starts_with("mcp-"))
    });
    if mcp && !a.contains(".app/contents/macos") {
        Some(
            "MCP server: one copy runs per editor or agent window. Close windows you're not using.",
        )
    } else if a.contains("tsserver")
        || a.contains("language-server")
        || a.contains("languageserver")
        || a.contains("/server/out")
        || a.contains("tailwind") && a.contains("server")
    {
        Some("Editor language server: restarting the editor window frees it.")
    } else {
        None
    }
}

fn short_name(args: &str) -> String {
    if let Some(app) = args
        .split(".app/")
        .next()
        .filter(|_| args.contains(".app/"))
    {
        return app.rsplit('/').next().unwrap_or(app).to_string();
    }
    let first = args.split_whitespace().next().unwrap_or("");
    first.rsplit('/').next().unwrap_or(first).to_string()
}

/// Group processes into units and classify them, biggest first.
pub fn units() -> Vec<Unit> {
    let procs = processes();
    let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    let me = std::process::id();

    // Root of a movable unit: the highest ancestor that is still a package
    // manager call or dev-like process (stops at shells and terminals).
    let movable_root = |p: &Proc| -> Option<u32> {
        if !(is_dev_like(&p.args)
            || package_manager_call(&p.args).is_some_and(|(_, a)| is_routable(&a)))
        {
            return None;
        }
        let mut root = p.pid;
        let mut cur = p;
        while let Some(parent) = by_pid.get(&cur.ppid) {
            let pa = &parent.args;
            if parent.pid <= 1 || !(is_dev_like(pa) || package_manager_call(pa).is_some()) {
                break;
            }
            root = parent.pid;
            cur = parent;
        }
        Some(root)
    };

    // MacCluster itself, and jobs it runs for other Macs, aren't candidates.
    let is_mc = |a: &str| {
        let first = a.split_whitespace().next().unwrap_or("");
        let base = first.rsplit('/').next().unwrap_or(first);
        base == "mc" || base == "mc-agent"
    };
    let under_mc = |p: &Proc| {
        let mut cur = p;
        loop {
            if cur.pid == me || is_mc(&cur.args) {
                return true;
            }
            match by_pid.get(&cur.ppid) {
                Some(parent) if parent.pid > 1 => cur = parent,
                _ => return false,
            }
        }
    };
    let mut groups: HashMap<u32, (Kind, u64, u32, String)> = HashMap::new();
    for p in &procs {
        if under_mc(p) {
            continue;
        }
        // Descendants of a movable root belong to it.
        let mut root = movable_root(p);
        if root.is_none() {
            let mut cur = p;
            while let Some(parent) = by_pid.get(&cur.ppid) {
                if parent.pid <= 1 {
                    break;
                }
                if let Some(r) = movable_root(parent) {
                    root = Some(r);
                    break;
                }
                cur = parent;
            }
        }
        let (key, kind, hint) = match root {
            Some(r) => (r, Kind::Movable, String::new()),
            None => match is_helper(&p.args) {
                Some(h) => (p.pid, Kind::Restartable, h.to_string()),
                None => (p.pid, Kind::Local, String::new()),
            },
        };
        let e = groups.entry(key).or_insert((kind, 0, 0, hint));
        e.1 += p.mem;
        e.2 += 1;
    }

    // Fold local helper processes of one app (e.g. "Cursor Helper") into one row.
    let mut units: Vec<Unit> = Vec::new();
    let mut app_rows: HashMap<String, usize> = HashMap::new();
    for (pid, (kind, mem, n, hint)) in groups {
        let args = by_pid.get(&pid).map(|p| p.args.clone()).unwrap_or_default();
        let name = short_name(&args)
            .replace(" Helper", "")
            .split(" (")
            .next()
            .unwrap_or("")
            .to_string();
        if kind == Kind::Local {
            if let Some(&i) = app_rows.get(&name) {
                units[i].memory += mem;
                units[i].processes += n;
                continue;
            }
            app_rows.insert(name.clone(), units.len());
        }
        let (name, hint) = match kind {
            Kind::Movable => (
                package_manager_call(&args)
                    .map(|(t, a)| format!("{t} {}", a.join(" ")))
                    .unwrap_or_else(|| name.clone()),
                format!(
                    "Can run on the worker. Folder: {}",
                    cwd_of(pid)
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "?".into())
                ),
            ),
            Kind::Local if args.contains(".app/") => (name, "App: has to stay on this Mac.".into()),
            Kind::Local => (name, "Has to stay on this Mac.".into()),
            Kind::Restartable => (name, hint),
        };
        units.push(Unit {
            pid,
            name,
            detail: args.chars().take(240).collect(),
            kind,
            memory: mem,
            processes: n,
            hint,
        });
    }
    units.retain(|u| u.memory >= 1 << 20);
    units.sort_by_key(|u| std::cmp::Reverse(u.memory));
    units.truncate(25);
    units
}

/// Package-manager commands worth moving (same rules as auto-routing).
fn is_routable(args: &[String]) -> bool {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let script = match a.as_slice() {
        ["run" | "run-script", s, ..] => *s,
        [s, ..] => *s,
        [] => return false,
    };
    let s = script.to_ascii_lowercase();
    s.starts_with("dev")
        || s == "start"
        || s.starts_with("test")
        || s.starts_with("storybook")
        || s.starts_with("watch")
}

fn cwd_of(pid: u32) -> Option<PathBuf> {
    if cfg!(target_os = "linux") {
        return std::fs::read_link(format!("/proc/{pid}/cwd")).ok();
    }
    out(
        "/usr/sbin/lsof",
        &["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"],
    )
    .lines()
    .find_map(|l| l.strip_prefix('n'))
    .map(PathBuf::from)
}

fn descendants(pid: u32) -> Vec<u32> {
    let procs = processes();
    let mut all = vec![pid];
    let mut i = 0;
    while i < all.len() {
        let p = all[i];
        all.extend(procs.iter().filter(|q| q.ppid == p).map(|q| q.pid));
        i += 1;
    }
    all
}

fn listening_ports(pids: &[u32]) -> Vec<u16> {
    let list = pids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let mut ports: Vec<u16> = out(
        "/usr/sbin/lsof",
        &[
            "-a",
            "-p",
            &list,
            "-iTCP",
            "-sTCP:LISTEN",
            "-P",
            "-n",
            "-Fn",
        ],
    )
    .lines()
    .filter_map(|l| l.strip_prefix('n'))
    .filter_map(|n| n.rsplit(':').next()?.parse().ok())
    .collect();
    ports.sort();
    ports.dedup();
    ports
}

/// What moving a unit will do, worked out before stopping anything.
#[derive(Debug, Serialize)]
pub struct MovePlan {
    pub pid: u32,
    pub cwd: PathBuf,
    pub tool: String,
    pub args: Vec<String>,
    pub ports: Vec<u16>,
    pub log: PathBuf,
}

pub fn plan_move(pid: u32) -> Result<MovePlan> {
    let args = out("ps", &["-ww", "-o", "args=", "-p", &pid.to_string()]);
    let (tool, targs) = package_manager_call(args.trim()).context("only dev servers, test runners and watchers started with pnpm, npm, yarn or bun can be moved for now")?;
    if !is_routable(&targs) {
        bail!(
            "`{tool} {}` isn't a dev server, test run or watcher",
            targs.join(" ")
        );
    }
    let cwd = cwd_of(pid).context("couldn't find which folder it was started in")?;
    let ports = listening_ports(&descendants(pid));
    let log = mc_security::default_home().join("logs").join(format!(
        "{}-{}.log",
        cwd.file_name().and_then(|n| n.to_str()).unwrap_or("job"),
        pid
    ));
    Ok(MovePlan {
        pid,
        cwd,
        tool,
        args: targs,
        ports,
        log,
    })
}

/// Stop a unit here and restart it on the worker in the background.
pub fn execute_move(plan: &MovePlan) -> Result<()> {
    use std::os::unix::process::CommandExt;
    // Stop the whole tree, children first.
    let tree = descendants(plan.pid);
    for p in tree.iter().rev() {
        // SAFETY: plain syscall.
        unsafe { libc::kill(*p as libc::pid_t, libc::SIGTERM) };
    }
    // Wait for its ports to be released (up to 10 s).
    for _ in 0..50 {
        if listening_ports(&tree).is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    if let Some(dir) = plan.log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let log = std::fs::File::create(&plan.log)?;
    let mc = std::env::current_exe()?;
    let mut cmd = Command::new(mc);
    cmd.arg("auto")
        .arg(&plan.tool)
        .args(&plan.args)
        .current_dir(&plan.cwd);
    if !plan.ports.is_empty() {
        cmd.env(
            "MC_PORTS",
            plan.ports
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    cmd.env_remove("MC_LOCAL")
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    // Detach so it outlives this command and the terminal.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn().context("starting mc on the worker")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_memory_units_parse() {
        assert_eq!(parse_mem("25G"), Some(25 << 30));
        assert_eq!(parse_mem("6411M"), Some(6411 << 20));
        assert_eq!(parse_mem("758K+"), Some(758 * 1024));
        assert_eq!(parse_mem("x"), None);
    }

    #[test]
    fn package_manager_calls_are_recognised() {
        assert_eq!(
            package_manager_call("node /Users/m/Library/pnpm/.tools/pnpm/9.15.3/bin/pnpm dev"),
            Some(("pnpm".into(), vec!["dev".into()]))
        );
        assert_eq!(
            package_manager_call("/usr/local/bin/npm run test"),
            Some(("npm".into(), vec!["run".into(), "test".into()]))
        );
        assert!(package_manager_call("/Applications/Cursor.app/Contents/MacOS/Cursor").is_none());
        assert!(is_routable(&["dev".into()]));
        assert!(!is_routable(&["install".into()]));
    }

    #[test]
    fn classifies_helpers() {
        assert!(
            is_helper("node /Users/m/.npm/_npx/79c6/node_modules/.bin/convex mcp start").is_some()
        );
        assert!(is_dev_like(
            "node /x/apps/web/node_modules/.bin/../next/dist/bin/next dev --turbo"
        ));
        assert!(!is_dev_like("/Applications/Xcode.app/Contents/MacOS/Xcode"));
    }

    #[test]
    fn lists_units_on_this_machine() {
        let u = units();
        assert!(!u.is_empty());
    }
}
