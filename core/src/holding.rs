//! Deleting moves a song to the holding folder. Only [`erase`] removes one for good.
use crate::{
    store::{read_all, Kind, Store, HOLDING, OLD_HOLDING, SONGS},
    Error, Result,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Held {
    pub id: String,
    pub folder: String,
    pub title: String,
    /// Seconds since 1970.
    pub deleted_at: u64,
}

fn deleted() -> String {
    format!("{HOLDING}/deleted")
}

/// Moves a song out of the game's folder. `now` is seconds since 1970.
pub fn delete(store: &dyn Store, folder: &str, title: &str, now: u64) -> Result<Held> {
    let source = format!("{SONGS}/{folder}");
    crate::store::check(&source)?;
    if folder.contains('/') {
        return Err(Error::UnsafePath(folder.into()));
    }
    if !store.exists(&source)? {
        return Err(Error::Changed(folder.into()));
    }
    let mut n = 0;
    let id = loop {
        let id = format!("{now}-{n}");
        if !store.exists(&format!("{}/{id}", deleted()))? {
            break id;
        }
        n += 1;
    };
    let held = Held { id, folder: folder.into(), title: title.into(), deleted_at: now };
    let home = format!("{}/{}", deleted(), held.id);
    store.make_dirs(&home)?;
    // The note goes first: a crash after this leaves the song where it was.
    store.create(&format!("{home}/held.json"), &mut serde_json::to_vec_pretty(&held)?.as_slice())?;
    store.rename(&source, &format!("{home}/song"))?;
    Ok(held)
}

/// Brings songs deleted under the app's old name along. Says whether there was anything to move.
/// Only moves, never replaces: what cannot move stays where it is.
pub fn adopt(store: &dyn Store) -> Result<bool> {
    if !store.exists(OLD_HOLDING)? {
        return Ok(false);
    }
    if !store.exists(HOLDING)? {
        store.rename(OLD_HOLDING, HOLDING)?;
        return Ok(true);
    }
    let old = format!("{OLD_HOLDING}/deleted");
    let mut moved = false;
    if store.exists(&old)? {
        store.make_dirs(&deleted())?;
        for entry in store.list(&old)?.into_iter().filter(|e| e.kind == Kind::Dir) {
            let to = format!("{}/{}", deleted(), entry.name);
            if !store.exists(&to)? {
                store.rename(&format!("{old}/{}", entry.name), &to)?;
                moved = true;
            }
        }
    }
    Ok(moved)
}

/// Newest first.
pub fn list(store: &dyn Store) -> Result<Vec<Held>> {
    if !store.exists(&deleted())? {
        return Ok(vec![]);
    }
    let mut out = Vec::new();
    for entry in store.list(&deleted())?.into_iter().filter(|e| e.kind == Kind::Dir) {
        let home = format!("{}/{}", deleted(), entry.name);
        if !store.exists(&format!("{home}/song"))? {
            continue; // restored, or never moved
        }
        let mut held: Held = serde_json::from_slice(&read_all(store, &format!("{home}/held.json"))?)?;
        held.id = entry.name;
        out.push(held);
    }
    out.sort_by(|a, b| (b.deleted_at, &b.id).cmp(&(a.deleted_at, &a.id)));
    Ok(out)
}

fn emptying() -> String {
    format!("{HOLDING}/emptying")
}

/// Finishes an [`erase`] that was interrupted.
pub fn clean_up(store: &dyn Store) -> Result<()> {
    store.discard(&emptying())
}

/// Removes deleted songs for good: exactly these, not what else may be in the holding folder.
/// Each song first leaves the list as a whole, so a half-erased one can never be put back.
pub fn erase(store: &dyn Store, ids: &[String]) -> Result<()> {
    let held = list(store)?;
    if let Some(id) = ids.iter().find(|id| !held.iter().any(|h| h.id == **id)) {
        return Err(Error::NotHeld(id.clone()));
    }
    clean_up(store)?;
    store.make_dirs(&emptying())?;
    for id in ids {
        store.rename(&format!("{}/{id}", deleted()), &format!("{}/{id}", emptying()))?;
    }
    clean_up(store)
}

/// Puts a song back under its old name. Refuses when something else has that name now.
pub fn restore(store: &dyn Store, id: &str) -> Result<Held> {
    let held = list(store)?.into_iter().find(|h| h.id == id).ok_or_else(|| Error::NotHeld(id.into()))?;
    if held.folder.contains('/') {
        return Err(Error::UnsafePath(held.folder));
    }
    store.rename(&format!("{}/{id}/song", deleted()), &format!("{SONGS}/{}", held.folder))?;
    Ok(held)
}
