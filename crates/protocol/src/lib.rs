//! Wire protocol between `mc`, agents and (later) the scheduler.
//!
//! Every message is one JSON object per frame. The protocol version is sent
//! in the handshake so old and new builds can refuse each other cleanly.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRequest {
    pub job_id: Uuid,
    pub program: String,
    pub args: Vec<String>,
    /// Working directory on the worker, relative to the job workspace.
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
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
