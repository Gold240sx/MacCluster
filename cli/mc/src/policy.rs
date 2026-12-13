//! Per-process pause policy for `mc guard`, and the question it asks.
//!
//! When guard wants to pause a runaway it looks up the process here:
//! `never` (leave it alone), `always` (pause without asking) or `ask`
//! (the default). Asking goes to the dashboard/Studio when one is open
//! (they answer through `/api/pause_answer`), otherwise to a macOS dialog.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Policy {
    #[default]
    Ask,
    Always,
    Never,
}

impl std::str::FromStr for Policy {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "ask" => Ok(Policy::Ask),
            "always" => Ok(Policy::Always),
            "never" => Ok(Policy::Never),
            _ => Err(format!("unknown policy {s} (ask, always or never)")),
        }
    }
}

/// The answer to one question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Choice {
    /// Pause this time, ask again next time.
    Once,
    /// Pause now and from now on without asking.
    Always,
    /// Don't pause, and never auto-pause this app.
    Never,
    /// Don't pause this time.
    Skip,
}

impl std::str::FromStr for Choice {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "once" => Ok(Choice::Once),
            "always" => Ok(Choice::Always),
            "never" => Ok(Choice::Never),
            "skip" => Ok(Choice::Skip),
            _ => Err(format!("unknown choice {s} (once, always, never or skip)")),
        }
    }
}

/// A question guard is waiting on.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PauseRequest {
    pub id: String,
    pub pid: u32,
    /// Display name of the process or app.
    pub name: String,
    /// Policy key: the name without "(from …)".
    pub key: String,
    pub is_app: bool,
    pub memory: u64,
    /// Bytes per minute.
    pub growth_per_min: u64,
    pub reason: String,
    /// Unix seconds.
    pub at: u64,
    /// Unix seconds after which guard stops waiting (and doesn't pause).
    pub expires: u64,
    #[serde(default)]
    pub answer: Option<Choice>,
}

fn dir() -> PathBuf {
    mc_security::default_home()
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Policy key for a display name: "Cursor (from Dock)" -> "Cursor".
pub fn key_for(name: &str) -> String {
    name.split(" (from ")
        .next()
        .unwrap_or(name)
        .trim()
        .to_string()
}

pub fn describe(p: Policy) -> &'static str {
    match p {
        Policy::Ask => "ask before pausing",
        Policy::Always => "always auto-pause",
        Policy::Never => "never auto-pause",
    }
}

pub fn all() -> BTreeMap<String, Policy> {
    std::fs::read(dir().join("pause-policy.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn get(key: &str) -> Policy {
    all().get(key).copied().unwrap_or_default()
}

pub fn set(key: &str, p: Policy) -> anyhow::Result<()> {
    let mut m = all();
    if p == Policy::Ask {
        m.remove(key);
    } else {
        m.insert(key.to_string(), p);
    }
    std::fs::create_dir_all(dir())?;
    std::fs::write(
        dir().join("pause-policy.json"),
        serde_json::to_vec_pretty(&m)?,
    )?;
    Ok(())
}

fn request_file() -> PathBuf {
    dir().join("pause-request.json")
}

/// The open question, if any (and not expired).
pub fn pending() -> Option<PauseRequest> {
    let r: PauseRequest = serde_json::from_slice(&std::fs::read(request_file()).ok()?).ok()?;
    (r.answer.is_none() && r.expires > now()).then_some(r)
}

pub fn post(r: &PauseRequest) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir())?;
    std::fs::write(request_file(), serde_json::to_vec_pretty(r)?)?;
    Ok(())
}

/// Record an answer (from the dashboard or Studio).
pub fn answer(id: &str, c: Choice) -> anyhow::Result<String> {
    let mut r: PauseRequest = serde_json::from_slice(
        &std::fs::read(request_file()).map_err(|_| anyhow::anyhow!("no question is open"))?,
    )?;
    if r.id != id {
        anyhow::bail!("that question has already closed");
    }
    match c {
        Choice::Always => set(&r.key, Policy::Always)?,
        Choice::Never => set(&r.key, Policy::Never)?,
        _ => {}
    }
    r.answer = Some(c);
    std::fs::write(request_file(), serde_json::to_vec_pretty(&r)?)?;
    Ok(match c {
        Choice::Once => format!("Pausing {} this time", r.name),
        Choice::Always => format!("Pausing {}, and from now on without asking", r.name),
        Choice::Never => format!("Leaving {} running; it won't be auto-paused again", r.name),
        Choice::Skip => format!("Leaving {} running this time", r.name),
    })
}

/// Read back the answer to request `id`.
pub fn answer_of(id: &str) -> Option<Choice> {
    let r: PauseRequest = serde_json::from_slice(&std::fs::read(request_file()).ok()?).ok()?;
    (r.id == id).then_some(r.answer).flatten()
}

pub fn clear() {
    let _ = std::fs::remove_file(request_file());
}

/// The dashboard (mc ui, which Studio runs) marks itself alive here.
pub fn ui_heartbeat() {
    let _ = std::fs::create_dir_all(dir());
    let _ = std::fs::write(dir().join("ui-alive"), now().to_string());
}

pub fn ui_alive() -> bool {
    std::fs::read_to_string(dir().join("ui-alive"))
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .is_some_and(|t| now().saturating_sub(t) <= 6)
}

pub fn new_request(
    pid: u32,
    name: &str,
    is_app: bool,
    memory: u64,
    growth_per_min: u64,
    reason: &str,
    wait_secs: u64,
) -> PauseRequest {
    let at = now();
    PauseRequest {
        id: format!("{pid}-{at}"),
        pid,
        name: name.to_string(),
        key: key_for(name),
        is_app,
        memory,
        growth_per_min,
        reason: reason.to_string(),
        at,
        expires: at + wait_secs,
        answer: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_parsing() {
        assert_eq!(
            key_for("convex-dev/mcp-server (MCP server) (from Cursor)"),
            "convex-dev/mcp-server (MCP server)"
        );
        assert_eq!(key_for("Xcode"), "Xcode");
        assert_eq!("never".parse::<Policy>(), Ok(Policy::Never));
        assert_eq!("once".parse::<Choice>(), Ok(Choice::Once));
        assert!("x".parse::<Choice>().is_err());
    }
}
