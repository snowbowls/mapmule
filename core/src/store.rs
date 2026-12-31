//! File access on one device. Paths are relative to the folder that holds `CustomLevels`, and
//! always use `/`.
use crate::{Error, Result};
use std::{
    fs, io,
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub const SONGS: &str = "CustomLevels";
/// Beside `CustomLevels`, never inside it, so the game does not load what is in here.
pub const HOLDING: &str = "MapmuleHolding";
/// What [`HOLDING`] was called before the app had its name.
pub const OLD_HOLDING: &str = "SongSyncHolding";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    /// A link or a special file. Never followed, never copied.
    Other,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
}

/// `Sync`, because a scan reads several songs at once.
pub trait Store: Sync {
    fn list(&self, path: &str) -> Result<Vec<Entry>>;
    fn exists(&self, path: &str) -> Result<bool>;
    fn open(&self, path: &str) -> Result<Box<dyn Read + '_>>;
    /// Creates a new file. Fails when it exists.
    fn create(&self, path: &str, from: &mut dyn Read) -> Result<()>;
    /// Creates the folder and its parents.
    fn make_dirs(&self, path: &str) -> Result<()>;
    /// Moves a file or folder. Fails when the target exists.
    fn rename(&self, from: &str, to: &str) -> Result<()>;
    /// Only for this tool's own temporary files. Refuses anything outside the holding folder.
    fn discard(&self, path: &str) -> Result<()>;
    /// Bytes free for new songs, or `None` when the device cannot tell.
    fn free(&self) -> Result<Option<u64>> {
        Ok(None)
    }
}

/// Checks that `path` stays inside the store.
pub fn check(path: &str) -> Result<()> {
    let bad = path.is_empty()
        || path.contains(['\\', '\0'])
        || path.split('/').any(|p| p.is_empty() || p == "." || p == "..");
    if bad { Err(Error::UnsafePath(path.into())) } else { Ok(()) }
}

pub fn check_discard(path: &str) -> Result<()> {
    check(path)?;
    if path.starts_with(&format!("{HOLDING}/")) { Ok(()) } else { Err(Error::UnsafePath(path.into())) }
}

pub fn read_all(store: &dyn Store, path: &str) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    store.open(path)?.read_to_end(&mut data).map_err(|e| io_err(path, e))?;
    Ok(data)
}

pub fn io_err(path: &str, source: io::Error) -> Error {
    Error::Io { path: path.into(), source }
}

/// A folder on this computer.
pub struct LocalStore {
    base: PathBuf,
}

impl LocalStore {
    /// `songs` is a `CustomLevels` folder. It may be a link, which is how BSManager shares maps.
    pub fn new(songs: &Path) -> Result<Self> {
        let shown = songs.display().to_string();
        let real = fs::canonicalize(songs).map_err(|e| io_err(&shown, e))?;
        match (real.is_dir(), real.file_name(), real.parent()) {
            (true, Some(name), Some(base)) if name == SONGS => Ok(Self { base: base.into() }),
            _ => Err(Error::UnsafePath(shown)),
        }
    }

    fn at(&self, path: &str) -> Result<PathBuf> {
        check(path)?;
        let mut full = self.base.clone();
        full.extend(path.split('/'));
        Ok(full)
    }
}

impl Store for LocalStore {
    fn free(&self) -> Result<Option<u64>> {
        fs4::available_space(&self.base).map(Some).map_err(|e| io_err(&self.base.display().to_string(), e))
    }

    fn list(&self, path: &str) -> Result<Vec<Entry>> {
        let full = self.at(path)?;
        let run = || -> io::Result<Vec<Entry>> {
            let mut out = Vec::new();
            for entry in fs::read_dir(&full)? {
                let entry = entry?;
                let meta = entry.metadata()?; // does not follow links
                let kind = if meta.is_file() { Kind::File } else if meta.is_dir() { Kind::Dir } else { Kind::Other };
                let name = entry.file_name().into_string().map_err(|n| {
                    io::Error::new(io::ErrorKind::InvalidData, format!("unreadable name {n:?}"))
                })?;
                out.push(Entry { name, kind, size: meta.len() });
            }
            out.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(out)
        };
        run().map_err(|e| io_err(path, e))
    }

    fn exists(&self, path: &str) -> Result<bool> {
        match fs::symlink_metadata(self.at(path)?) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(io_err(path, e)),
        }
    }

    fn open(&self, path: &str) -> Result<Box<dyn Read + '_>> {
        Ok(Box::new(fs::File::open(self.at(path)?).map_err(|e| io_err(path, e))?))
    }

    fn create(&self, path: &str, from: &mut dyn Read) -> Result<()> {
        let mut file = fs::File::create_new(self.at(path)?).map_err(|e| io_err(path, e))?;
        io::copy(from, &mut file)
            .and_then(|_| file.flush())
            .and_then(|_| file.sync_all())
            .map_err(|e| io_err(path, e))
    }

    fn make_dirs(&self, path: &str) -> Result<()> {
        fs::create_dir_all(self.at(path)?).map_err(|e| io_err(path, e))
    }

    fn rename(&self, from: &str, to: &str) -> Result<()> {
        // A rename can replace an empty folder on Linux, so check first.
        if self.exists(to)? {
            return Err(Error::AlreadyExists(to.into()));
        }
        fs::rename(self.at(from)?, self.at(to)?).map_err(|e| io_err(from, e))
    }

    fn discard(&self, path: &str) -> Result<()> {
        check_discard(path)?;
        if !self.exists(path)? {
            return Ok(());
        }
        fs::remove_dir_all(self.at(path)?).map_err(|e| io_err(path, e))
    }
}
