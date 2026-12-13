//! `mc clean`: find and delete `node_modules` folders to free disk space.
//!
//! Never touches the pnpm content store (the "main" copy that pnpm hard-links
//! from), MacCluster's own worker workspaces, or a project something is
//! running in right now.

use anyhow::Result;
use clap::{Args, Subcommand};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Args)]
pub struct CleanArgs {
    #[command(subcommand)]
    action: CleanAction,
}

#[derive(Subcommand)]
enum CleanAction {
    /// List node_modules folders and their sizes.
    Scan {
        /// Folder to search (repeatable). Default: common code folders plus
        /// the projects of running node/pnpm processes.
        #[arg(long = "root")]
        roots: Vec<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Delete the given node_modules folders (each is re-checked first).
    Delete {
        paths: Vec<PathBuf>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Serialize, Debug, Clone)]
pub struct Item {
    pub path: String,
    /// The folder that contains this node_modules.
    pub project: String,
    pub bytes: u64,
    /// Last change to the folder, unix seconds.
    pub modified: u64,
    pub in_use: bool,
    pub in_use_by: Option<String>,
    /// "project" (next to a lockfile) or "nested" (a workspace package's own).
    pub kind: String,
}

#[derive(Serialize, Debug)]
struct Skipped {
    path: String,
    reason: String,
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Folders that must never be deleted from or searched.
fn protected_roots() -> Vec<PathBuf> {
    let h = home();
    let mut v = vec![
        h.join("Library/pnpm/store"),
        h.join(".pnpm-store"),
        h.join(".local/share/pnpm/store"),
        h.join("MacCluster/workspaces"),
        h.join(".Trash"),
    ];
    if let Ok(o) = Command::new("pnpm")
        .args(["store", "path"])
        .env("MC_LOCAL", "1")
        .output()
    {
        let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if o.status.success() && p.starts_with('/') {
            let p = PathBuf::from(p);
            // The store path ends in a version folder (…/store/v10); protect the store.
            v.push(p.parent().map(Path::to_path_buf).unwrap_or(p.clone()));
            v.push(p);
        }
    }
    if let Ok(rc) = std::fs::read_to_string(h.join(".npmrc")) {
        for line in rc.lines() {
            if let Some(d) = line.trim().strip_prefix("store-dir") {
                let d = d.trim_start_matches([' ', '=']).trim();
                let d = d.replace("~", &h.display().to_string());
                v.push(PathBuf::from(d));
            }
        }
    }
    v.into_iter()
        .map(|p| p.canonicalize().unwrap_or(p))
        .collect()
}

fn is_protected(path: &Path, protected: &[PathBuf]) -> Option<&'static str> {
    if path.components().any(|c| c.as_os_str() == ".pnpm-store") {
        return Some("inside a pnpm store");
    }
    for p in protected {
        if path.starts_with(p) {
            return Some(if p.ends_with("workspaces") {
                "a MacCluster worker workspace"
            } else {
                "inside the pnpm store (the shared copy pnpm links from)"
            });
        }
    }
    None
}

/// Size on disk via `du` (fast, counts hard links once).
fn size_of(path: &Path) -> u64 {
    Command::new("du")
        .arg("-sk")
        .arg(path)
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
        .map(|k| k * 1024)
        .unwrap_or(0)
}

/// Working folders of running JavaScript tools: cwd -> "next dev (pid 123)".
fn js_process_dirs() -> Vec<(PathBuf, String)> {
    let ps = Command::new("ps")
        .args(["-axww", "-o", "pid=,args="])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let mut out = Vec::new();
    for line in ps.lines() {
        let line = line.trim_start();
        let Some((pid, args)) = line.split_once(' ') else {
            continue;
        };
        let Ok(pid) = pid.parse::<u32>() else {
            continue;
        };
        let first = args.split_whitespace().next().unwrap_or("");
        let base = first.rsplit('/').next().unwrap_or(first);
        if !matches!(
            base,
            "node" | "bun" | "deno" | "pnpm" | "npm" | "yarn" | "npx"
        ) && !args.contains("/node_modules/")
        {
            continue;
        }
        let Some(cwd) = cwd_of(pid) else { continue };
        let what = crate::procs::friendly_name(args, None).unwrap_or_else(|| base.to_string());
        out.push((cwd, format!("{what} (pid {pid})")));
    }
    out
}

fn cwd_of(pid: u32) -> Option<PathBuf> {
    if cfg!(target_os = "linux") {
        return std::fs::read_link(format!("/proc/{pid}/cwd")).ok();
    }
    let o = Command::new("/usr/sbin/lsof")
        .args(["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .find_map(|l| l.strip_prefix('n'))
        .map(PathBuf::from)
}

fn in_use_by(project: &Path, procs: &[(PathBuf, String)]) -> Option<String> {
    // A process anywhere in the project (or the repository around it).
    let repo = crate::dev::find_root(project);
    procs
        .iter()
        .find(|(cwd, _)| {
            cwd.starts_with(project) || cwd.starts_with(&repo) && project.starts_with(&repo)
        })
        .map(|(_, w)| w.clone())
}

const LOCKFILES: &[&str] = &[
    "pnpm-lock.yaml",
    "package-lock.json",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
];

fn mtime(p: &Path) -> u64 {
    std::fs::symlink_metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn walk(
    dir: &Path,
    depth: u32,
    protected: &[PathBuf],
    seen: &mut std::collections::HashSet<PathBuf>,
    found: &mut Vec<PathBuf>,
    skipped: &mut Vec<Skipped>,
) {
    if depth > 10 || !seen.insert(dir.to_path_buf()) {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if !ft.is_dir() || ft.is_symlink() {
            continue;
        }
        let p = e.path();
        let name = e.file_name();
        let name = name.to_string_lossy();
        if let Some(why) = is_protected(&p, protected) {
            if name == "node_modules"
                || name == ".pnpm-store"
                || name == "store"
                || name == "workspaces"
            {
                skipped.push(Skipped {
                    path: p.display().to_string(),
                    reason: why.into(),
                });
            }
            continue;
        }
        if name == "node_modules" {
            found.push(p);
            continue; // never look inside
        }
        if matches!(
            name.as_ref(),
            "Library"
                | ".Trash"
                | ".git"
                | "Applications"
                | ".cache"
                | "DerivedData"
                | ".build"
                | "target"
                | "Pods"
        ) || name.ends_with(".app")
            || name.ends_with(".photoslibrary")
        {
            continue;
        }
        walk(&p, depth + 1, protected, seen, found, skipped);
    }
}

fn default_roots(procs: &[(PathBuf, String)]) -> Vec<PathBuf> {
    let h = home();
    let mut v: Vec<PathBuf> = [
        "dev",
        "Developer",
        "Projects",
        "code",
        "Code",
        "src",
        "Documents",
        "Desktop",
    ]
    .iter()
    .map(|d| h.join(d))
    .filter(|p| p.is_dir())
    .collect();
    for (cwd, _) in procs {
        v.push(crate::dev::find_root(cwd));
    }
    v
}

pub fn scan(roots: &[PathBuf]) -> (Vec<Item>, Vec<(String, String)>) {
    let protected = protected_roots();
    let procs = js_process_dirs();
    let roots = if roots.is_empty() {
        default_roots(&procs)
    } else {
        roots.to_vec()
    };
    let mut seen = std::collections::HashSet::new();
    let mut found = Vec::new();
    let mut skipped = Vec::new();
    for r in roots {
        let r = r.canonicalize().unwrap_or(r);
        if r == home() || r == Path::new("/") {
            // Too broad; the default list covers the usual places.
            skipped.push(Skipped {
                path: r.display().to_string(),
                reason: "too broad a folder to search".into(),
            });
            continue;
        }
        walk(&r, 0, &protected, &mut seen, &mut found, &mut skipped);
    }
    found.sort();
    found.dedup();
    let mut items: Vec<Item> = found
        .into_iter()
        .map(|p| {
            let project = p.parent().map(Path::to_path_buf).unwrap_or_default();
            let by = in_use_by(&project, &procs);
            let kind = if LOCKFILES.iter().any(|l| project.join(l).exists()) {
                "project"
            } else {
                "nested"
            };
            Item {
                bytes: size_of(&p),
                modified: mtime(&p),
                in_use: by.is_some(),
                in_use_by: by,
                kind: kind.into(),
                project: project.display().to_string(),
                path: p.display().to_string(),
            }
        })
        .collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.bytes));
    (
        items,
        skipped.into_iter().map(|s| (s.path, s.reason)).collect(),
    )
}

/// Why `path` may not be deleted right now, if anything.
fn refuse_reason(
    path: &Path,
    protected: &[PathBuf],
    procs: &[(PathBuf, String)],
) -> Option<String> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(_) => return Some("it no longer exists".into()),
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Some("not a real folder (a link or a file)".into());
    }
    if path.file_name().and_then(|n| n.to_str()) != Some("node_modules") {
        return Some("not a node_modules folder".into());
    }
    let canon = path.canonicalize().unwrap_or(path.to_path_buf());
    if canon
        .components()
        .filter(|c| c.as_os_str() == "node_modules")
        .count()
        > 1
    {
        return Some("inside another node_modules folder".into());
    }
    if let Some(why) = is_protected(&canon, protected) {
        return Some(why.into());
    }
    let project = canon.parent().unwrap_or(&canon);
    if let Some(by) = in_use_by(project, procs) {
        return Some(format!("in use by {by}"));
    }
    None
}

/// (deleted path, bytes) and (refused path, reason).
type DeleteResult = (Vec<(String, u64)>, Vec<(String, String)>);

pub fn delete(paths: &[PathBuf]) -> DeleteResult {
    let protected = protected_roots();
    let procs = js_process_dirs();
    let mut deleted = Vec::new();
    let mut refused = Vec::new();
    for p in paths {
        if let Some(why) = refuse_reason(p, &protected, &procs) {
            refused.push((p.display().to_string(), why));
            continue;
        }
        let bytes = size_of(p);
        match std::fs::remove_dir_all(p) {
            Ok(()) => deleted.push((p.display().to_string(), bytes)),
            Err(e) => refused.push((p.display().to_string(), format!("couldn't delete: {e}"))),
        }
    }
    (deleted, refused)
}

fn human(b: u64) -> String {
    mc_core::format_gb(b)
}

pub fn clean(args: CleanArgs) -> Result<i32> {
    match args.action {
        CleanAction::Scan { roots, json } => {
            let (items, skipped) = scan(&roots);
            let total: u64 = items.iter().map(|i| i.bytes).sum();
            if json {
                let v = serde_json::json!({
                    "items": items,
                    "total_bytes": total,
                    "skipped": skipped.iter().map(|(p, r)| serde_json::json!({"path": p, "reason": r})).collect::<Vec<_>>(),
                });
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                for i in &items {
                    println!(
                        "{:>9}  {}{}",
                        human(i.bytes),
                        i.path,
                        i.in_use_by
                            .as_ref()
                            .map(|b| format!("  (in use: {b})"))
                            .unwrap_or_default()
                    );
                }
                println!("{} in {} node_modules folders", human(total), items.len());
            }
            Ok(0)
        }
        CleanAction::Delete { paths, json } => {
            let (deleted, refused) = delete(&paths);
            let freed: u64 = deleted.iter().map(|d| d.1).sum();
            if json {
                let v = serde_json::json!({
                    "deleted": deleted.iter().map(|(p, b)| serde_json::json!({"path": p, "bytes": b})).collect::<Vec<_>>(),
                    "refused": refused.iter().map(|(p, r)| serde_json::json!({"path": p, "reason": r})).collect::<Vec<_>>(),
                    "freed_bytes": freed,
                });
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                for (p, b) in &deleted {
                    println!("deleted {p} ({})", human(*b));
                }
                for (p, r) in &refused {
                    println!("kept {p}: {r}");
                }
                println!("freed {}", human(freed));
            }
            Ok(if refused.is_empty() { 0 } else { 2 })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_deletes_only_safe_node_modules() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path().canonicalize().unwrap();
        let mk = |p: &str| {
            std::fs::create_dir_all(r.join(p)).unwrap();
            std::fs::write(r.join(p).join("f.js"), "x".repeat(5000)).unwrap();
        };
        mk("app/node_modules/react");
        std::fs::write(r.join("app/pnpm-lock.yaml"), "").unwrap();
        mk("app/packages/ui/node_modules/x");
        mk("store/.pnpm-store/v10/node_modules/y");
        mk("real/node_modules");
        std::os::unix::fs::symlink(
            r.join("real/node_modules"),
            r.join("app/packages/link_modules"),
        )
        .unwrap();
        let (items, skipped) = scan(std::slice::from_ref(&r));
        let paths: Vec<&str> = items.iter().map(|i| i.path.as_str()).collect();
        assert!(paths.iter().any(|p| p.ends_with("app/node_modules")));
        assert!(paths
            .iter()
            .any(|p| p.ends_with("app/packages/ui/node_modules")));
        assert!(
            !paths.iter().any(|p| p.contains(".pnpm-store")),
            "{paths:?}"
        );
        assert!(!paths.iter().any(|p| p.contains("react")), "never descends");
        assert!(skipped.iter().any(|s| s.0.contains(".pnpm-store")));
        let app = items
            .iter()
            .find(|i| i.path.ends_with("app/node_modules"))
            .unwrap();
        assert_eq!(app.kind, "project");

        let (deleted, refused) = delete(&[
            r.join("app/node_modules"),
            r.join("store/.pnpm-store/v10/node_modules"),
            r.join("app/packages/link_modules"),
            r.join("app/src"),
        ]);
        assert_eq!(deleted.len(), 1);
        assert!(!r.join("app/node_modules").exists());
        assert_eq!(refused.len(), 3, "{refused:?}");
        assert!(
            r.join("real/node_modules").exists(),
            "symlink target untouched"
        );
    }
}
