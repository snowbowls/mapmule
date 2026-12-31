//! Finds song folders on this PC.
use frame_link::SongFolder;
use std::{
    fs,
    path::{Path, PathBuf},
};
use sync_core::store::SONGS;

const IN_GAME: [&str; 2] = ["Beat Saber_Data", SONGS];

/// `homes` are the folders BSManager may be in, `steam` the Steam folders.
pub fn song_folders(homes: &[PathBuf], steam: &[PathBuf]) -> Vec<SongFolder> {
    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
    for home in homes {
        let root = home.join("BSManager");
        candidates.push(("BSManager, shared maps".into(), root.join("SharedContent").join("SharedMaps").join(SONGS)));
        let mut versions: Vec<PathBuf> =
            fs::read_dir(root.join("BSInstances")).into_iter().flatten().flatten().map(|e| e.path()).collect();
        versions.sort();
        for v in versions {
            let name = v.file_name().unwrap_or_default().to_string_lossy().into_owned();
            candidates.push((format!("BSManager, {name}"), v.join(IN_GAME[0]).join(IN_GAME[1])));
        }
    }
    for library in steam.iter().flat_map(|s| steam_libraries(s)) {
        let game = library.join("steamapps").join("common").join("Beat Saber");
        candidates.push(("Steam copy".into(), game.join(IN_GAME[0]).join(IN_GAME[1])));
    }
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for (label, path) in candidates {
        let Ok(real) = fs::canonicalize(&path) else { continue };
        if !real.is_dir() || seen.contains(&real) {
            continue;
        }
        seen.push(real);
        let songs = fs::read_dir(&path).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).count();
        out.push(SongFolder { label, path: path.to_string_lossy().into_owned(), songs });
    }
    out
}

fn steam_libraries(steam: &Path) -> Vec<PathBuf> {
    let mut out = vec![steam.to_path_buf()];
    let list = fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")).unwrap_or_default();
    for line in list.lines() {
        // "path"    "D:\\SteamLibrary"
        let parts: Vec<&str> = line.trim().split('"').collect();
        if let [_, "path", _, path, _] = parts[..] {
            out.push(PathBuf::from(path.replace("\\\\", "\\")));
        }
    }
    out
}

/// Accepts the song folder itself, or the game folder that holds it.
pub fn chosen(path: &Path) -> Option<PathBuf> {
    [path.to_path_buf(), path.join(SONGS), path.join(IN_GAME[0]).join(IN_GAME[1])]
        .into_iter()
        .find(|p| p.is_dir() && p.file_name().is_some_and(|n| n == SONGS))
}
