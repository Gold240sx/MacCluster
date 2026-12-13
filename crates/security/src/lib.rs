//! Machine identity, pairing and the trust store.
//!
//! Every Mac has a self-signed TLS certificate. Machines trust each other by
//! pinning the SHA-256 fingerprint of that certificate, which they learn once
//! during pairing. Pairing is proven with a short code shown on the worker:
//! the client sends an HMAC of both fingerprints keyed by the code, so a
//! machine in the middle (which would see different fingerprints) cannot
//! replay it.

use anyhow::{Context, Result};
use ring::{digest, hmac, rand::SecureRandom};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Number of digits in a pairing code shown on the worker.
pub const PAIRING_CODE_DIGITS: usize = 6;
/// Wrong guesses allowed before a pairing code is replaced.
pub const MAX_PAIRING_FAILURES: u32 = 3;

/// Where MacCluster keeps its identity and trust store.
/// `MACCLUSTER_HOME` overrides the default `~/Library/Application Support/MacCluster`.
pub fn default_home() -> PathBuf {
    if let Some(p) = std::env::var_os("MACCLUSTER_HOME") {
        return PathBuf::from(p);
    }
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("MacCluster")
}

/// Hex SHA-256 of a DER certificate.
pub fn fingerprint(cert_der: &[u8]) -> String {
    hex::encode(digest::digest(&digest::SHA256, cert_der))
}

/// Short form of a fingerprint for display.
pub fn short(fp: &str) -> &str {
    &fp[..fp.len().min(16)]
}

pub struct Identity {
    pub cert_der: Vec<u8>,
    pub key_der: Vec<u8>,
    pub fingerprint: String,
}

impl Identity {
    pub fn clone_identity(&self) -> Self {
        Self {
            cert_der: self.cert_der.clone(),
            key_der: self.key_der.clone(),
            fingerprint: self.fingerprint.clone(),
        }
    }

    /// Load this machine's identity from `dir`, creating it on first use.
    pub fn load_or_create(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let cert_path = dir.join("identity.cert.der");
        let key_path = dir.join("identity.key.der");
        if !cert_path.exists() || !key_path.exists() {
            let ck = rcgen::generate_simple_self_signed(vec!["maccluster.local".to_string()])?;
            write_private(&key_path, &ck.signing_key.serialize_der())?;
            fs::write(&cert_path, ck.cert.der())?;
        }
        let cert_der = fs::read(&cert_path)?;
        let key_der = fs::read(&key_path)?;
        let fingerprint = fingerprint(&cert_der);
        Ok(Self {
            cert_der,
            key_der,
            fingerprint,
        })
    }
}

fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    opts.mode(0o600);
    opts.open(path)?.write_all(data)?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub name: String,
    pub fingerprint: String,
    /// Last address the peer was reached at, as `host:port`.
    pub address: Option<String>,
}

/// Machines this Mac trusts, split by direction.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct TrustStore {
    /// Machines allowed to run jobs on this Mac's agent.
    pub clients: Vec<Peer>,
    /// Workers this Mac can send jobs to.
    pub workers: Vec<Peer>,
}

impl TrustStore {
    pub fn path(home: &Path) -> PathBuf {
        home.join("trust.json")
    }

    pub fn load(home: &Path) -> Result<Self> {
        let p = Self::path(home);
        if !p.exists() {
            return Ok(Self::default());
        }
        serde_json::from_slice(&fs::read(&p)?).with_context(|| format!("reading {}", p.display()))
    }

    pub fn save(&self, home: &Path) -> Result<()> {
        fs::create_dir_all(home)?;
        write_private(&Self::path(home), &serde_json::to_vec_pretty(self)?)
    }

    pub fn is_client(&self, fp: &str) -> bool {
        self.clients.iter().any(|p| p.fingerprint == fp)
    }

    pub fn worker_by_fp(&self, fp: &str) -> Option<&Peer> {
        self.workers.iter().find(|p| p.fingerprint == fp)
    }

    pub fn worker_by_name(&self, name: &str) -> Option<&Peer> {
        self.workers
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// Insert or replace a peer, keyed by fingerprint and by name.
    pub fn upsert(list: &mut Vec<Peer>, peer: Peer) {
        list.retain(|p| p.fingerprint != peer.fingerprint && p.name != peer.name);
        list.push(peer);
    }
}

/// The code a worker shows so a new client can pair with it.
pub struct PairingCode {
    code: String,
    failures: u32,
}

impl PairingCode {
    pub fn generate() -> Self {
        let mut b = [0u8; 4];
        ring::rand::SystemRandom::new()
            .fill(&mut b)
            .expect("system RNG");
        let n = u32::from_le_bytes(b) % 10u32.pow(PAIRING_CODE_DIGITS as u32);
        Self {
            code: format!("{n:0width$}", width = PAIRING_CODE_DIGITS),
            failures: 0,
        }
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    /// Check a client's proof. Returns `Some(true)` on success; on failure
    /// returns `Some(false)`, or `None` once the code has been burned and
    /// replaced because of too many wrong guesses.
    pub fn check(&mut self, client_fp: &str, server_fp: &str, proof_hex: &str) -> Option<bool> {
        if verify_proof(&self.code, client_fp, server_fp, proof_hex) {
            return Some(true);
        }
        self.failures += 1;
        if self.failures >= MAX_PAIRING_FAILURES {
            *self = Self::generate();
            return None;
        }
        Some(false)
    }
}

fn pairing_message(client_fp: &str, server_fp: &str) -> Vec<u8> {
    format!("maccluster-pair-v1|{client_fp}|{server_fp}").into_bytes()
}

fn pairing_tag(code: &str, client_fp: &str, server_fp: &str) -> hmac::Tag {
    let key = hmac::Key::new(hmac::HMAC_SHA256, code.trim().as_bytes());
    hmac::sign(&key, &pairing_message(client_fp, server_fp))
}

/// Proof the client sends: HMAC-SHA256(code, client fingerprint | server fingerprint).
pub fn pairing_proof(code: &str, client_fp: &str, server_fp: &str) -> String {
    hex::encode(pairing_tag(code, client_fp, server_fp).as_ref())
}

/// Constant-time check of a pairing proof.
pub fn verify_proof(code: &str, client_fp: &str, server_fp: &str, proof_hex: &str) -> bool {
    let Ok(proof) = hex::decode(proof_hex) else {
        return false;
    };
    let key = hmac::Key::new(hmac::HMAC_SHA256, code.trim().as_bytes());
    hmac::verify(&key, &pairing_message(client_fp, server_fp), &proof).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_is_stable_across_loads() {
        let dir = tempfile::tempdir().unwrap();
        let a = Identity::load_or_create(dir.path()).unwrap();
        let b = Identity::load_or_create(dir.path()).unwrap();
        assert_eq!(a.fingerprint, b.fingerprint);
        assert_eq!(a.fingerprint.len(), 64);
    }

    #[test]
    fn proof_binds_both_fingerprints() {
        let p = pairing_proof("123456", "client", "server");
        assert!(verify_proof("123456", "client", "server", &p));
        assert!(!verify_proof("123457", "client", "server", &p));
        assert!(!verify_proof("123456", "client", "attacker", &p));
        assert!(!verify_proof("123456", "client", "server", "zz"));
    }

    #[test]
    fn code_is_replaced_after_repeated_failures() {
        let mut c = PairingCode::generate();
        let first = c.code().to_string();
        assert_eq!(c.code().len(), PAIRING_CODE_DIGITS);
        assert_eq!(c.check("c", "s", "00"), Some(false));
        assert_eq!(c.check("c", "s", "00"), Some(false));
        assert_eq!(c.check("c", "s", "00"), None);
        // A fresh code was issued; the old one no longer works.
        let p = pairing_proof(&first, "c", "s");
        if c.code() != first {
            assert_eq!(c.check("c", "s", &p), Some(false));
        }
    }

    #[test]
    fn trust_store_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let mut t = TrustStore::default();
        TrustStore::upsert(
            &mut t.workers,
            Peer {
                name: "imac".into(),
                fingerprint: "ab".into(),
                address: None,
            },
        );
        t.save(dir.path()).unwrap();
        let t2 = TrustStore::load(dir.path()).unwrap();
        assert!(t2.worker_by_name("iMac").is_some());
    }
}
