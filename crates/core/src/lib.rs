//! Shared domain types used by the agent, CLI and scheduler.

pub use mc_protocol::{Arch, MachineInfo};

/// Default TCP port the agent listens on.
pub const DEFAULT_AGENT_PORT: u16 = 7420;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("protocol version mismatch: local {local}, remote {remote}")]
    VersionMismatch { local: u32, remote: u32 },
    #[error("machine {0} is not paired")]
    NotPaired(String),
}
