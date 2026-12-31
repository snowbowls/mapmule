//! Copies one song. The game never sees a half-copied song: files go to the holding folder, are
//! read back and compared, and only then move into `CustomLevels`.
use crate::{
    plan::{windows_safe, Copy},
    song::read_song,
    store::{io_err, Kind, Store, HOLDING, SONGS},
    Error, Result,
};
use sha2::{Digest, Sha256};
use std::io::Read;

fn incoming() -> String {
    format!("{HOLDING}/incoming")
}

/// Removes what an interrupted copy left behind. Call it before a sync, never during one.
pub fn clean_up(store: &dyn Store) -> Result<()> {
    store.discard(&incoming())?;
    crate::holding::clean_up(store)
}

pub fn copy_song(from: &dyn Store, to: &dyn Store, copy: &Copy) -> Result<()> {
    let target = format!("{SONGS}/{}", copy.new_folder);
    if to.exists(&target)? {
        return Err(Error::AlreadyExists(copy.new_folder.clone()));
    }
    let source = format!("{SONGS}/{}", copy.folder);
    if !from.exists(&source)?
        || read_song(from, &copy.folder)?.fingerprint.as_ref() != Some(&copy.fingerprint)
    {
        return Err(Error::Changed(copy.folder.clone()));
    }

    let staged = format!("{}/{}", incoming(), copy.new_folder);
    to.discard(&staged)?;
    let result = copy_dir(from, &source, to, &staged, &copy.folder).and_then(|_| to.rename(&staged, &target));
    if result.is_err() {
        // The first error is the one worth showing.
        let _ = to.discard(&staged);
    }
    result
}

fn copy_dir(from: &dyn Store, source: &str, to: &dyn Store, target: &str, song: &str) -> Result<()> {
    to.make_dirs(target)?;
    for entry in from.list(source)? {
        let (a, b) = (format!("{source}/{}", entry.name), format!("{target}/{}", entry.name));
        // Renaming a file inside a song could break it, so refuse instead.
        if entry.kind == Kind::Other || windows_safe(&entry.name) != entry.name {
            return Err(Error::UnsafePath(a));
        }
        if entry.kind == Kind::Dir {
            copy_dir(from, &a, to, &b, song)?;
            continue;
        }
        let mut reader = Hashing { inner: from.open(&a)?, hash: Sha256::new() };
        to.create(&b, &mut reader)?;
        let sent = reader.hash.finalize();
        let mut back = Hashing { inner: to.open(&b)?, hash: Sha256::new() };
        std::io::copy(&mut back, &mut std::io::sink()).map_err(|e| io_err(&b, e))?;
        if sent != back.hash.finalize() {
            return Err(Error::BadCopy(song.into()));
        }
    }
    Ok(())
}

struct Hashing<'a> {
    inner: Box<dyn Read + 'a>,
    hash: Sha256,
}

impl Read for Hashing<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hash.update(&buf[..n]);
        Ok(n)
    }
}
