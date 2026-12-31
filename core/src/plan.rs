//! Decides what a sync would do. Changes nothing.
use crate::{
    library::{Row, Status},
    Device,
};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Debug, Clone)]
pub enum Choice {
    All,
    /// Row ids.
    Selected(BTreeSet<String>),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Copy {
    pub title: String,
    pub to: Device,
    pub folder: String,
    pub new_folder: String,
    pub fingerprint: String,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    KeptOff,
    /// Only for [`Choice::All`]: picking a song by hand is an answer.
    Undecided,
    Different,
    Problem,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Plan {
    pub copies: Vec<Copy>,
    /// Songs the user may have expected to be copied, and why they are not.
    pub skipped: Vec<(String, Why)>,
}

pub fn plan(rows: &[Row], choice: &Choice) -> Plan {
    let mut taken: HashMap<Device, HashSet<String>> = HashMap::new();
    for device in [Device::Pc, Device::Frame] {
        let names = rows.iter().flat_map(|r| r.on(device)).map(|s| s.folder.to_lowercase());
        taken.insert(device, names.collect());
    }
    let mut plan = Plan::default();
    for row in rows {
        if matches!(choice, Choice::Selected(ids) if !ids.contains(&row.id)) || row.built_in() {
            continue;
        }
        let from = match row.status {
            Status::Both => continue,
            Status::Different => {
                plan.skipped.push((row.id.clone(), Why::Different));
                continue;
            }
            Status::Problem => {
                plan.skipped.push((row.id.clone(), Why::Problem));
                continue;
            }
            Status::PcOnly => Device::Pc,
            Status::FrameOnly => Device::Frame,
        };
        let to = from.other();
        if row.keep_off.contains(&to) {
            plan.skipped.push((row.id.clone(), Why::KeptOff));
            continue;
        }
        if row.undecided && matches!(choice, Choice::All) {
            plan.skipped.push((row.id.clone(), Why::Undecided));
            continue;
        }
        let song = &row.on(from)[0];
        plan.copies.push(Copy {
            title: song.title.clone(),
            to,
            folder: song.folder.clone(),
            new_folder: free_name(&song.folder, taken.get_mut(&to).expect("both are set")),
            fingerprint: song.fingerprint.clone().expect("a song without a problem has one"),
            size: song.size,
        });
    }
    plan
}

fn free_name(folder: &str, taken: &mut HashSet<String>) -> String {
    let base = windows_safe(folder);
    let mut name = base.clone();
    let mut n = 2;
    while !taken.insert(name.to_lowercase()) {
        name = format!("{base} ({n})");
        n += 1;
    }
    name
}

/// Windows refuses some names that Linux allows. The same rule goes for both directions, so a
/// song has one name everywhere.
pub fn windows_safe(name: &str) -> String {
    let swapped: String =
        name.chars().map(|c| if c < ' ' || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let trimmed = swapped.trim_end_matches(['.', ' ']);
    let stem = trimmed.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let port = |p: &str| stem.strip_prefix(p).is_some_and(|n| n.len() == 1 && n != "0" && n.parse::<u8>().is_ok());
    if trimmed.is_empty() || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || port("COM") || port("LPT") {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    }
}
