//! The sync engine. It has no UI and no network code: a device is anything that implements
//! [`store::Store`].
pub mod holding;
pub mod library;
pub mod plan;
pub mod prefs;
pub mod run;
pub mod song;
pub mod store;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Device {
    Pc,
    Frame,
}

impl Device {
    pub fn other(self) -> Device {
        match self {
            Device::Pc => Device::Frame,
            Device::Frame => Device::Pc,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {source}")]
    Io { path: String, source: std::io::Error },
    #[error("unsafe path: {0}")]
    UnsafePath(String),
    #[error("{0} already exists, so nothing was changed")]
    AlreadyExists(String),
    #[error("{0} changed since the preview, so it was skipped")]
    Changed(String),
    #[error("the copy of {0} did not match the original, so it was discarded")]
    BadCopy(String),
    #[error("{0} is not in the holding folder")]
    NotHeld(String),
    #[error("saved data could not be read: {0}")]
    Data(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
