//! Matches the songs of both devices into one list.
use crate::{prefs::Prefs, song::Song, Device};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    PcOnly,
    FrameOnly,
    Both,
    /// Both devices have it, but the contents differ. Never copied automatically.
    Different,
    /// At least one copy is damaged. Never copied automatically.
    Problem,
}

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub id: String,
    pub status: Status,
    /// More than one entry means duplicates on that device.
    pub pc: Vec<Song>,
    pub frame: Vec<Song>,
    pub keep_off: BTreeSet<Device>,
    pub approved: BTreeSet<Device>,
    /// The user wants to be asked first, and has not answered for this song.
    pub undecided: bool,
    /// What identifies the song: its BeatSaver key and its fingerprints.
    pub marks: BTreeSet<String>,
}

impl Row {
    pub fn on(&self, device: Device) -> &[Song] {
        match device {
            Device::Pc => &self.pc,
            Device::Frame => &self.frame,
        }
    }
    pub fn any(&self) -> &Song {
        self.pc.first().or(self.frame.first()).expect("a row has a song")
    }
    /// The device a sync would copy this song to.
    pub fn missing(&self) -> Option<Device> {
        match self.status {
            Status::PcOnly => Some(Device::Frame),
            Status::FrameOnly => Some(Device::Pc),
            _ => None,
        }
    }
    pub fn built_in(&self) -> bool {
        self.pc.iter().chain(&self.frame).any(|s| s.built_in)
    }
}

/// The marks that identify a song when it is not on hand, such as in the saved preferences.
fn marks(song: &Song) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    out.extend(song.key.iter().map(|k| format!("key:{k}")));
    out.extend(song.fingerprint.iter().map(|f| format!("map:{f}")));
    if out.is_empty() {
        out.push(format!("name:{}", song.folder.to_lowercase()));
    }
    out
}

pub fn build(pc: Vec<Song>, frame: Vec<Song>, prefs: &Prefs) -> Vec<Row> {
    let songs: Vec<(Device, Song)> = pc
        .into_iter()
        .map(|s| (Device::Pc, s))
        .chain(frame.into_iter().map(|s| (Device::Frame, s)))
        .collect();

    // Songs that share a key, a fingerprint or a folder name belong to one row.
    let mut group: Vec<usize> = (0..songs.len()).collect();
    fn root(group: &mut [usize], mut i: usize) -> usize {
        while group[i] != i {
            group[i] = group[group[i]];
            i = group[i];
        }
        i
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (i, (_, song)) in songs.iter().enumerate() {
        let mut links = marks(song);
        links.push(format!("name:{}", song.folder.to_lowercase()));
        for link in links {
            let first = *seen.entry(link).or_insert(i);
            let (a, b) = (root(&mut group, first), root(&mut group, i));
            group[a.max(b)] = a.min(b);
        }
    }

    let mut rows: Vec<Row> = Vec::new();
    let mut index: HashMap<usize, usize> = HashMap::new();
    for (i, (device, song)) in songs.into_iter().enumerate() {
        let r = root(&mut group, i);
        let at = *index.entry(r).or_insert_with(|| {
            rows.push(Row {
                id: String::new(),
                status: Status::Both,
                pc: vec![],
                frame: vec![],
                keep_off: BTreeSet::new(),
                approved: BTreeSet::new(),
                undecided: false,
                marks: BTreeSet::new(),
            });
            rows.len() - 1
        });
        rows[at].marks.extend(marks(&song));
        match device {
            Device::Pc => rows[at].pc.push(song),
            Device::Frame => rows[at].frame.push(song),
        }
    }
    for row in &mut rows {
        row.id = row.marks.first().cloned().expect("a song has a mark");
        row.status = status(row);
    }
    apply(&mut rows, prefs);
    rows.sort_by_cached_key(|r| (r.any().title.to_lowercase(), r.id.clone()));
    rows
}

/// Fills in what the user decided about each song.
pub fn apply(rows: &mut [Row], prefs: &Prefs) {
    for row in rows {
        row.keep_off = prefs.keep_off(&row.marks);
        row.approved = prefs.approved(&row.marks);
        let to = row.missing();
        row.undecided = prefs.ask_first && !row.built_in() && to.is_some_and(|d| !row.keep_off.contains(&d) && !row.approved.contains(&d));
    }
}

fn status(row: &Row) -> Status {
    let prints = |songs: &[Song]| songs.iter().filter_map(|s| s.fingerprint.clone()).collect::<BTreeSet<_>>();
    if row.pc.iter().chain(&row.frame).any(|s| s.problem.is_some()) {
        Status::Problem
    } else if row.frame.is_empty() {
        Status::PcOnly
    } else if row.pc.is_empty() {
        Status::FrameOnly
    } else if prints(&row.pc).is_disjoint(&prints(&row.frame)) {
        Status::Different
    } else {
        Status::Both
    }
}
