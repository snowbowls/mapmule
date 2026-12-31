//! The saved setup. It holds the private key for the headset, so only the user may read it.
use crate::{Error, Result};
use frame_link::{
    pair::{self, Approval},
    Link, LinkError, Paired,
};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub pc_folder: Option<PathBuf>,
    pub frame_folder: Option<String>,
    pub paired: Option<Paired>,
    /// A key that was sent to a headset but not confirmed yet. Reused when the user tries again.
    pending: Option<Pending>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Pending {
    private: String,
    public: String,
}

/// Moves the setup of the app's old name, in the folder beside `data`, to `data`. Never replaces.
pub fn adopt(data: &Path) -> io::Result<bool> {
    let old = data.with_file_name("app.songsync.desktop");
    if !old.join("settings.json").exists() || data.join("settings.json").exists() {
        return Ok(false);
    }
    // The settings go last, so a try that stops halfway is made again.
    for name in ["choices.json", "covers", "log.txt", "log-older.txt", "settings.json"] {
        let (from, to) = (old.join(name), data.join(name));
        if from.exists() && !to.exists() {
            fs::rename(from, to)?;
        }
    }
    Ok(true)
}

impl Settings {
    fn file(data: &Path) -> PathBuf {
        data.join("settings.json")
    }

    pub fn load(data: &Path) -> Result<Self> {
        match fs::read(Self::file(data)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| Error::Files(e.into())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(Error::Other(format!("The settings could not be read: {e}"))),
        }
    }

    pub fn save(&self, data: &Path) -> Result<()> {
        let run = || -> io::Result<()> {
            fs::create_dir_all(data)?;
            let new = data.join("settings.new");
            let mut options = fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&new)?;
            file.write_all(&serde_json::to_vec_pretty(self)?)?;
            file.sync_all()?;
            fs::rename(new, Self::file(data))
        };
        run().map_err(|e| Error::Other(format!("The settings could not be saved: {e}")))
    }

    /// Asks the headset to accept this PC. Waits while the user answers in the headset.
    pub fn pair(&mut self, data: &Path, address: &str, devkit_port: u16, ssh_port: u16) -> Result<Approval> {
        let Some(user) = pair::login_name(address, devkit_port) else { return Ok(Approval::Unreachable) };
        if self.pending.is_none() {
            let keys = pair::create_keys("mapmule").map_err(Error::Other)?;
            self.pending = Some(Pending { private: keys.private, public: keys.public });
            self.save(data)?;
        }
        let keys = self.pending.clone().expect("set above");
        let mut paired =
            Paired { address: address.into(), ssh_port, user, private_key: keys.private, host_key: None };

        // An earlier try may have been approved without us hearing about it.
        let mut link = Link::open(&paired);
        if link.is_err() {
            let approval = pair::request(address, devkit_port, &keys.public);
            if !matches!(approval, Approval::Approved | Approval::Unknown) {
                return Ok(approval);
            }
            for _ in 0..6 {
                link = Link::open(&paired);
                if link.is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            if approval == Approval::Unknown && matches!(link, Err(LinkError::Rejected)) {
                return Ok(Approval::Unknown);
            }
        }
        paired.host_key = Some(link?.host_key.clone());
        self.paired = Some(paired);
        self.frame_folder = None;
        self.pending = None;
        self.save(data)?;
        Ok(Approval::Approved)
    }
}
