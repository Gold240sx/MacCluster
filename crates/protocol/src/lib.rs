//! Wire protocol between `mc`, agents and (later) the scheduler.
//!
//! Every message is one JSON object per frame. The protocol version is sent
//! in the handshake so old and new builds can refuse each other cleanly.

use serde::{Deserialize, Serialize};
pub use uuid::Uuid;

pub const PROTOCOL_VERSION: u32 = 1;

/// CPU architecture of a machine. Jobs with native dependencies must match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    pub fn current() -> Self {
        if cfg!(target_arch = "aarch64") {
            Arch::Aarch64
        } else {
            Arch::X86_64
        }
    }
}

/// Static facts about a machine, exchanged during the handshake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineInfo {
    pub name: String,
    pub arch: Arch,
    pub cpu_cores: u32,
    pub memory_bytes: u64,
    /// macOS version, e.g. "15.6".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub macos: Option<String>,
    /// Selected Xcode, e.g. "26.3 (17C529)"; None without full Xcode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xcode: Option<String>,
}

impl MachineInfo {
    /// "Intel x86_64, macOS 15.6, Xcode 26.3 (17C529)".
    pub fn describe(&self) -> String {
        let mut s = match self.arch {
            Arch::X86_64 => "Intel x86_64".to_string(),
            Arch::Aarch64 => "Apple silicon arm64".to_string(),
        };
        if let Some(m) = &self.macos {
            s += &format!(", macOS {m}");
        }
        match &self.xcode {
            Some(x) => s += &format!(", Xcode {x}"),
            None => s += ", no Xcode",
        }
        s
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRequest {
    pub job_id: Uuid,
    /// Synced workspace to run in. When set, `cwd` is relative to it.
    #[serde(default)]
    pub workspace: Option<String>,
    pub program: String,
    pub args: Vec<String>,
    /// Working directory on the worker, relative to the job workspace.
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
}

/// Memory picture of one Mac. Bytes throughout.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryStats {
    pub total: u64,
    /// App memory (anonymous, not compressed).
    pub app: u64,
    pub wired: u64,
    /// Memory held by the compressor.
    pub compressed: u64,
    /// File cache that can be reclaimed.
    pub cached: u64,
    pub free: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    /// macOS "memory free percentage" (higher is better), if known.
    pub pressure_free_pct: Option<u8>,
    /// Bytes read back from swap since boot (cumulative).
    #[serde(default)]
    pub swapped_in: u64,
    /// Bytes written to swap since boot (cumulative).
    #[serde(default)]
    pub swapped_out: u64,
}

/// A job running on an agent, for dashboards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobStats {
    pub job_id: Uuid,
    pub client: String,
    pub program: String,
    pub workspace: Option<String>,
    /// Resident memory of the job and every process it started.
    pub memory: u64,
    pub processes: u32,
    pub running_secs: u64,
}

/// One file in a sync manifest. Paths are relative and use `/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    /// Hex SHA-256 of the contents.
    pub hash: String,
    pub size: u64,
    /// Unix permission bits.
    pub mode: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    /// First message in each direction after the TLS handshake.
    Hello {
        protocol_version: u32,
        machine: MachineInfo,
    },
    /// Client asks an agent to trust it. `proof` is an HMAC over both
    /// certificate fingerprints keyed by the agent's pairing code.
    Pair {
        proof: String,
    },
    Paired,
    /// Full list of the client's files. The agent answers with `SyncNeed`
    /// and removes files it synced earlier that are no longer listed.
    SyncManifest {
        workspace: String,
        files: Vec<FileEntry>,
    },
    SyncNeed {
        paths: Vec<String>,
    },
    /// Part of a file's contents (base64). The first part has `append`
    /// false; the file is moved into place when `last` is true.
    FilePut {
        workspace: String,
        path: String,
        mode: u32,
        data: String,
        append: bool,
        last: bool,
    },
    FileDelete {
        workspace: String,
        path: String,
    },
    /// Sent after the initial file puts; the agent answers `SyncDone`.
    SyncCommit {
        workspace: String,
    },
    SyncDone {
        written: u64,
        deleted: u64,
        /// Id of the exact file set the worker now holds.
        #[serde(default)]
        snapshot: String,
        /// Paths whose content on the worker doesn't match the manifest
        /// (edited on the client while syncing).
        #[serde(default)]
        mismatched: Vec<String>,
    },
    /// First message on a connection that should become a raw TCP tunnel
    /// to `localhost:port` on the agent's Mac.
    Forward {
        port: u16,
    },
    ForwardReady,
    /// Ask an agent for its memory and running jobs.
    Stats,
    StatsReply {
        memory: MemoryStats,
        jobs: Vec<JobStats>,
    },
    Run(RunRequest),
    Output {
        job_id: Uuid,
        stream: Stream,
        data: String,
    },
    Exit {
        job_id: Uuid,
        code: Option<i32>,
    },
    Cancel {
        job_id: Uuid,
    },
    Error {
        job_id: Option<Uuid>,
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip_as_json() {
        let id = Uuid::new_v4();
        let msgs = vec![
            Message::Run(RunRequest {
                job_id: id,
                workspace: None,
                program: "npm".into(),
                args: vec!["test".into()],
                cwd: None,
                env: vec![],
            }),
            Message::Output {
                job_id: id,
                stream: Stream::Stderr,
                data: "x\n".into(),
            },
            Message::Exit {
                job_id: id,
                code: Some(0),
            },
        ];
        for m in msgs {
            let json = serde_json::to_string(&m).unwrap();
            assert_eq!(serde_json::from_str::<Message>(&json).unwrap(), m);
        }
    }
}

/// What a Mac's agent is running for other Macs, as `mc ui` on that same
/// Mac reads it (no pairing with itself needed).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Hosting {
    /// Unix seconds when the agent wrote this.
    pub updated: u64,
    pub jobs: Vec<JobStats>,
    /// Memory all those jobs use (this Mac's pool in).
    pub pool_in: u64,
    /// Macs with jobs here.
    pub clients: Vec<String>,
}
