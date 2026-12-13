//! Auto-routing: `pnpm dev`, `npm test`, `yarn build`... start on the worker
//! instead of this Mac, so their memory never lands here in the first place.
//!
//! `mc shims install` puts tiny `pnpm`/`npm`/`yarn`/`bun` scripts first on
//! PATH that call `mc auto <tool> ...`. Anything that isn't a dev server,
//! test run or build, or any time the worker can't be reached, runs locally
//! exactly as before. `MC_LOCAL=1` always runs locally, and is set for
//! everything an auto-routed (or locally run) command starts, so nested
//! calls never bounce between Macs.

use crate::dev::{self, DevArgs};
use anyhow::{bail, Context, Result};
use mc_security::TrustStore;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const TOOLS: &[&str] = &["pnpm", "npm", "yarn", "bun", "xcodebuild", "swift"];

/// Package managers: the worker installs dependencies before running.
const PACKAGE_MANAGERS: &[&str] = &["pnpm", "npm", "yarn", "bun"];

#[derive(Debug, PartialEq)]
pub enum Route {
    /// Long-running server: forward these ports.
    Dev(Vec<u16>),
    /// Finite job (tests, build, lint): run, stream, exit.
    Job,
    Local,
}

/// Decide what to do with `tool args...`.
pub fn classify(tool: &str, args: &[String], cwd: &Path) -> Route {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    // The script or binary being run.
    let (kind, rest): (&str, &[&str]) = match (tool, a.as_slice()) {
        (_, ["run" | "run-script", s, rest @ ..]) => (s, rest),
        ("npm", [s @ ("test" | "start" | "t"), rest @ ..]) => (s, rest),
        ("npm", ["exec", bin, rest @ ..]) => return classify_bin(bin, rest, cwd),
        ("npm", _) => return Route::Local,
        ("bun", ["test", rest @ ..]) => ("test", rest),
        ("bun", _) => return Route::Local,
        // Test runs only: builds and archives produce an app this Mac needs.
        ("xcodebuild", _)
            if a.iter()
                .any(|x| matches!(*x, "test" | "test-without-building" | "build-for-testing")) =>
        {
            return Route::Job
        }
        ("xcodebuild", _) => return Route::Local,
        ("swift", ["test", ..]) => return Route::Job,
        ("swift", _) => return Route::Local,
        ("pnpm" | "yarn", ["exec" | "dlx", bin, rest @ ..]) => return classify_bin(bin, rest, cwd),
        ("pnpm" | "yarn", [s, rest @ ..]) if !s.starts_with('-') && !is_pm_command(s) => (s, rest),
        _ => return Route::Local,
    };
    classify_script(kind, rest, cwd)
}

fn is_pm_command(s: &str) -> bool {
    matches!(
        s,
        "install"
            | "i"
            | "add"
            | "remove"
            | "rm"
            | "update"
            | "up"
            | "upgrade"
            | "link"
            | "unlink"
            | "outdated"
            | "why"
            | "list"
            | "ls"
            | "store"
            | "config"
            | "init"
            | "create"
            | "publish"
            | "pack"
            | "audit"
            | "env"
            | "setup"
            | "import"
            | "rebuild"
            | "prune"
            | "dedupe"
            | "patch"
            | "patch-commit"
            | "fetch"
            | "approve-builds"
            | "info"
            | "view"
            | "whoami"
            | "login"
            | "logout"
            | "cache"
            | "workspaces"
            | "workspace"
            | "dlx"
            | "exec"
            | "node"
            | "bin"
            | "root"
    )
}

fn classify_bin(bin: &str, rest: &[&str], cwd: &Path) -> Route {
    match bin {
        "vitest" | "jest" | "playwright" | "tsc" | "eslint" | "tsx"
            if rest.contains(&"--watch") || rest.contains(&"-w") =>
        {
            Route::Dev(vec![])
        }
        "vitest" | "jest" | "playwright" | "tsc" | "eslint" => Route::Job,
        "next" | "vite" | "astro" => match rest.first() {
            Some(&"build") | Some(&"lint") => Route::Job,
            Some(&"dev") | None => {
                Route::Dev(ports_for(&format!("{bin} {}", rest.join(" ")), rest, cwd))
            }
            _ => Route::Local,
        },
        _ => Route::Local,
    }
}

fn classify_script(script: &str, rest: &[&str], cwd: &Path) -> Route {
    let s = script.to_ascii_lowercase();
    let body = script_body(cwd, script).unwrap_or_default();
    if s.starts_with("dev") || s == "start" || s.starts_with("storybook") || s.starts_with("watch")
    {
        Route::Dev(ports_for(&body, rest, cwd))
    } else if s == "t"
        || [
            "test",
            "build",
            "lint",
            "typecheck",
            "type-check",
            "check",
            "e2e",
            "tsc",
        ]
        .iter()
        .any(|p| s.starts_with(p))
    {
        Route::Job
    } else {
        Route::Local
    }
}

/// The command a package.json script runs, if we can find it.
fn script_body(cwd: &Path, script: &str) -> Option<String> {
    let pkg: serde_json::Value =
        serde_json::from_slice(&std::fs::read(cwd.join("package.json")).ok()?).ok()?;
    pkg.get("scripts")?
        .get(script)?
        .as_str()
        .map(str::to_string)
}

/// Ports a dev server will listen on: `$MC_PORTS`, an explicit `--port`,
/// or the usual default for the tool in the script.
fn ports_for(body: &str, rest: &[&str], _cwd: &Path) -> Vec<u16> {
    if let Ok(p) = std::env::var("MC_PORTS") {
        return p.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    }
    let words: Vec<&str> = body
        .split_whitespace()
        .chain(rest.iter().copied())
        .collect();
    for (i, w) in words.iter().enumerate() {
        if let Some(v) = w.strip_prefix("--port=").or_else(|| w.strip_prefix("-p=")) {
            if let Ok(p) = v.parse() {
                return vec![p];
            }
        }
        if (*w == "--port" || *w == "-p") && i + 1 < words.len() {
            if let Ok(p) = words[i + 1].parse() {
                return vec![p];
            }
        }
    }
    let has = |t: &str| {
        body.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .any(|w| w == t)
    };
    if has("vite") {
        vec![5173]
    } else if has("astro") {
        vec![4321]
    } else if has("storybook") {
        vec![6006]
    } else if has("remix") || has("react-router") {
        vec![5173]
    } else {
        vec![3000] // Next.js, Express and most others
    }
}

pub fn shim_dir() -> PathBuf {
    dirs_home().join(".maccluster").join("shims")
}

fn dirs_home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// The real `tool` on PATH, skipping our shims.
pub(crate) fn real_tool(tool: &str) -> Result<PathBuf> {
    let shims = shim_dir();
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path) {
        if dir == shims {
            continue;
        }
        let cand = dir.join(tool);
        if is_executable(&cand) {
            return Ok(cand);
        }
    }
    bail!("{tool} isn't installed on this Mac")
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Replace this process with the local tool.
fn exec_local(tool: &str, args: &[String]) -> Result<i32> {
    use std::os::unix::process::CommandExt;
    let real = real_tool(tool)?;
    let err = std::process::Command::new(&real)
        .args(args)
        .env("MC_LOCAL", "1")
        .exec();
    Err(err).with_context(|| format!("running {}", real.display()))
}

/// Can we reach a paired worker quickly? Uses its last known address.
async fn worker_reachable(home: &Path) -> Option<String> {
    let trust = TrustStore::load(home).ok()?;
    let w = match trust.workers.as_slice() {
        [only] => only.clone(),
        _ => {
            let name = std::env::var("MC_ON").ok()?;
            trust.worker_by_name(&name)?.clone()
        }
    };
    let addr: SocketAddr = w.address.as_deref()?.parse().ok()?;
    match tokio::time::timeout(
        Duration::from_millis(800),
        mc_transport::session::connect_tcp(addr),
    )
    .await
    {
        // Closed straight away; the agent treats a connection that ends
        // before TLS as a reachability check and doesn't log it.
        Ok(Ok(_)) => Some(w.name),
        _ => None,
    }
}

pub async fn auto(home: &Path, tool: String, args: Vec<String>) -> Result<i32> {
    if !TOOLS.contains(&tool.as_str()) {
        bail!("mc auto supports {}", TOOLS.join(", "));
    }
    let local = std::env::var_os("MC_LOCAL").is_some_and(|v| !v.is_empty() && v != "0");
    let cwd = std::env::current_dir()?;
    let route = if local {
        Route::Local
    } else {
        classify(&tool, &args, &cwd)
    };
    if route == Route::Local {
        return exec_local(&tool, &args);
    }
    // Started by "Move to worker". The local copy (MC_MOVE_STOP) keeps
    // running until the worker is confirmed, so a move that fails early
    // changes nothing; one that fails later restarts it here.
    let moving = std::env::var_os("MC_MOVE").is_some();
    let stop_pid: Option<u32> = std::env::var("MC_MOVE_STOP")
        .ok()
        .and_then(|p| p.parse().ok());
    // Older callers stopped the local copy before starting us.
    let restart_on_fail = stop_pid.is_none();
    let worker = match worker_reachable(home).await {
        Some(w) => w,
        None if moving => {
            // The saved address can go stale; try Bonjour too.
            let on = std::env::var("MC_ON").ok();
            match tokio::time::timeout(Duration::from_secs(10), crate::open_paired(home, on)).await
            {
                Ok(Ok(w)) => w.session.server.name.clone(),
                Ok(Err(e)) => return move_failed(&tool, &args, &format!("{e:#}"), restart_on_fail),
                Err(_) => {
                    return move_failed(
                        &tool,
                        &args,
                        "the worker didn't answer in 10 s",
                        restart_on_fail,
                    )
                }
            }
        }
        None => {
            eprintln!("mc: worker not reachable, running {tool} here");
            return exec_local(&tool, &args);
        }
    };
    // Xcode and SwiftPM builds depend on the worker's CPU and toolchain:
    // check it can really run this, and run here with a reason if not.
    if matches!(tool.as_str(), "xcodebuild" | "swift") {
        let on = Some(worker.clone());
        let info = match tokio::time::timeout(Duration::from_secs(10), crate::open_paired(home, on))
            .await
        {
            Ok(Ok(w)) => w.session.server.clone(),
            _ => {
                eprintln!("mc: running here: couldn't reach {worker} to check its Xcode");
                return exec_local(&tool, &args);
            }
        };
        let local = mc_core::local_machine("here");
        if let Some(reason) = preflight(&tool, &args, &cwd, &local, &info) {
            eprintln!("mc: running here: {reason}");
            return exec_local(&tool, &args);
        }
    }
    let mut env = vec!["MC_LOCAL=1".to_string(), "FORCE_COLOR=1".into()];
    let (command, shown) = if PACKAGE_MANAGERS.contains(&tool.as_str()) {
        let install = match tool.as_str() {
            "pnpm" => "pnpm install --prefer-offline",
            "npm" => "npm install --prefer-offline --no-audit --no-fund",
            "yarn" => "yarn install",
            _ => "bun install",
        };
        // Install quietly (fast when nothing changed), then hand over to the tool.
        let script = format!(
            "echo \"mc: checking dependencies on $(hostname -s)...\" >&2; \
             {install} >\"${{TMPDIR:-/tmp}}/mc-install.log\" 2>&1 || {{ cat \"${{TMPDIR:-/tmp}}/mc-install.log\" >&2; exit 1; }}; \
             echo \"mc: dependencies ready, starting {tool}\" >&2; \
             exec {tool} \"$@\""
        );
        let mut command = vec!["sh".to_string(), "-c".into(), script, "mc".into()];
        command.extend(args.clone());
        (command, 4)
    } else {
        // Xcode and SwiftPM: pass test settings through (xcodebuild only
        // hands TEST_RUNNER_* variables to the tests).
        env.extend(std::env::vars().filter_map(|(k, v)| {
            (k.starts_with("TEST_RUNNER_") || k.starts_with("SIMCTL_CHILD_"))
                .then(|| format!("{k}={v}"))
        }));
        if tool == "xcodebuild" {
            (xcodebuild_command(&args), 0)
        } else {
            let mut command = vec![tool.clone()];
            command.extend(args.clone());
            (command, 1)
        }
    };
    let (ports, no_watch) = match &route {
        Route::Dev(p) => (p.iter().map(u16::to_string).collect(), false),
        _ => (vec![], true),
    };
    eprintln!(
        "mc: running `{tool} {}` on {worker}{} (MC_LOCAL=1 to run here)",
        if shown == 0 {
            args.join(" ")
        } else {
            command[shown..].join(" ")
        },
        if ports.is_empty() {
            String::new()
        } else {
            format!(", forwarding port {}", ports.join(", "))
        }
    );
    if moving {
        if let Some(pid) = stop_pid {
            eprintln!("mc: {worker} is ready; stopping the copy on this Mac (pid {pid})");
            tokio::task::spawn_blocking(move || crate::procs::stop_tree(pid)).await?;
        }
        crate::procs::record_move(crate::procs::ActiveMove {
            mover: std::process::id(),
            tool: tool.clone(),
            args: args.clone(),
            cwd: cwd.clone(),
            ports: std::env::var("MC_PORTS")
                .unwrap_or_default()
                .split(',')
                .filter_map(|p| p.trim().parse().ok())
                .collect(),
            at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
        });
    }
    let result = dev::dev(
        home,
        DevArgs {
            on: Some(worker),
            ports,
            root: None,
            no_watch,
            env,
            command,
        },
    )
    .await;
    if moving {
        crate::procs::forget_move(std::process::id());
    }
    match result {
        Err(e) if moving => move_failed(&tool, &args, &format!("{e:#}"), true),
        other => other,
    }
}

/// Why `tool args` can't run on `worker`, or None if it can.
pub fn preflight(
    tool: &str,
    args: &[String],
    cwd: &Path,
    local: &mc_protocol::MachineInfo,
    worker: &mc_protocol::MachineInfo,
) -> Option<String> {
    let major = |v: &Option<String>| -> Option<String> {
        v.as_deref()?
            .split('.')
            .next()
            .map(|s| s.trim().to_string())
    };
    if worker.xcode.is_none() {
        return Some(format!(
            "{} has no Xcode selected (sudo xcode-select -s /Applications/Xcode.app/Contents/Developer)",
            worker.name
        ));
    }
    if local.xcode.is_some() && major(&local.xcode) != major(&worker.xcode) {
        return Some(format!(
            "{} has Xcode {}, this Mac has Xcode {}: results could differ",
            worker.name,
            worker.xcode.as_deref().unwrap_or("?"),
            local.xcode.as_deref().unwrap_or("?")
        ));
    }
    if worker.arch == mc_protocol::Arch::X86_64 {
        // A Swift package only uses what's inside it; an Xcode project can
        // reach anything in the repository.
        let root = if tool == "swift" {
            cwd.to_path_buf()
        } else {
            dev::find_root(cwd)
        };
        let simulator = tool == "xcodebuild"
            && args.iter().any(|a| {
                a.contains("iOS Simulator")
                    || a.contains("tvOS Simulator")
                    || a.contains("watchOS Simulator")
                    || a.contains("visionOS Simulator")
            });
        let on_device = tool == "xcodebuild"
            && args
                .iter()
                .any(|a| a.starts_with("platform=iOS") && !a.contains("Simulator"));
        if on_device {
            return Some(
                "tests on a connected iPhone need the iPhone plugged into this Mac".into(),
            );
        }
        let blockers = dev::frameworks_without_x86(&root, simulator);
        if let Some(first) = blockers.first() {
            return Some(format!(
                "{} is an Intel Mac and {first}{} has no Intel build",
                worker.name,
                if blockers.len() > 1 {
                    format!(" (+{} more)", blockers.len() - 1)
                } else {
                    String::new()
                }
            ));
        }
    }
    None
}

/// `xcodebuild test` on a worker, made reliable for a Mac that isn't the
/// one you develop on:
/// - resolve packages in a separate step first (resolving and building in
///   one run can crash xcodebuild on a fresh checkout);
/// - skip the macro/plugin "trust" prompts, which can't be answered on a
///   headless worker (you already trusted them on your own Mac).
fn xcodebuild_command(args: &[String]) -> Vec<String> {
    let mut resolve = vec!["-resolvePackageDependencies".to_string()];
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if matches!(
            a.as_str(),
            "-project"
                | "-workspace"
                | "-scheme"
                | "-clonedSourcePackagesDirPath"
                | "-derivedDataPath"
        ) {
            if let Some(v) = it.next() {
                resolve.push(a.clone());
                resolve.push(v.clone());
            }
        }
    }
    let mut test: Vec<String> = args.to_vec();
    for flag in [
        "-skipMacroValidation",
        "-skipPackagePluginValidation",
        "-disableAutomaticPackageResolution",
    ] {
        if !test.iter().any(|a| a == flag) {
            test.push(flag.into());
        }
    }
    // Your signing certificate and provisioning profiles live on your own
    // Mac, so sign test builds ad hoc ("Sign to Run Locally") unless the
    // command sets signing itself.
    if !test.iter().any(|a| a.starts_with("CODE_SIGN")) {
        for setting in [
            "CODE_SIGN_STYLE=Manual",
            "CODE_SIGN_IDENTITY=-",
            "DEVELOPMENT_TEAM=",
            "PROVISIONING_PROFILE_SPECIFIER=",
        ] {
            test.push(setting.into());
        }
    }
    let q = |v: &[String]| {
        v.iter()
            .map(|a| format!("'{}'", a.replace('\'', "'\\''")))
            .collect::<Vec<_>>()
            .join(" ")
    };
    vec![
        "sh".into(),
        "-c".into(),
        format!(
            "echo 'mc: resolving Swift packages on '\"$(hostname -s)\" >&2; \
             xcodebuild {} -skipPackagePluginValidation -skipMacroValidation >\"${{TMPDIR:-/tmp}}/mc-resolve.log\" 2>&1 || {{ cat \"${{TMPDIR:-/tmp}}/mc-resolve.log\" >&2; exit 1; }}; \
             exec xcodebuild {}",
            q(&resolve),
            q(&test)
        ),
    ]
}

/// A move didn't work: explain why. If the local copy was already
/// stopped, run the tool here again; otherwise it never stopped.
fn move_failed(tool: &str, args: &[String], why: &str, restart: bool) -> Result<i32> {
    eprintln!("mc: MOVE FAILED: {why}");
    if !restart {
        eprintln!(
            "mc: nothing changed; `{tool} {}` is still running on this Mac",
            args.join(" ")
        );
        return Ok(1);
    }
    eprintln!(
        "mc: restarting `{tool} {}` on this Mac so you can keep working",
        args.join(" ")
    );
    exec_local(tool, args)
}

const MARK_BEGIN: &str = "# >>> maccluster shims >>>";

/// Shims are in place and some shell startup file puts them on PATH.
pub fn shims_installed() -> bool {
    shim_dir().join("pnpm").exists()
        && rc_files().iter().any(|rc| {
            std::fs::read_to_string(rc)
                .map(|t| t.contains(MARK_BEGIN))
                .unwrap_or(false)
        })
}
const MARK_END: &str = "# <<< maccluster shims <<<";

fn rc_files() -> Vec<PathBuf> {
    let h = dirs_home();
    let mut v = vec![h.join(".zshrc")];
    for f in [".bashrc", ".bash_profile"] {
        if h.join(f).exists() {
            v.push(h.join(f));
        }
    }
    v
}

pub fn shims_install() -> Result<i32> {
    let dir = shim_dir();
    std::fs::create_dir_all(&dir)?;
    let mc = std::env::current_exe()?.canonicalize()?;
    for t in TOOLS {
        let p = dir.join(t);
        std::fs::write(
            &p,
            format!(
                "#!/bin/sh\n# MacCluster auto-routing shim\nexec \"{}\" auto {t} \"$@\"\n",
                mc.display()
            ),
        )?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755))?;
    }
    let block = format!(
        "{MARK_BEGIN}\nexport PATH=\"{}:$PATH\"\n{MARK_END}\n",
        dir.display()
    );
    for rc in rc_files() {
        let cur = std::fs::read_to_string(&rc).unwrap_or_default();
        if !cur.contains(MARK_BEGIN) {
            let sep = if cur.is_empty() || cur.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            std::fs::write(&rc, format!("{cur}{sep}{block}"))?;
            println!("Added the shims to PATH in {}", rc.display());
        }
    }
    println!(
        "Installed shims for {} in {}.\nOpen a new terminal (or run: export PATH=\"{}:$PATH\").\n\
         From now on `pnpm dev`, `pnpm test`, `pnpm build` and friends run on your worker when it's reachable.\n\
         Run one locally with MC_LOCAL=1, or remove everything with `mc shims uninstall`.",
        TOOLS.join(", "),
        dir.display(),
        dir.display()
    );
    Ok(0)
}

pub fn shims_uninstall() -> Result<i32> {
    let _ = std::fs::remove_dir_all(shim_dir());
    for rc in rc_files() {
        if let Ok(cur) = std::fs::read_to_string(&rc) {
            if let (Some(a), Some(b)) = (cur.find(MARK_BEGIN), cur.find(MARK_END)) {
                let end = (b + MARK_END.len() + 1).min(cur.len());
                std::fs::write(&rc, format!("{}{}", &cur[..a], &cur[end..]))?;
                println!("Removed the shims from {}", rc.display());
            }
        }
    }
    println!("Shims removed. Open a new terminal.");
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(tool: &str, args: &[&str]) -> Route {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("package.json"),
            r#"{"scripts":{"dev":"next dev --turbo","dev:docs":"vite --port 4000","build":"next build","test":"vitest run","seed":"tsx seed.ts"}}"#,
        )
        .unwrap();
        classify(
            tool,
            &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            d.path(),
        )
    }

    #[test]
    fn preflight_keeps_incompatible_jobs_local() {
        let m = |arch, xcode: Option<&str>| mc_protocol::MachineInfo {
            name: "w".into(),
            arch,
            cpu_cores: 6,
            memory_bytes: 1,
            macos: None,
            xcode: xcode.map(String::from),
        };
        use mc_protocol::Arch::*;
        let d = tempfile::tempdir().unwrap();
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let local = m(Aarch64, Some("26.3 (17C529)"));
        // Fine: same Xcode, nothing arm64-only.
        assert_eq!(
            preflight(
                "swift",
                &a(&["test"]),
                d.path(),
                &local,
                &m(X86_64, Some("26.3 (17C529)"))
            ),
            None
        );
        // No Xcode on the worker.
        assert!(
            preflight("swift", &a(&["test"]), d.path(), &local, &m(X86_64, None))
                .unwrap()
                .contains("no Xcode")
        );
        // Different major Xcode.
        assert!(preflight(
            "swift",
            &a(&["test"]),
            d.path(),
            &local,
            &m(X86_64, Some("16.4 (16F6)"))
        )
        .unwrap()
        .contains("could differ"));
        // arm64-only framework on an Intel worker.
        let fw = d.path().join("Vendor/K.xcframework");
        std::fs::create_dir_all(&fw).unwrap();
        std::fs::write(
            fw.join("Info.plist"),
            "<dict><dict><string>arm64</string><string>macos</string></dict>",
        )
        .unwrap();
        let r = preflight(
            "xcodebuild",
            &a(&["test", "-destination", "platform=macOS"]),
            d.path(),
            &local,
            &m(X86_64, Some("26.3")),
        );
        assert!(r.unwrap().contains("K.xcframework"));
        // ...but fine on an Apple silicon worker.
        assert_eq!(
            preflight(
                "xcodebuild",
                &a(&["test"]),
                d.path(),
                &local,
                &m(Aarch64, Some("26.3"))
            ),
            None
        );
    }

    #[test]
    fn routes_the_heavy_commands_and_nothing_else() {
        assert_eq!(r("pnpm", &["dev"]), Route::Dev(vec![3000]));
        assert_eq!(r("pnpm", &["run", "dev:docs"]), Route::Dev(vec![4000]));
        assert_eq!(r("npm", &["run", "dev"]), Route::Dev(vec![3000]));
        assert_eq!(
            r("pnpm", &["dev", "--port", "3005"]),
            Route::Dev(vec![3005])
        );
        assert_eq!(r("pnpm", &["test"]), Route::Job);
        assert_eq!(r("npm", &["test"]), Route::Job);
        assert_eq!(r("yarn", &["build"]), Route::Job);
        assert_eq!(r("bun", &["test"]), Route::Job);
        assert_eq!(r("pnpm", &["exec", "vitest"]), Route::Job);
        assert_eq!(r("pnpm", &["install"]), Route::Local);
        assert_eq!(r("pnpm", &["add", "zod"]), Route::Local);
        assert_eq!(r("pnpm", &["seed"]), Route::Local);
        assert_eq!(r("npm", &["install"]), Route::Local);
        assert_eq!(
            r(
                "xcodebuild",
                &["test", "-scheme", "Zude", "-destination", "platform=macOS"]
            ),
            Route::Job
        );
        assert_eq!(r("xcodebuild", &["-scheme", "Zude", "build"]), Route::Local);
        assert_eq!(r("xcodebuild", &["-showsdks"]), Route::Local);
        assert_eq!(r("swift", &["test"]), Route::Job);
        let cmd = xcodebuild_command(
            &[
                "test",
                "-project",
                "zude.xcodeproj",
                "-scheme",
                "Zude",
                "-destination",
                "platform=macOS",
            ]
            .map(String::from),
        );
        assert!(cmd[2].contains(
            "xcodebuild '-resolvePackageDependencies' '-project' 'zude.xcodeproj' '-scheme' 'Zude'"
        ));
        assert!(cmd[2].contains("'platform=macOS' '-skipMacroValidation'"));
        // The script really runs both steps, with arguments intact.
        let d = tempfile::tempdir().unwrap();
        let fake = d.path().join("xcodebuild");
        std::fs::write(
            &fake,
            "#!/bin/sh\nfor a in \"$@\"; do printf '[%s]' \"$a\"; done; echo\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{}:{}", d.path().display(), std::env::var("PATH").unwrap());
        let out = std::process::Command::new(&cmd[0])
            .args(&cmd[1..])
            .env("PATH", path)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("[test][-project][zude.xcodeproj][-scheme][Zude][-destination][platform=macOS][-skipMacroValidation]"), "{stdout}");
        assert!(stdout.contains("[CODE_SIGN_IDENTITY=-]"), "{stdout}");
        assert_eq!(r("swift", &["build"]), Route::Local);
        assert_eq!(r("pnpm", &["--version"]), Route::Local);
        assert_eq!(r("bun", &["index.ts"]), Route::Local);
    }
}
