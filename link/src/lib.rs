//! The connection to the headset: finding it, pairing with it, and its files.
pub mod files;
pub mod pair;
pub mod ssh;

pub use files::{find_song_folders, SftpStore, SongFolder};
pub use ssh::Link;

use serde::{Deserialize, Serialize};

pub const SSH_PORT: u16 = 22;
/// Valve's devkit service, which listens while Developer Mode is on.
pub const DEVKIT_PORT: u16 = 32000;

/// A paired headset. `private_key` is a secret.
#[derive(Clone, Serialize, Deserialize)]
pub struct Paired {
    pub address: String,
    #[serde(default = "ssh_port")]
    pub ssh_port: u16,
    pub user: String,
    pub private_key: String,
    /// The headset's SSH fingerprint. `None` only before the first login.
    pub host_key: Option<String>,
}

fn ssh_port() -> u16 {
    SSH_PORT
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkError {
    #[error("The headset did not answer. Check that it is on, awake and on the same network.")]
    Unreachable,
    #[error("A different device answered at the headset's address, so the connection was refused.")]
    HostKeyChanged,
    #[error("The headset no longer accepts this PC. Pair again.")]
    Rejected,
    #[error("The connection failed: {0}")]
    Failed(String),
}
