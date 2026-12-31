//! Reads one song folder.
use std::{
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    thread,
};
use crate::{
    store::{read_all, Kind, Store, SONGS},
    Result,
};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize)]
pub struct Song {
    pub folder: String,
    /// BeatSaver key, when the folder name starts with one.
    pub key: Option<String>,
    /// Hash of the info file and every beatmap file it names. Extra files do not change it.
    pub fingerprint: Option<String>,
    pub title: String,
    pub artist: String,
    pub mapper: String,
    pub size: u64,
    pub built_in: bool,
    /// The cover picture's file name, when the song has one.
    pub cover: Option<String>,
    /// Why this song cannot be synced.
    pub problem: Option<String>,
}

/// `1a2b (Title - Mapper)` gives `1a2b`.
pub fn key_of(folder: &str) -> Option<String> {
    let (key, _) = folder.split_once(" (")?;
    let hex = key.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    (hex && (1..=6).contains(&key.len())).then(|| key.to_string())
}

pub fn scan(store: &dyn Store) -> Result<Vec<Song>> {
    scan_with(store, READERS)
}

/// Songs read at once. Over Wi-Fi nearly all the time goes to waiting for answers. On a real headset
/// 58 songs took 22 s one by one, 5.2 s with 8 at once and 4.2 s with 16.
const READERS: usize = 16;
/// A bigger picture is not worth fetching for a small square.
const MAX_COVER: u64 = 5_000_000;

/// The songs come back in the order of the folder list, whichever was read first.
pub fn scan_with(store: &dyn Store, readers: usize) -> Result<Vec<Song>> {
    let entries: Vec<_> = store.list(SONGS)?.into_iter().filter(|e| e.kind != Kind::File).collect();
    let (next, failed) = (AtomicUsize::new(0), AtomicBool::new(false));
    let work = || {
        let mut done = Vec::new();
        while !failed.load(Relaxed) {
            let i = next.fetch_add(1, Relaxed);
            let Some(entry) = entries.get(i) else { break };
            let song = match entry.kind {
                Kind::Dir => read_song(store, &entry.name).inspect_err(|_| failed.store(true, Relaxed))?,
                _ => broken(&entry.name, "This is a link, not a song folder."),
            };
            done.push((i, song));
        }
        Ok(done)
    };
    let parts = thread::scope(|s| {
        let threads: Vec<_> = (0..readers.clamp(1, entries.len().max(1))).map(|_| s.spawn(work)).collect();
        threads.into_iter().map(|t| t.join().expect("reading a song does not panic")).collect::<Result<Vec<_>>>()
    })?;
    let mut songs: Vec<_> = parts.into_iter().flatten().collect();
    songs.sort_by_key(|(i, _)| *i);
    Ok(songs.into_iter().map(|(_, song)| song).collect())
}

fn broken(folder: &str, why: &str) -> Song {
    Song {
        folder: folder.into(),
        key: key_of(folder),
        fingerprint: None,
        title: folder.into(),
        artist: String::new(),
        mapper: String::new(),
        size: 0,
        built_in: false,
        cover: None,
        problem: Some(why.into()),
    }
}

/// Fails only when the device cannot be read. A bad song comes back with `problem` set.
pub fn read_song(store: &dyn Store, folder: &str) -> Result<Song> {
    let root = format!("{SONGS}/{folder}");
    let files = store.list(&root)?;
    let mut song = broken(folder, "");
    song.built_in = folder.to_lowercase().ends_with("(built in)");
    song.size = files.iter().map(|f| f.size).sum();
    let find = |name: &str| {
        files.iter().find(|f| f.kind == Kind::File && f.name == name).or_else(|| {
            files.iter().find(|f| f.kind == Kind::File && f.name.eq_ignore_ascii_case(name))
        })
    };

    let Some(info_file) = find("Info.dat") else {
        song.problem = Some("No Info.dat file in this folder.".into());
        return Ok(song);
    };
    let bytes = read_all(store, &format!("{root}/{}", info_file.name))?;
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let Ok(info) = serde_json::from_slice::<Value>(text) else {
        song.problem = Some("Info.dat is damaged.".into());
        return Ok(song);
    };

    let named = ["_coverImageFilename", "coverImageFilename"].iter().find_map(|k| info[*k].as_str());
    song.cover = named.and_then(find).filter(|f| f.size <= MAX_COVER).map(|f| f.name.clone());
    let details = Details::read(&info);
    if !details.title.is_empty() {
        song.title = details.title;
    }
    song.artist = details.artist;
    song.mapper = details.mapper;
    if details.maps.is_empty() {
        song.problem = Some("Info.dat lists no difficulties.".into());
        return Ok(song);
    }
    if let Some(missing) = details.maps.iter().chain(&details.media).find(|name| find(name).is_none()) {
        song.problem = Some(format!("Missing file: {missing}"));
        return Ok(song);
    }

    let mut hash = Sha256::new();
    let mut add = |data: &[u8]| {
        hash.update((data.len() as u64).to_le_bytes());
        hash.update(data);
    };
    add(&bytes);
    for name in &details.maps {
        let file = find(name).expect("checked above");
        add(&read_all(store, &format!("{root}/{}", file.name))?);
    }
    song.fingerprint = Some(hex(&hash.finalize()));
    song.problem = None;
    Ok(song)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

struct Details {
    title: String,
    artist: String,
    mapper: String,
    maps: Vec<String>,
    media: Vec<String>,
}

impl Details {
    /// Handles the old layout (versions 2 and 3, `_songName`) and version 4 (`song.title`).
    fn read(info: &Value) -> Self {
        let text = |v: &Value| v.as_str().unwrap_or_default().trim().to_string();
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        let mut maps = Vec::new();
        let mut push = |v: &Value| {
            let name = text(v);
            if !name.is_empty() && !maps.contains(&name) {
                maps.push(name);
            }
        };
        let (title, artist, mapper, media);
        if info["song"].is_object() {
            title = text(&info["song"]["title"]);
            artist = text(&info["song"]["author"]);
            let mut mappers: Vec<String> = Vec::new();
            push(&info["audio"]["audioDataFilename"]);
            for map in list(&info["difficultyBeatmaps"]) {
                push(&map["beatmapDataFilename"]);
                push(&map["lightshowDataFilename"]);
                for m in list(&map["beatmapAuthors"]["mappers"]) {
                    if !mappers.contains(&text(&m)) {
                        mappers.push(text(&m));
                    }
                }
            }
            mapper = mappers.join(", ");
            media = text(&info["audio"]["songFilename"]);
        } else {
            title = text(&info["_songName"]);
            artist = text(&info["_songAuthorName"]);
            mapper = text(&info["_levelAuthorName"]);
            for set in list(&info["_difficultyBeatmapSets"]) {
                for map in list(&set["_difficultyBeatmaps"]) {
                    push(&map["_beatmapFilename"]);
                }
            }
            media = text(&info["_songFilename"]);
        }
        let media = if media.is_empty() { vec![] } else { vec![media] };
        Details { title, artist, mapper, maps, media }
    }
}
