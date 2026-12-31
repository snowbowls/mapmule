//! What the user told the tool to remember.
use crate::{Device, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs, io::Write, path::Path};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prefs {
    #[serde(default)]
    keep_off: Vec<Mark>,
    /// Only matters while `ask_first` is on.
    #[serde(default)]
    approved: Vec<Mark>,
    /// "Sync all" leaves a song alone until the user has approved it. On unless the user turned it
    /// off, so nothing is copied that nobody asked for.
    #[serde(default = "yes")]
    pub ask_first: bool,
}

fn yes() -> bool {
    true
}

impl Default for Prefs {
    fn default() -> Self {
        Self { keep_off: vec![], approved: vec![], ask_first: yes() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Mark {
    device: Device,
    /// Any one of these is enough, so the mark survives a map update or a renamed folder.
    marks: BTreeSet<String>,
}

fn devices(list: &[Mark], marks: &BTreeSet<String>) -> BTreeSet<Device> {
    list.iter().filter(|k| !k.marks.is_disjoint(marks)).map(|k| k.device).collect()
}

fn set(list: &mut Vec<Mark>, marks: &BTreeSet<String>, device: Device, on: bool) {
    list.retain(|k| k.device != device || k.marks.is_disjoint(marks));
    if on {
        list.push(Mark { device, marks: marks.clone() });
    }
}

impl Prefs {
    pub fn keep_off(&self, marks: &BTreeSet<String>) -> BTreeSet<Device> {
        devices(&self.keep_off, marks)
    }

    pub fn approved(&self, marks: &BTreeSet<String>) -> BTreeSet<Device> {
        devices(&self.approved, marks)
    }

    /// Whether the song may be copied to this device: yes, no, or nothing said yet.
    pub fn decide(&mut self, marks: &BTreeSet<String>, device: Device, may: Option<bool>) {
        set(&mut self.keep_off, marks, device, may == Some(false));
        set(&mut self.approved, marks, device, may == Some(true));
    }

    /// A missing file gives empty preferences. A damaged one is an error, because starting empty
    /// would make "sync all" copy songs the user wanted kept off.
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read(path) {
            Ok(data) => Ok(serde_json::from_slice(&data)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(crate::store::io_err(&path.display().to_string(), e)),
        }
    }

    /// Writes a new file, then swaps it in, so a crash cannot leave half a file.
    pub fn save(&self, path: &Path) -> Result<()> {
        let data = serde_json::to_vec_pretty(self)?;
        let new = path.with_extension("new");
        fs::File::create(&new)
            .and_then(|mut f| f.write_all(&data).and_then(|_| f.sync_all()))
            .and_then(|_| fs::rename(&new, path))
            .map_err(|e| crate::store::io_err(&path.display().to_string(), e))
    }
}
