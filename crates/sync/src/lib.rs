//! Content-addressed project sync.
//!
//! The client (the Mac you edit on) scans a project, honouring `.gitignore`
//! but always including `.env*` files, which dev servers need. The agent keeps
//! a record of what it has written for each workspace, so it only asks for
//! changed files and only ever deletes files that sync itself created.
//! Anything the worker generates (`node_modules`, `.next`, build output) is
//! left alone.

use anyhow::{bail, Context, Result};
use base64::Engine;
use ignore::gitignore::Gitignore;
use mc_protocol::FileEntry;
use ring::digest;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Directories never synced, even without a `.gitignore`.
pub const ALWAYS_SKIP: &[&str] = &[
    ".git",
    "node_modules",
    ".next",
    ".turbo",
    ".DS_Store",
    "DerivedData",
    "target",
    ".build",
    ".pnpm-store",
    ".vercel",
];

/// Extra ignore file (gitignore syntax) for things that are tracked in git
/// but shouldn't go to the worker, such as big media or datasets.
pub const MC_IGNORE: &str = ".mcignore";

/// Largest chunk of a file sent in one message (before base64).
pub const CHUNK: usize = 4 * 1024 * 1024;

pub fn b64() -> &'static base64::engine::GeneralPurpose {
    &base64::engine::general_purpose::STANDARD
}

/// Decides which paths under a project root are synced.
pub struct Filter {
    root: PathBuf,
    /// `.gitignore` matchers, one per directory that has one.
    ignores: Vec<Gitignore>,
}

impl Filter {
    pub fn new(root: &Path) -> Result<Self> {
        let root = root
            .canonicalize()
            .with_context(|| format!("opening {}", root.display()))?;
        let mut f = Filter {
            root: root.clone(),
            ignores: Vec::new(),
        };
        f.collect_ignores(&root)?;
        Ok(f)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn collect_ignores(&mut self, dir: &Path) -> Result<()> {
        for name in [".gitignore", MC_IGNORE] {
            let gi = dir.join(name);
            if gi.is_file() {
                let (m, _err) = Gitignore::new(&gi);
                self.ignores.push(m);
            }
        }
        for entry in fs::read_dir(dir)?.flatten() {
            let p = entry.path();
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) && self.wanted(&p, true) {
                self.collect_ignores(&p)?;
            }
        }
        Ok(())
    }

    /// Reload `.gitignore` rules (call when one changes).
    pub fn reload(&mut self) -> Result<()> {
        self.ignores.clear();
        let root = self.root.clone();
        self.collect_ignores(&root)
    }

    /// Whether an absolute path under the root should be synced.
    pub fn wanted(&self, path: &Path, is_dir: bool) -> bool {
        let Ok(rel) = path.strip_prefix(&self.root) else {
            return false;
        };
        if rel.as_os_str().is_empty() {
            return true;
        }
        if rel
            .components()
            .any(|c| ALWAYS_SKIP.iter().any(|s| c.as_os_str() == *s))
        {
            return false;
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !is_dir && name.starts_with(".env") {
            return true;
        }
        !self.ignores.iter().any(|g| {
            path.starts_with(g.path()) && g.matched_path_or_any_parents(path, is_dir).is_ignore()
        })
    }

    /// Relative, `/`-separated form of an absolute path under the root.
    pub fn rel(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(&self.root).ok()?;
        let parts: Vec<&str> = rel
            .components()
            .map(|c| c.as_os_str().to_str())
            .collect::<Option<_>>()?;
        Some(parts.join("/"))
    }
}

/// List every synced file under the filter's root.
pub fn scan(filter: &Filter) -> Result<Vec<FileEntry>> {
    scan_cached(filter, None)
}

/// Like [`scan`], but reuses hashes from `cache_file` for files whose size
/// and modification time are unchanged, so repeat syncs of a big project
/// don't re-read every file.
pub fn scan_cached(filter: &Filter, cache_file: Option<&Path>) -> Result<Vec<FileEntry>> {
    scan_progress(filter, cache_file, &mut |_, _| {})
}

/// Like [`scan_cached`], calling `progress(files, bytes)` as it goes.
pub fn scan_progress(
    filter: &Filter,
    cache_file: Option<&Path>,
    progress: &mut dyn FnMut(usize, u64),
) -> Result<Vec<FileEntry>> {
    let mut cache: HashCache = cache_file
        .and_then(|p| fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut out = Vec::new();
    let mut bytes = 0u64;
    walk(
        filter,
        filter.root(),
        &mut out,
        &mut cache,
        &mut bytes,
        progress,
    )?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    if let Some(p) = cache_file {
        let keep: std::collections::BTreeSet<&str> = out.iter().map(|e| e.path.as_str()).collect();
        cache.files.retain(|k, _| keep.contains(k.as_str()));
        if let Some(dir) = p.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(p, serde_json::to_vec(&cache)?);
    }
    Ok(out)
}

#[derive(Serialize, Deserialize, Default)]
struct HashCache {
    /// path -> (size, mtime nanos, hash)
    files: BTreeMap<String, (u64, u128, String)>,
}

fn mtime_nanos(m: &fs::Metadata) -> u128 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn walk(
    filter: &Filter,
    dir: &Path,
    out: &mut Vec<FileEntry>,
    cache: &mut HashCache,
    bytes: &mut u64,
    progress: &mut dyn FnMut(usize, u64),
) -> Result<()> {
    for entry in fs::read_dir(dir)?.flatten() {
        let p = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            if filter.wanted(&p, true) {
                walk(filter, &p, out, cache, bytes, progress)?;
            }
        } else if ft.is_file() && filter.wanted(&p, false) {
            let (Some(rel), Ok(meta)) = (filter.rel(&p), fs::metadata(&p)) else {
                continue;
            };
            let (size, mtime) = (meta.len(), mtime_nanos(&meta));
            let hash = match cache.files.get(&rel) {
                Some((s, m, h)) if *s == size && *m == mtime => h.clone(),
                _ => match hash_file(&p) {
                    Ok(h) => h,
                    Err(_) => continue,
                },
            };
            cache.files.insert(rel.clone(), (size, mtime, hash.clone()));
            *bytes += size;
            progress(out.len() + 1, *bytes);
            out.push(FileEntry {
                path: rel,
                hash,
                size,
                mode: mode_of(&meta),
            });
        }
    }
    Ok(())
}

/// Short id of an exact file set: SHA-256 over every path and content hash.
pub fn snapshot_id(files: &[FileEntry]) -> String {
    let mut v: Vec<&FileEntry> = files.iter().collect();
    v.sort_by(|a, b| a.path.cmp(&b.path));
    let mut ctx = digest::Context::new(&digest::SHA256);
    for f in v {
        ctx.update(f.path.as_bytes());
        ctx.update(&[0]);
        ctx.update(f.hash.as_bytes());
        ctx.update(b"\n");
    }
    hex::encode(ctx.finish())
}

/// Describe one file, or `None` if it vanished.
pub fn entry_for(filter: &Filter, path: &Path) -> Result<Option<FileEntry>> {
    let Some(rel) = filter.rel(path) else {
        return Ok(None);
    };
    let meta = match fs::metadata(path) {
        Ok(m) if m.is_file() => m,
        _ => return Ok(None),
    };
    let Ok(hash) = hash_file(path) else {
        return Ok(None);
    };
    Ok(Some(FileEntry {
        path: rel,
        hash,
        size: meta.len(),
        mode: mode_of(&meta),
    }))
}

#[cfg(unix)]
fn mode_of(m: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o777
}
#[cfg(not(unix))]
fn mode_of(_: &fs::Metadata) -> u32 {
    0o644
}

pub fn hash_file(path: &Path) -> Result<String> {
    let mut f = fs::File::open(path)?;
    let mut ctx = digest::Context::new(&digest::SHA256);
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
    }
    Ok(hex::encode(ctx.finish()))
}

/// Read a file as base64 chunks: (data, append, last).
pub fn chunks(path: &Path) -> Result<Vec<(String, bool, bool)>> {
    let bytes = fs::read(path)?;
    if bytes.is_empty() {
        return Ok(vec![(String::new(), false, true)]);
    }
    let n = bytes.chunks(CHUNK).count();
    Ok(bytes
        .chunks(CHUNK)
        .enumerate()
        .map(|(i, c)| (b64().encode(c), i > 0, i == n - 1))
        .collect())
}

/// Workspace names become folder names on the worker.
pub fn safe_name(name: &str) -> Result<&str> {
    if name.is_empty()
        || name.len() > 128
        || name.starts_with('.')
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    {
        bail!("invalid workspace name {name:?}");
    }
    Ok(name)
}

/// Resolve a client-supplied relative path inside `root`, refusing anything
/// that could escape it.
pub fn safe_join(root: &Path, rel: &str) -> Result<PathBuf> {
    let p = Path::new(rel);
    if rel.is_empty()
        || p.is_absolute()
        || !p.components().all(|c| matches!(c, Component::Normal(_)))
    {
        bail!("refusing unsafe path {rel:?}");
    }
    Ok(root.join(p))
}

/// The agent's side: one synced workspace folder.
pub struct Workspace {
    pub root: PathBuf,
    state_path: PathBuf,
    /// path -> hash of every file sync has written.
    state: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    files: BTreeMap<String, String>,
}

impl Workspace {
    pub fn open(workspaces: &Path, name: &str) -> Result<Self> {
        let name = safe_name(name)?;
        let root = workspaces.join(name);
        fs::create_dir_all(&root)?;
        let state_path = workspaces.join(format!(".{name}.mc-sync.json"));
        let state = fs::read(&state_path)
            .ok()
            .and_then(|b| serde_json::from_slice::<State>(&b).ok())
            .unwrap_or_default()
            .files;
        Ok(Self {
            root,
            state_path,
            state,
        })
    }

    fn save(&self) -> Result<()> {
        let s = State {
            files: self.state.clone(),
        };
        fs::write(&self.state_path, serde_json::to_vec(&s)?)?;
        Ok(())
    }

    /// Compare a manifest with what we hold. Deletes files that sync wrote
    /// before and the client no longer has; returns the paths to send.
    pub fn plan(&mut self, files: &[FileEntry]) -> Result<(Vec<String>, u64)> {
        let mut need = Vec::new();
        let wanted: BTreeMap<&str, &FileEntry> =
            files.iter().map(|f| (f.path.as_str(), f)).collect();
        for f in files {
            let target = safe_join(&self.root, &f.path)?;
            let up_to_date = self.state.get(&f.path) == Some(&f.hash) && target.is_file();
            if !up_to_date {
                need.push(f.path.clone());
            }
        }
        let stale: Vec<String> = self
            .state
            .keys()
            .filter(|p| !wanted.contains_key(p.as_str()))
            .cloned()
            .collect();
        let mut deleted = 0;
        for p in stale {
            self.delete(&p)?;
            deleted += 1;
        }
        self.save()?;
        Ok((need, deleted))
    }

    /// Apply one chunk of a file. Returns true when the file is complete.
    pub fn put(
        &mut self,
        rel: &str,
        mode: u32,
        data_b64: &str,
        append: bool,
        last: bool,
    ) -> Result<bool> {
        use std::io::Write;
        let target = safe_join(&self.root, rel)?;
        let tmp = target.with_file_name(format!(
            ".{}.mc-part",
            target
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
        ));
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir)?;
        }
        let data = b64().decode(data_b64).context("bad file data")?;
        let mut f = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(&tmp)?;
        f.write_all(&data)?;
        drop(f);
        if !last {
            return Ok(false);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(mode & 0o777))?;
        }
        if target.is_dir() {
            fs::remove_dir_all(&target)?;
        }
        fs::rename(&tmp, &target)?;
        self.state.insert(rel.to_string(), hash_file(&target)?);
        Ok(true)
    }

    /// Remove a synced file, or every synced file under a folder. Files the
    /// worker created itself are never touched.
    pub fn delete(&mut self, rel: &str) -> Result<()> {
        let prefix = format!("{rel}/");
        let under: Vec<String> = self
            .state
            .keys()
            .filter(|p| p.starts_with(&prefix))
            .cloned()
            .collect();
        for p in under {
            self.delete(&p)?;
        }
        let target = safe_join(&self.root, rel)?;
        if self.state.remove(rel).is_some() && target.is_file() {
            fs::remove_file(&target)?;
        }
        // Tidy now-empty parent folders, but never the workspace root.
        let mut dir = target.parent();
        while let Some(d) = dir {
            if d == self.root || fs::remove_dir(d).is_err() {
                break;
            }
            dir = d.parent();
        }
        Ok(())
    }

    pub fn commit(&self) -> Result<()> {
        self.save()
    }

    /// Paths in `files` whose content here doesn't match the manifest.
    pub fn verify(&self, files: &[FileEntry]) -> Vec<String> {
        files
            .iter()
            .filter(|f| {
                self.state.get(&f.path) != Some(&f.hash) || !self.root.join(&f.path).is_file()
            })
            .map(|f| f.path.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, body: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    #[test]
    fn scan_honours_gitignore_but_keeps_env_files() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        write(r, ".gitignore", "dist/\n*.log\n.env*\n");
        write(r, "src/app.ts", "x");
        write(r, "dist/out.js", "x");
        write(r, "debug.log", "x");
        write(r, ".env.local", "SECRET=1");
        write(r, "node_modules/a/index.js", "x");
        write(r, "apps/web/.gitignore", "gen/\n");
        write(r, "apps/web/gen/x.ts", "x");
        write(r, "apps/web/page.tsx", "x");
        let f = Filter::new(r).unwrap();
        let paths: Vec<String> = scan(&f).unwrap().into_iter().map(|e| e.path).collect();
        assert_eq!(
            paths,
            vec![
                ".env.local",
                ".gitignore",
                "apps/web/.gitignore",
                "apps/web/page.tsx",
                "src/app.ts"
            ]
        );
    }

    #[test]
    fn mcignore_skips_tracked_files() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        write(r, ".mcignore", "media/\n");
        write(r, "media/big.mov", "x");
        write(r, "src/app.ts", "x");
        let f = Filter::new(r).unwrap();
        let paths: Vec<String> = scan(&f).unwrap().into_iter().map(|e| e.path).collect();
        assert_eq!(paths, vec![".mcignore", "src/app.ts"]);
    }

    #[test]
    fn cached_scan_matches_and_notices_edits() {
        let d = tempfile::tempdir().unwrap();
        let cache = d.path().join("cache.json");
        let proj = d.path().join("p");
        write(&proj, "a.txt", "one");
        let f = Filter::new(&proj).unwrap();
        let first = scan_cached(&f, Some(&cache)).unwrap();
        assert_eq!(first, scan(&f).unwrap());
        assert_eq!(scan_cached(&f, Some(&cache)).unwrap(), first);
        std::thread::sleep(std::time::Duration::from_millis(20));
        write(&proj, "a.txt", "two!");
        let second = scan_cached(&f, Some(&cache)).unwrap();
        assert_ne!(second[0].hash, first[0].hash);
    }

    #[test]
    fn unsafe_paths_are_refused() {
        let root = Path::new("/w");
        assert!(safe_join(root, "../etc/passwd").is_err());
        assert!(safe_join(root, "/etc/passwd").is_err());
        assert!(safe_join(root, "a/../b").is_err());
        assert!(safe_join(root, "a/b").is_ok());
        assert!(safe_name("../x").is_err());
        assert!(safe_name("Business_In_A_Box-1a2b").is_ok());
    }

    #[test]
    fn sync_round_trip_only_sends_changes_and_keeps_worker_files() {
        let src = tempfile::tempdir().unwrap();
        let ws_root = tempfile::tempdir().unwrap();
        write(src.path(), "a.txt", "one");
        write(src.path(), "dir/b.txt", "two");
        let f = Filter::new(src.path()).unwrap();

        let mut ws = Workspace::open(ws_root.path(), "proj").unwrap();
        let files = scan(&f).unwrap();
        let (need, deleted) = ws.plan(&files).unwrap();
        assert_eq!((need.len(), deleted), (2, 0));
        for p in &need {
            for (data, append, last) in chunks(&f.root().join(p)).unwrap() {
                ws.put(p, 0o644, &data, append, last).unwrap();
            }
        }
        ws.commit().unwrap();
        // The worker generates its own files; sync must leave them alone.
        write(&ws.root, "node_modules/x.js", "generated");

        // Change one file, delete another.
        write(src.path(), "a.txt", "ONE");
        fs::remove_file(src.path().join("dir/b.txt")).unwrap();
        let mut ws = Workspace::open(ws_root.path(), "proj").unwrap();
        let (need, deleted) = ws.plan(&scan(&f).unwrap()).unwrap();
        assert_eq!(need, vec!["a.txt"]);
        assert_eq!(deleted, 1);
        assert!(!ws.root.join("dir").exists(), "empty folder tidied");
        assert!(ws.root.join("node_modules/x.js").exists());
    }

    #[test]
    fn large_files_arrive_in_chunks() {
        let src = tempfile::tempdir().unwrap();
        let ws_root = tempfile::tempdir().unwrap();
        let big: String = "x".repeat(CHUNK * 2 + 10);
        write(src.path(), "big.bin", &big);
        let parts = chunks(&src.path().join("big.bin")).unwrap();
        assert_eq!(parts.len(), 3);
        let mut ws = Workspace::open(ws_root.path(), "p").unwrap();
        for (d, a, l) in parts {
            ws.put("big.bin", 0o755, &d, a, l).unwrap();
        }
        assert_eq!(fs::read_to_string(ws.root.join("big.bin")).unwrap(), big);
    }
}
