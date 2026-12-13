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
use std::path::{Path, PathBuf};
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
    /// Idle build daemon: safe to stop, the next build starts a new one.
    Stoppable,
    Local,
}

/// Build daemons that hold memory between builds and are safe to stop.
pub fn build_daemon(args: &str) -> Option<&'static str> {
    if args.contains("org.gradle.launcher.daemon") || args.contains("GradleDaemon") {
        Some("Gradle daemon")
    } else if args.contains("KotlinCompileDaemon") || args.contains("kotlin-daemon") {
        Some("Kotlin compile daemon")
    } else if args.contains("org.gradle.workers") || args.contains("GradleWorkerMain") {
        Some("Gradle worker")
    } else {
        None
    }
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
    /// Every process in this row (the row's pid first).
    pub pids: Vec<u32>,
    /// A GUI app (.app bundle).
    pub is_app: bool,
    /// Copies of the same app running at once (apps only; 1 otherwise).
    pub instances: u32,
    /// Same value on every row that is a duplicate of the same thing
    /// (e.g. four copies of one MCP server); None when there's only one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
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

/// Tools mc knows how to run on the worker through `<pm> exec <bin> ...`.
const MOVABLE_BINS: &[&str] = &[
    "next",
    "vite",
    "astro",
    "vitest",
    "jest",
    "playwright",
    "tsc",
    "eslint",
    "tsx",
];

/// `node .../node_modules/.bin/next dev --turbo` -> ("next", ["dev", "--turbo"]).
fn bin_call(args: &str) -> Option<(String, Vec<String>)> {
    let words: Vec<&str> = args.split_whitespace().collect();
    for (i, w) in words.iter().enumerate().take(3) {
        let base = w
            .rsplit('/')
            .next()
            .unwrap_or(w)
            .trim_end_matches(".js")
            .trim_end_matches(".mjs");
        if MOVABLE_BINS.contains(&base) {
            return Some((
                base.to_string(),
                words[i + 1..].iter().map(|s| s.to_string()).collect(),
            ));
        }
    }
    None
}

/// The project's package manager, from the lockfile nearest `dir`.
fn package_manager_for(dir: &Path) -> &'static str {
    for d in dir.ancestors() {
        if d.join("pnpm-lock.yaml").exists() || d.join("pnpm-workspace.yaml").exists() {
            return "pnpm";
        }
        if d.join("yarn.lock").exists() {
            return "yarn";
        }
        if d.join("bun.lockb").exists() || d.join("bun.lock").exists() {
            return "bun";
        }
        if d.join("package-lock.json").exists() {
            return "npm";
        }
    }
    "npm"
}

/// How to start this process again on the worker: (tool, args) for
/// `mc auto`, or None if mc can't tell. This decides "can move".
pub fn move_command(args: &str, cwd: Option<&Path>) -> Option<(String, Vec<String>)> {
    if let Some((t, a)) = package_manager_call(args) {
        return is_routable(&a).then_some((t, a));
    }
    let (bin, rest) = bin_call(args)?;
    let pm = cwd.map(package_manager_for).unwrap_or("npm");
    let mut a = vec!["exec".to_string(), bin];
    a.extend(rest);
    // Only if auto-routing would really send it to the worker.
    let route = crate::auto::classify(pm, &a, cwd.unwrap_or(Path::new(".")));
    (route != crate::auto::Route::Local).then_some((pm.to_string(), a))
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
    } else if a.contains("lldb-rpc-server") {
        Some("Xcode debugger: stop the debug session in Xcode (Cmd-.) when you aren't debugging.")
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

/// A readable name for runtimes that all look alike in Activity Monitor
/// (node, java, python...). `project` is the folder it runs in, if known.
pub fn friendly_name(args: &str, project: Option<&str>) -> Option<String> {
    let a = args.to_ascii_lowercase();
    let first = args.split_whitespace().next().unwrap_or("");
    let base = first
        .rsplit('/')
        .next()
        .unwrap_or(first)
        .to_ascii_lowercase();
    if !matches!(
        base.as_str(),
        "node" | "java" | "bun" | "deno" | "python" | "python3" | "ruby" | "npx" | "tsx"
    ) && !base.starts_with("python")
    {
        return None;
    }
    let with = |what: &str| match project {
        Some(p) if !p.is_empty() => format!("{what} – {p}"),
        _ => what.to_string(),
    };
    if let Some(d) = build_daemon(args) {
        return Some(d.to_string());
    }
    if a.contains("next dev") || a.contains("next-server") || a.contains("next/dist/server") {
        return Some(with("next dev"));
    }
    for (needle, what) in [
        ("vite", "vite dev server"),
        ("astro", "astro dev"),
        ("storybook", "Storybook"),
        ("vitest", "vitest"),
        ("jest", "jest"),
        ("playwright", "Playwright"),
        ("turbo", "turbo"),
        ("convex dev", "convex dev"),
    ] {
        if a.contains(needle) {
            return Some(with(what));
        }
    }
    // MCP servers: name them after their package.
    if let Some(tok) = args.split_whitespace().find(|w| {
        let w = w.to_ascii_lowercase();
        !w.starts_with("--") && w.contains("mcp")
    }) {
        let t = tok.trim_end_matches('/');
        let t = t
            .rsplit("node_modules/")
            .next()
            .unwrap_or(t)
            .trim_end_matches("/dist/index.js")
            .trim_end_matches("/index.js");
        // Keep "@scope/name" together; otherwise the last path part.
        let t = match t.strip_prefix('@') {
            Some(scoped) => scoped.splitn(3, '/').take(2).collect::<Vec<_>>().join("/"),
            None => t.rsplit('/').next().unwrap_or(t).to_string(),
        };
        // Drop a trailing @version.
        let t = t.split('@').next().unwrap_or(&t).to_string();
        return Some(format!("{t} (MCP server)"));
    }
    for (needle, what) in [
        ("tsserver", "TypeScript language server"),
        ("eslint", "ESLint server"),
        ("tailwind", "Tailwind CSS server"),
        ("prettier", "Prettier"),
        ("json-language", "JSON language server"),
        ("css-language", "CSS language server"),
        ("html-language", "HTML language server"),
        ("markdown-language", "Markdown language server"),
        ("pyright", "Python language server"),
        ("copilot", "Copilot agent"),
        ("extensionhost", "editor extension host"),
    ] {
        if a.contains(needle) {
            return Some(what.to_string());
        }
    }
    // Fall back to the script being run.
    let script = args
        .split_whitespace()
        .skip(1)
        .find(|w| !w.starts_with('-'))?;
    let script = script.rsplit('/').next().unwrap_or(script);
    Some(format!("{base} {script}"))
}

/// The app (e.g. "Cursor") that started this process, if any.
fn parent_app(pid: u32, by_pid: &HashMap<u32, &Proc>) -> Option<String> {
    let mut cur = by_pid.get(&pid)?.ppid;
    for _ in 0..30 {
        let p = by_pid.get(&cur)?;
        if is_app(&p.args) {
            return Some(short_name(&p.args).replace(" Helper", ""));
        }
        if p.ppid <= 1 {
            return None;
        }
        cur = p.ppid;
    }
    None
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
    let mut groups: HashMap<u32, (Kind, u64, u32, String, Vec<u32>)> = HashMap::new();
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
            None => match (build_daemon(&p.args), is_helper(&p.args)) {
                (Some(_), _) => (
                    p.pid,
                    Kind::Stoppable,
                    "Build daemon kept alive between builds. Safe to stop: the next build starts a fresh one.".to_string(),
                ),
                (None, Some(h)) => (p.pid, Kind::Restartable, h.to_string()),
                _ => (p.pid, Kind::Local, String::new()),
            },
        };
        let e = groups.entry(key).or_insert((kind, 0, 0, hint, Vec::new()));
        e.1 += p.mem;
        e.2 += 1;
        e.4.push(p.pid);
    }

    // Fold local helper processes of one app (e.g. "Cursor Helper") into one row.
    let mut units: Vec<Unit> = Vec::new();
    let mut app_rows: HashMap<String, usize> = HashMap::new();
    // Lowest pid first, so an app's main process (started first) leads its
    // row and the row's pid stays the same between samples.
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(pid, _)| *pid);
    for (pid, (kind, mem, n, hint, mut pids)) in groups {
        pids.sort_by_key(|p| (*p != pid, *p));
        // An app's own executable (helpers live in nested .app bundles).
        let main_exe = |a: &str| {
            let first = a.split(" -").next().unwrap_or(a);
            first.matches(".app/").count() == 1 && first.contains(".app/Contents/MacOS/")
        };
        let args = by_pid.get(&pid).map(|p| p.args.clone()).unwrap_or_default();
        let name = short_name(&args)
            .replace(" Helper", "")
            .split(" (")
            .next()
            .unwrap_or("")
            .to_string();
        // Only apps are folded; separate command-line processes stay separate
        // so a single runaway can be found and paused.
        if kind == Kind::Local && is_app(&args) {
            if let Some(&i) = app_rows.get(&name) {
                units[i].memory += mem;
                units[i].processes += n;
                units[i].pids.extend(&pids);
                if main_exe(&args) {
                    units[i].instances += 1;
                }
                continue;
            }
            app_rows.insert(name.clone(), units.len());
        }
        // "Can move" only if Move will really work.
        let mut kind = kind;
        let move_cmd = if kind == Kind::Movable {
            let c = move_command(&args, cwd_of(pid).as_deref());
            if c.is_none() {
                kind = Kind::Restartable;
            }
            c
        } else {
            None
        };
        // node/java/python all look alike: say what they are and who started them.
        let name = if is_app(&args) {
            name
        } else {
            let project = if kind == Kind::Movable || args.contains("dev") {
                cwd_of(pid).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            } else {
                None
            };
            let base = friendly_name(&args, project.as_deref()).unwrap_or(name);
            match parent_app(pid, &by_pid) {
                Some(app) => format!("{base} (from {app})"),
                None => base,
            }
        };
        let (name, hint) = match kind {
            Kind::Movable => (
                move_cmd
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
            Kind::Restartable if hint.is_empty() => (
                name,
                "Dev process mc can't restart on the worker. Stop it and start it with `mc dev` (or through the shims) to run it there.".into(),
            ),
            Kind::Restartable => (name, hint),
            Kind::Stoppable => (
                build_daemon(&args).unwrap_or("Build daemon").to_string(),
                hint,
            ),
        };
        let app = is_app(&args);
        units.push(Unit {
            pid,
            name,
            detail: args.chars().take(240).collect(),
            kind,
            memory: mem,
            processes: n,
            hint,
            pids,
            is_app: app,
            instances: if app && main_exe(&args) { 1 } else { 0 },
            group: None,
        });
    }
    // Mark duplicates: rows with the same name, or an app open more than once.
    let mut counts: HashMap<String, u32> = HashMap::new();
    for u in &units {
        *counts.entry(u.name.to_lowercase()).or_default() += 1;
    }
    for u in &mut units {
        u.instances = u.instances.max(1);
        let key = u.name.to_lowercase();
        if counts[&key] > 1 || u.instances > 1 {
            u.group = Some(key);
        }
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
    let cwd = cwd_of(pid).context("couldn't find which folder it was started in")?;
    let (tool, targs) = move_command(args.trim(), Some(&cwd)).context(
        "mc can't tell how to start this on the worker (it moves pnpm/npm/yarn/bun scripts and next, vite, astro, vitest, jest, playwright, tsc, eslint, tsx)",
    )?;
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

/// Stop a process tree (children first) and wait up to 10 s for it to
/// release its ports; SIGKILL whatever is left.
pub fn stop_tree(pid: u32) {
    let tree = descendants(pid);
    for p in tree.iter().rev() {
        // SAFETY: plain syscall.
        unsafe { libc::kill(*p as libc::pid_t, libc::SIGTERM) };
    }
    for _ in 0..50 {
        let alive = tree
            .iter()
            // SAFETY: signal 0 only checks the process exists.
            .any(|p| unsafe { libc::kill(*p as libc::pid_t, 0) } == 0);
        if !alive || listening_ports(&tree).is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    for p in &tree {
        // SAFETY: plain syscall; harmless if already gone.
        unsafe { libc::kill(*p as libc::pid_t, libc::SIGKILL) };
    }
}

/// A move in progress, recorded so a crash of the mover can be noticed and
/// undone on the next launch of mc ui / Studio.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
pub struct ActiveMove {
    /// The background `mc auto` process carrying the job and its tunnels.
    pub mover: u32,
    pub tool: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub ports: Vec<u16>,
    pub at: u64,
}

fn moves_file() -> PathBuf {
    mc_security::default_home().join("moves.json")
}

fn load_moves() -> Vec<ActiveMove> {
    std::fs::read(moves_file())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_moves(v: &[ActiveMove]) {
    let f = moves_file();
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(f, serde_json::to_vec_pretty(v).unwrap_or_default());
}

pub fn record_move(m: ActiveMove) {
    let mut v = load_moves();
    v.retain(|x| x.mover != m.mover);
    v.push(m);
    save_moves(&v);
}

/// Drop an interrupted move without restarting it.
pub fn dismiss_move(mover: u32) {
    forget_move(mover)
}

pub fn forget_move(mover: u32) {
    let mut v = load_moves();
    v.retain(|x| x.mover != mover);
    save_moves(&v);
}

fn mc_alive(pid: u32) -> bool {
    // SAFETY: signal 0 only checks the process exists.
    let exists = unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
    exists && args_of(pid).contains("mc")
}

/// Moves whose background process died without finishing or rolling back
/// (force-quit, crash): the job runs nowhere until restarted.
pub fn interrupted_moves() -> Vec<ActiveMove> {
    load_moves()
        .into_iter()
        .filter(|m| !mc_alive(m.mover))
        .collect()
}

/// Start an interrupted move's command again on this Mac, detached.
pub fn restart_here(mover: u32) -> Result<String> {
    use std::os::unix::process::CommandExt;
    let m = load_moves()
        .into_iter()
        .find(|m| m.mover == mover)
        .context("that move isn't recorded any more")?;
    let log = mc_security::default_home()
        .join("logs")
        .join(format!("restart-{}.log", m.mover));
    if let Some(d) = log.parent() {
        std::fs::create_dir_all(d)?;
    }
    let f = std::fs::File::create(&log)?;
    let tool = crate::auto::real_tool(&m.tool).unwrap_or_else(|_| PathBuf::from(&m.tool));
    let mut cmd = Command::new(tool);
    cmd.args(&m.args)
        .current_dir(&m.cwd)
        .env("MC_LOCAL", "1")
        .stdin(std::process::Stdio::null())
        .stdout(f.try_clone()?)
        .stderr(f);
    // SAFETY: setsid in the child only.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn()
        .with_context(|| format!("starting {} in {}", m.tool, m.cwd.display()))?;
    forget_move(mover);
    Ok(format!(
        "Started `{} {}` on this Mac again (log: {})",
        m.tool,
        m.args.join(" "),
        log.display()
    ))
}

/// Stop a unit here and restart it on the worker in the background.
pub fn execute_move(plan: &MovePlan) -> Result<()> {
    use std::os::unix::process::CommandExt;
    // The local copy is stopped by the mover itself, only once it has
    // reached the worker. If this process (mc ui, Studio) quits mid-move,
    // nothing is left half done.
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
        .env("MC_MOVE", "1")
        .env("MC_MOVE_STOP", plan.pid.to_string())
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
    fn kill_unit_ends_trees_and_forces_when_asked() {
        let mut c = Command::new("sh")
            .args(["-c", "sleep 30 & sleep 30"])
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let m = kill_unit(c.id(), false).unwrap();
        assert!(m.starts_with("Ended"), "{m}");
        let _ = c.wait();

        let mut c = Command::new("perl")
            .args(["-e", "$SIG{TERM}='IGNORE'; sleep 30"])
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let m = kill_unit(c.id(), false).unwrap();
        assert!(m.contains("still running"), "{m}");
        let m = kill_unit(c.id(), true).unwrap();
        assert!(m.starts_with("Force") || m.starts_with("Ended"), "{m}");
        let _ = c.wait();
        assert!(kill_unit(1, true).is_err());
    }

    #[test]
    fn runtimes_get_readable_names() {
        let n = |a: &str| friendly_name(a, Some("web"));
        assert_eq!(
            n("node /x/node_modules/.bin/next dev").as_deref(),
            Some("next dev – web")
        );
        assert_eq!(
            n("node /Users/m/.npm/_npx/1/node_modules/@convex-dev/mcp-server/dist/index.js")
                .as_deref(),
            Some("convex-dev/mcp-server (MCP server)")
        );
        assert_eq!(
            n("node /Applications/Cursor.app/x/tsserver.js --serverMode").as_deref(),
            Some("TypeScript language server")
        );
        assert_eq!(n("/bin/zsh -l"), None);
        assert_eq!(n("node server.js").as_deref(), Some("node server.js"));
    }

    #[test]
    fn build_daemons_are_recognised() {
        assert_eq!(
            build_daemon("/usr/bin/java -Xmx2g -cp gradle-launcher.jar org.gradle.launcher.daemon.bootstrap.GradleDaemon 8.10"),
            Some("Gradle daemon")
        );
        assert_eq!(
            build_daemon(
                "java -cp kotlin-daemon.jar org.jetbrains.kotlin.daemon.KotlinCompileDaemon"
            ),
            Some("Kotlin compile daemon")
        );
        assert_eq!(build_daemon("java -jar myserver.jar"), None);
    }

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
    fn dev_binaries_get_a_move_command() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("pnpm-lock.yaml"), "").unwrap();
        let c = move_command(
            "node /x/apps/web/node_modules/.bin/../next/dist/bin/next dev --turbo",
            Some(d.path()),
        );
        assert_eq!(
            c,
            Some((
                "pnpm".into(),
                vec!["exec".into(), "next".into(), "dev".into(), "--turbo".into()]
            ))
        );
        assert_eq!(
            move_command("/usr/local/bin/pnpm dev", Some(d.path())),
            Some(("pnpm".into(), vec!["dev".into()]))
        );
        // A process title like "next-server (v16)" can't be restarted.
        assert_eq!(move_command("next-server (v16.0.1)", Some(d.path())), None);
        assert_eq!(
            move_command("/usr/local/bin/pnpm install", Some(d.path())),
            None
        );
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

// ---- Pausing runaway processes ------------------------------------------

/// Never paused: the system, the UI and MacCluster itself.
const PROTECTED: &[&str] = &[
    "kernel_task",
    "launchd",
    "WindowServer",
    "loginwindow",
    "Finder",
    "Dock",
    "SystemUIServer",
    "ControlCenter",
    "mc",
    "mc-agent",
    "Terminal",
    "iTerm2",
    "Rex",
    "Rex Server",
    "sshd",
    "coreaudiod",
];

#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
pub struct Paused {
    pub pid: u32,
    pub name: String,
    pub pids: Vec<u32>,
    pub memory: u64,
    pub at: u64,
    /// The mc process that paused it; if that dies, it's resumed.
    #[serde(default)]
    pub owner: u32,
}

fn paused_file() -> PathBuf {
    mc_security::default_home().join("paused.json")
}

pub fn paused_list() -> Vec<Paused> {
    let list: Vec<Paused> = std::fs::read(paused_file())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    // Drop entries whose process has gone.
    list.into_iter()
        .filter(|p| unsafe { libc::kill(p.pid as libc::pid_t, 0) } == 0)
        .collect()
}

fn save_paused(list: &[Paused]) -> Result<()> {
    let f = paused_file();
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(f, serde_json::to_vec_pretty(list)?)?;
    Ok(())
}

pub fn is_app(args: &str) -> bool {
    args.contains(".app/Contents/MacOS/")
}

pub fn args_of(pid: u32) -> String {
    out("ps", &["-ww", "-o", "args=", "-p", &pid.to_string()])
        .trim()
        .to_string()
}

fn protected(pid: u32, args: &str) -> bool {
    let name = short_name(args);
    pid < 100
        || pid == std::process::id()
        || PROTECTED
            .iter()
            .any(|p| name == *p || name.starts_with(&format!("{p} ")))
}

/// Freeze a process and its children. Memory is kept, nothing is lost;
/// [`resume`] continues it exactly where it was.
pub fn pause(pid: u32, name: &str, memory: u64) -> Result<Paused> {
    let args = args_of(pid);
    if args.is_empty() {
        bail!("process {pid} is gone");
    }
    if protected(pid, &args) {
        bail!("{name} is part of the system or MacCluster and won't be paused");
    }
    let pids = descendants(pid);
    for p in &pids {
        // SAFETY: plain syscall.
        unsafe { libc::kill(*p as libc::pid_t, libc::SIGSTOP) };
    }
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let entry = Paused {
        pid,
        name: name.to_string(),
        pids,
        memory,
        at,
        owner: std::process::id(),
    };
    let mut list = paused_list();
    list.retain(|p| p.pid != pid);
    list.push(entry.clone());
    save_paused(&list)?;
    Ok(entry)
}

pub fn resume(pid: u32) -> Result<String> {
    let mut list = paused_list();
    let (pids, name) = match list.iter().find(|p| p.pid == pid) {
        Some(p) => (p.pids.clone(), p.name.clone()),
        None => (descendants(pid), short_name(&args_of(pid))),
    };
    for p in &pids {
        // SAFETY: plain syscall.
        unsafe { libc::kill(*p as libc::pid_t, libc::SIGCONT) };
    }
    list.retain(|p| p.pid != pid);
    save_paused(&list)?;
    Ok(name)
}

/// Resume everything paused by an mc process that has since died (crash,
/// force-quit), so nothing stays frozen with no one watching it.
pub fn resume_orphans() -> Vec<String> {
    let mut names = Vec::new();
    for p in paused_list() {
        if p.owner == 0 || !mc_alive(p.owner) {
            if let Ok(n) = resume(p.pid) {
                names.push(n);
            }
        }
    }
    names
}

/// Resume everything this process paused (on a clean shutdown).
pub fn resume_mine() -> Vec<String> {
    let me = std::process::id();
    paused_list()
        .into_iter()
        .filter(|p| p.owner == me)
        .filter_map(|p| resume(p.pid).ok())
        .collect()
}

/// Remembers recent memory per unit to find the fastest grower.
#[derive(Default)]
pub struct Growth {
    seen: HashMap<u32, std::collections::VecDeque<(std::time::Instant, u64)>>,
}

impl Growth {
    /// Record a sample and return units with their growth over about the
    /// last minute (bytes per minute), fastest first.
    pub fn sample(&mut self, units: &[Unit]) -> Vec<(Unit, f64)> {
        let now = std::time::Instant::now();
        let alive: std::collections::HashSet<u32> = units.iter().map(|u| u.pid).collect();
        self.seen.retain(|pid, _| alive.contains(pid));
        let mut out = Vec::new();
        for u in units {
            let h = self.seen.entry(u.pid).or_default();
            h.push_back((now, u.memory));
            while h.len() > 2 && now.duration_since(h[1].0).as_secs() >= 60 {
                h.pop_front();
            }
            if let Some(&(t0, m0)) = h.front() {
                let secs = now.duration_since(t0).as_secs_f64();
                if secs >= 15.0 {
                    out.push((u.clone(), (u.memory as f64 - m0 as f64) / secs * 60.0));
                }
            }
        }
        out.sort_by(|a, b| b.1.total_cmp(&a.1));
        out
    }
}

/// Stop an idle build daemon (SIGTERM). Refuses anything else.
pub fn stop_daemon(pid: u32) -> Result<String> {
    let args = args_of(pid);
    if args.is_empty() {
        bail!("that process has already exited");
    }
    let name = build_daemon(&args).context("only build daemons can be stopped from here")?;
    // SAFETY: plain syscall.
    if unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) } != 0 {
        bail!("couldn't stop pid {pid}");
    }
    Ok(name.to_string())
}

/// End a row from the process list: the process and everything it started.
/// SIGTERM first; with `force`, SIGKILL whatever is still running after ~5 s.
pub fn kill_unit(pid: u32, force: bool) -> Result<String> {
    let args = args_of(pid);
    if args.is_empty() {
        bail!("that process has already exited");
    }
    let name = short_name(&args);
    if protected(pid, &args) || matches!(name.as_str(), "mc" | "mc-agent") {
        bail!("{name} is part of macOS or MacCluster and can't be ended from here");
    }
    let uid = out("ps", &["-o", "uid=", "-p", &pid.to_string()]);
    // SAFETY: getuid has no preconditions.
    if uid.trim() == "0" && unsafe { libc::getuid() } != 0 {
        bail!("{name} runs as root (a system process) and can't be ended from here");
    }
    let tree = descendants(pid);
    // Children first, so parents don't respawn them.
    for p in tree.iter().rev() {
        // SAFETY: plain syscall.
        unsafe { libc::kill(*p as libc::pid_t, libc::SIGTERM) };
    }
    let alive = |pids: &[u32]| -> Vec<u32> {
        pids.iter()
            .copied()
            // SAFETY: signal 0 only checks the process exists.
            .filter(|p| unsafe { libc::kill(*p as libc::pid_t, 0) } == 0)
            .filter(|p| {
                !out("ps", &["-o", "stat=", "-p", &p.to_string()])
                    .trim()
                    .starts_with('Z')
            })
            .collect()
    };
    for _ in 0..25 {
        if alive(&tree).is_empty() {
            return Ok(format!(
                "Ended {name} ({} process{})",
                tree.len(),
                if tree.len() == 1 { "" } else { "es" }
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let left = alive(&tree);
    if !force {
        return Ok(format!(
            "{name} is still running ({} process{} didn't stop). Use Force quit to end it.",
            left.len(),
            if left.len() == 1 { "" } else { "es" }
        ));
    }
    for p in &left {
        // SAFETY: plain syscall.
        unsafe { libc::kill(*p as libc::pid_t, libc::SIGKILL) };
    }
    Ok(format!("Force quit {name}"))
}
