//! The headset's song folder, seen through SFTP.
use crate::Link;
use russh_sftp::{
    client::{error::Error as SftpError, fs::File},
    protocol::{OpenFlags, StatusCode},
};
use serde::Serialize;
use std::{
    io::{self, BufReader, Read},
    sync::Arc,
};
use sync_core::{
    store::{check, check_discard, io_err, Entry, Kind, Store, SONGS},
    Error, Result,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Every read and write waits for the network, so use big pieces.
const PIECE: usize = 255 * 1024;

fn io_of(e: SftpError) -> io::Error {
    let kind = match &e {
        SftpError::Status(s) if s.status_code == StatusCode::NoSuchFile => io::ErrorKind::NotFound,
        SftpError::Status(s) if s.status_code == StatusCode::PermissionDenied => io::ErrorKind::PermissionDenied,
        SftpError::Timeout => io::ErrorKind::TimedOut,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, e.to_string())
}

fn missing(e: &SftpError) -> bool {
    io_of(e.clone()).kind() == io::ErrorKind::NotFound
}

pub struct SftpStore {
    link: Arc<Link>,
    base: String,
}

impl SftpStore {
    /// `songs` is the full path of a `CustomLevels` folder, which may be a link.
    pub fn new(link: &Arc<Link>, songs: &str) -> Result<Self> {
        let real = link
            .runtime
            .block_on(link.sftp.canonicalize(songs))
            .map_err(|e| io_err(songs, io_of(e)))?
            .to_string();
        match real.rsplit_once('/') {
            Some((base, SONGS)) if !base.is_empty() => {
                let store = Self { link: link.clone(), base: base.into() };
                store.list(SONGS)?;
                Ok(store)
            }
            _ => Err(Error::UnsafePath(songs.into())),
        }
    }

    fn at(&self, path: &str) -> Result<String> {
        check(path)?;
        Ok(format!("{}/{path}", self.base))
    }

    fn wait<T>(&self, path: &str, job: impl std::future::Future<Output = std::result::Result<T, SftpError>>) -> Result<T> {
        self.link.runtime.block_on(job).map_err(|e| io_err(path, io_of(e)))
    }
}

struct Remote<'a> {
    link: &'a Link,
    file: File,
}

impl Read for Remote<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.link.runtime.block_on(self.file.read(buf))
    }
}

impl Store for SftpStore {
    fn free(&self) -> Result<Option<u64>> {
        let info = self.wait(&self.base, self.link.sftp.fs_info(self.base.as_str()))?;
        Ok(info.map(|i| i.blocks_avail.saturating_mul(i.fragment_size)))
    }

    fn list(&self, path: &str) -> Result<Vec<Entry>> {
        let mut out = Vec::new();
        for entry in self.wait(path, self.link.sftp.read_dir(self.at(path)?))? {
            // Attributes in a listing describe a link itself, not what it points to.
            let (meta, of) = (entry.metadata(), entry.file_type());
            let kind = if of.is_file() { Kind::File } else if of.is_dir() { Kind::Dir } else { Kind::Other };
            let name = entry.file_name().to_string();
            if name == "." || name == ".." {
                continue;
            }
            out.push(Entry { name, kind, size: meta.len() });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn exists(&self, path: &str) -> Result<bool> {
        match self.link.runtime.block_on(self.link.sftp.symlink_metadata(self.at(path)?)) {
            Ok(_) => Ok(true),
            Err(e) if missing(&e) => Ok(false),
            Err(e) => Err(io_err(path, io_of(e))),
        }
    }

    fn open(&self, path: &str) -> Result<Box<dyn Read + '_>> {
        let file = self.wait(path, self.link.sftp.open(self.at(path)?))?;
        Ok(Box::new(BufReader::with_capacity(PIECE, Remote { link: &self.link, file })))
    }

    fn create(&self, path: &str, from: &mut dyn Read) -> Result<()> {
        let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
        let mut file = self.wait(path, self.link.sftp.open_with_flags(self.at(path)?, flags))?;
        let mut piece = vec![0; PIECE];
        loop {
            let n = from.read(&mut piece).map_err(|e| io_err(path, e))?;
            if n == 0 {
                break;
            }
            self.link.runtime.block_on(file.write_all(&piece[..n])).map_err(|e| io_err(path, e))?;
        }
        self.link.runtime.block_on(file.flush()).map_err(|e| io_err(path, e))?;
        self.wait(path, file.sync_all())?;
        self.link.runtime.block_on(file.close()).map_err(|e| io_err(path, e))
    }

    fn make_dirs(&self, path: &str) -> Result<()> {
        check(path)?;
        let mut so_far = String::new();
        for part in path.split('/') {
            so_far = if so_far.is_empty() { part.into() } else { format!("{so_far}/{part}") };
            if !self.exists(&so_far)? {
                self.wait(&so_far, self.link.sftp.create_dir(self.at(&so_far)?))?;
            }
        }
        Ok(())
    }

    fn rename(&self, from: &str, to: &str) -> Result<()> {
        if self.exists(to)? {
            return Err(Error::AlreadyExists(to.into()));
        }
        self.wait(from, self.link.sftp.rename(self.at(from)?, self.at(to)?))
    }

    fn discard(&self, path: &str) -> Result<()> {
        check_discard(path)?;
        if !self.exists(path)? {
            return Ok(());
        }
        for entry in self.list(path)? {
            let inner = format!("{path}/{}", entry.name);
            if entry.kind == Kind::Dir {
                self.discard(&inner)?;
            } else {
                self.wait(&inner, self.link.sftp.remove_file(self.at(&inner)?))?;
            }
        }
        self.wait(path, self.link.sftp.remove_dir(self.at(path)?))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SongFolder {
    pub label: String,
    pub path: String,
    pub songs: usize,
}

/// Looks for BSManager's and Steam's song folders under the login's home folder. Folders that
/// are links to the same place are listed once.
pub fn find_song_folders(link: &Arc<Link>) -> Result<Vec<SongFolder>> {
    let sftp = &link.sftp;
    let run = |p: &str| link.runtime.block_on(sftp.canonicalize(p)).map(|s| s.to_string());
    let home = run(".").map_err(|e| io_err("home folder", io_of(e)))?;
    let mut candidates = Vec::new();
    for root in [".local/share/BSManager", "BSManager", "Documents/BSManager"] {
        let root = format!("{home}/{root}");
        candidates.push(("BSManager, shared maps".to_string(), format!("{root}/SharedContent/SharedMaps/{SONGS}")));
        if let Ok(versions) = link.runtime.block_on(sftp.read_dir(format!("{root}/BSInstances"))) {
            for v in versions {
                let name = v.file_name().to_string();
                let path = format!("{root}/BSInstances/{name}/Beat Saber_Data/{SONGS}");
                candidates.push((format!("BSManager, {name}"), path));
            }
        }
    }
    let steam = format!("{home}/.local/share/Steam/steamapps/common/Beat Saber/Beat Saber_Data/{SONGS}");
    candidates.push(("Steam copy".into(), steam));

    let mut out: Vec<SongFolder> = Vec::new();
    for (label, path) in candidates {
        let Ok(real) = run(&path) else { continue };
        if out.iter().any(|f| f.path == real) {
            continue;
        }
        let Ok(store) = SftpStore::new(link, &real) else { continue };
        let songs = store.list(SONGS)?.iter().filter(|e| e.kind == Kind::Dir).count();
        out.push(SongFolder { label, path: real, songs });
    }
    Ok(out)
}
