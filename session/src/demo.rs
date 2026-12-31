//! Two made-up song folders, so anyone can try the app without a headset.
use crate::{Error, Result, Session};
use std::{fs, io, path::Path};
use sync_core::store::LocalStore;

const SONGS: [(&str, &str, &str, &str, &str); 12] = [
    // key, title, artist, mapper, where: p = PC, f = Frame, d = both but different, x = damaged on PC
    ("1a01", "Paper Lanterns", "Nora Vale", "brickwise", "pf"),
    ("1a02", "Midnight Tram", "The Offcuts", "saltlamp", "pf"),
    ("1a03", "Copper Sky", "Nora Vale", "saltlamp", "p"),
    ("1a04", "Eleven Staircases", "Pocket Orchestra", "tinbird", "p"),
    ("1a05", "Loud Neighbours", "The Offcuts", "brickwise", "p"),
    ("1a06", "Two Left Feet", "Dance Committee", "tinbird", "p"),
    ("1a07", "Glass Harbour", "Pocket Orchestra", "moth", "f"),
    ("1a08", "Borrowed Thunder", "Dance Committee", "moth", "f"),
    ("1a09", "Slow Comet", "Ada Quill", "brickwise", "f"),
    ("1a0a", "Kitchen Disco", "Dance Committee", "saltlamp", "f"),
    ("1a0b", "Orbit Again", "Ada Quill", "tinbird", "d"),
    ("1a0c", "Static Garden", "The Offcuts", "moth", "x"),
];

/// Starts over with fresh songs each time. Only touches `data/demo`.
pub fn open(data: &Path) -> Result<Session> {
    let root = data.join("demo");
    let make = || -> io::Result<()> {
        if root.exists() {
            fs::remove_dir_all(&root)?;
        }
        for device in ["pc", "frame"] {
            fs::create_dir_all(root.join(device).join("CustomLevels"))?;
        }
        for (i, (key, title, artist, mapper, place)) in SONGS.into_iter().enumerate() {
            let on_pc = !place.contains('f');
            let on_frame = place.contains('f') || place == "d";
            for (device, wanted) in [("pc", on_pc || place == "pf"), ("frame", on_frame)] {
                if !wanted {
                    continue;
                }
                let at = root.join(device).join("CustomLevels").join(format!("{key} ({title} - {mapper})"));
                fs::create_dir(&at)?;
                let info = serde_json::json!({
                    "_version": "2.0.0", "_songName": title, "_songAuthorName": artist,
                    "_levelAuthorName": mapper, "_songFilename": "song.egg", "_coverImageFilename": "cover.bmp",
                    "_difficultyBeatmapSets": [{"_difficultyBeatmaps": [{"_beatmapFilename": "Expert.dat"}]}],
                });
                fs::write(at.join("Info.dat"), info.to_string())?;
                fs::write(at.join("Expert.dat"), if place == "d" { device } else { title })?;
                if key != "1a05" {
                    fs::write(at.join("cover.bmp"), cover(i))?; // one song has none, as happens
                }
                if place != "x" {
                    fs::write(at.join("song.egg"), vec![i as u8; 400_000 + i * 90_000])?;
                }
            }
        }
        Ok(())
    };
    make().map_err(|e| Error::Other(format!("The made-up songs could not be created: {e}")))?;
    let side = |device: &str| LocalStore::new(&root.join(device).join("CustomLevels"));
    Session::new(Box::new(side("pc")?), Box::new(side("frame")?), root.join("choices.json"))
}

/// A made-up record sleeve: flat shapes in three colours, as a BMP because that needs no library.
fn cover(song: usize) -> Vec<u8> {
    const SIDE: i32 = 96;
    const INKS: [[u32; 3]; 6] = [
        [0xe9dfc7, 0xc8442f, 0x23303a], [0x1f3d3a, 0xe6b34a, 0xf1ead8], [0xb9cdd3, 0x24405e, 0xe2703a],
        [0xf0c8c0, 0x7a1f3d, 0x2b2a33], [0x2d2a4a, 0xd98f9f, 0xf3ecd9], [0xdcd8ce, 0x3e6b4f, 0xe0a526],
    ];
    let [ground, first, second] = INKS[song % INKS.len()];
    let inside = |x: i32, y: i32, cx: i32, cy: i32, r: i32| (x - cx).pow(2) + (y - cy).pow(2) < r * r;
    let ink = |x: i32, y: i32| match song % 12 {
        0 if inside(x, y, 48, 44, 24) => first,
        0 if y > 72 => second,
        1 if (x + y) % 32 < 12 => first,
        1 if y > 80 => second,
        2 if y > 58 => first,
        2 if inside(x, y, 66, 58, 20) => second,
        3 if y > 95 - x / 16 * 16 => first,
        5 if inside(x, y, 34, 48, 22) => first,
        5 if inside(x, y, 64, 48, 22) => second,
        6 if x > 20 && x < 76 && y > 20 && y < 76 => if x > y { first } else { second },
        7 if (x - 48).abs() < (y - 10) / 2 && y < 84 => first,
        7 if y >= 84 => second,
        8 if inside(x, y, 70, 26, 14) => second,
        8 if (x + y - 96).abs() < 5 => first,
        9 if (x / 24 + y / 24) % 2 == 0 => first,
        9 if inside(x, y, 48, 48, 20) => second,
        10 if inside(x, y, 48, 48, 12) => second,
        10 if inside(x, y, 48, 48, 36) && !inside(x, y, 48, 48, 28) => first,
        11 if x % 16 < 5 && y > x / 2 => first,
        11 if inside(x, y, 70, 24, 13) => second,
        _ => ground,
    };
    let size = (SIDE * SIDE * 3) as u32;
    let mut out = b"BM".to_vec();
    for n in [54 + size, 0, 54, 40, SIDE as u32, SIDE as u32, 1 | 24 << 16, 0, size, 0, 0, 0, 0] {
        out.extend(n.to_le_bytes());
    }
    for y in (0..SIDE).rev() {
        for x in 0..SIDE {
            out.extend(&ink(x, y).to_le_bytes()[..3]);
        }
    }
    out
}
