//! Whole syncs between two made-up song folders.
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::Path,
    sync::atomic::{AtomicI32, Ordering::SeqCst},
};
use sync_core::{
    holding,
    library::{build, Row, Status},
    plan::{plan, windows_safe, Choice, Plan, Why},
    prefs::Prefs,
    run::{clean_up, copy_song},
    song::{key_of, scan, scan_with},
    store::{Entry, LocalStore, Store},
    Device, Error, Result,
};
use tempfile::TempDir;

struct Pair {
    dir: TempDir,
    pc: LocalStore,
    frame: LocalStore,
    prefs: Prefs,
}

impl Pair {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let open = |name: &str| {
            let songs = dir.path().join(name).join("CustomLevels");
            fs::create_dir_all(&songs).unwrap();
            LocalStore::new(&songs).unwrap()
        };
        let (pc, frame) = (open("pc"), open("frame"));
        let mut prefs = Prefs::default();
        prefs.ask_first = false;
        Pair { pc, frame, dir, prefs }
    }
    fn add(&self, device: &str, folder: &str, title: &str, notes: &str) {
        let at = self.songs(device).join(folder);
        fs::create_dir_all(&at).unwrap();
        let info = format!(
            r#"{{"_version":"2.0.0","_songName":"{title}","_songAuthorName":"Band","_levelAuthorName":"Mapper","_songFilename":"song.egg","_difficultyBeatmapSets":[{{"_difficultyBeatmaps":[{{"_beatmapFilename":"Easy.dat"}}]}}]}}"#
        );
        fs::write(at.join("Info.dat"), info).unwrap();
        fs::write(at.join("Easy.dat"), notes).unwrap();
        fs::write(at.join("song.egg"), vec![7u8; 200_000]).unwrap();
    }
    fn songs(&self, device: &str) -> std::path::PathBuf {
        self.dir.path().join(device).join("CustomLevels")
    }
    fn rows(&self) -> Vec<Row> {
        build(scan(&self.pc).unwrap(), scan(&self.frame).unwrap(), &self.prefs)
    }
    fn row(&self, title: &str) -> Row {
        self.rows().into_iter().find(|r| r.any().title == title).unwrap()
    }
    fn plan_all(&self) -> Plan {
        plan(&self.rows(), &Choice::All)
    }
    fn run(&self, plan: &Plan) {
        for c in &plan.copies {
            let (from, to) = if c.to == Device::Frame { (&self.pc, &self.frame) } else { (&self.frame, &self.pc) };
            copy_song(from, to, c).unwrap();
        }
    }
    fn names(&self, device: &str) -> Vec<String> {
        names(&self.songs(device))
    }
}

fn names(at: &Path) -> Vec<String> {
    let mut v: Vec<String> =
        fs::read_dir(at).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    v.sort();
    v
}

#[test]
fn sync_all_goes_both_ways_and_then_has_nothing_to_do() {
    let p = Pair::new();
    p.add("pc", "a1 (One - M)", "One", "1");
    p.add("frame", "b2 (Two - M)", "Two", "2");
    p.add("pc", "c3 (Three - M)", "Three", "3");
    p.add("frame", "c3 (Three - M)", "Three", "3");
    let first = p.plan_all();
    assert_eq!(first.copies.len(), 2);
    p.run(&first);
    assert_eq!(p.names("pc"), p.names("frame"));
    assert_eq!(p.names("pc").len(), 3);
    assert!(p.rows().iter().all(|r| r.status == Status::Both));
    assert!(p.plan_all().copies.is_empty());
    assert!(names(&p.dir.path().join("frame/MapmuleHolding/incoming")).is_empty());
}

#[test]
fn planning_changes_nothing() {
    let p = Pair::new();
    p.add("pc", "a1 (One - M)", "One", "1");
    p.plan_all();
    assert!(p.names("frame").is_empty());
    assert_eq!(names(&p.dir.path().join("frame")), ["CustomLevels"]);
}

#[test]
fn selected_sync_copies_only_the_selection() {
    let p = Pair::new();
    p.add("pc", "a1 (One - M)", "One", "1");
    p.add("pc", "b2 (Two - M)", "Two", "2");
    let ids = BTreeSet::from([p.row("Two").id]);
    p.run(&plan(&p.rows(), &Choice::Selected(ids)));
    assert_eq!(p.names("frame"), ["b2 (Two - M)"]);
}

#[test]
fn keep_off_works_in_both_directions_and_can_be_undone() {
    let mut p = Pair::new();
    p.add("pc", "a1 (One - M)", "One", "1");
    p.add("frame", "b2 (Two - M)", "Two", "2");
    let (one, two) = (p.row("One").marks, p.row("Two").marks);
    p.prefs.decide(&one, Device::Frame, Some(false));
    p.prefs.decide(&two, Device::Pc, Some(false));
    let all = p.plan_all();
    assert!(all.copies.is_empty());
    assert_eq!(all.skipped.iter().map(|s| s.1).collect::<Vec<_>>(), [Why::KeptOff, Why::KeptOff]);
    p.prefs.decide(&one, Device::Frame, None);
    assert_eq!(p.plan_all().copies.len(), 1);
}

#[test]
fn keep_off_survives_saving_a_rename_and_a_map_update() {
    let mut p = Pair::new();
    p.add("pc", "a1 (One - M)", "One", "1");
    p.prefs.decide(&p.row("One").marks, Device::Frame, Some(false));
    let file = p.dir.path().join("prefs.json");
    p.prefs.save(&file).unwrap();
    p.prefs = Prefs::load(&file).unwrap();

    fs::rename(p.songs("pc").join("a1 (One - M)"), p.songs("pc").join("my favourite")).unwrap();
    assert!(p.plan_all().copies.is_empty(), "renamed");
    fs::rename(p.songs("pc").join("my favourite"), p.songs("pc").join("a1 (One - M)")).unwrap();
    p.add("pc", "a1 (One - M)", "One", "updated");
    assert!(p.plan_all().copies.is_empty(), "updated");
}

#[test]
fn damaged_prefs_are_an_error_not_a_fresh_start() {
    let p = Pair::new();
    let file = p.dir.path().join("prefs.json");
    assert_eq!(Prefs::load(&file).unwrap(), Prefs::default());
    fs::write(&file, "{\"keep_").unwrap();
    assert!(Prefs::load(&file).is_err());
}

#[test]
fn same_song_under_another_folder_name_is_one_song() {
    let p = Pair::new();
    p.add("pc", "a1 (One - M)", "One", "1");
    p.add("frame", "One without a key", "One", "1");
    assert_eq!(p.rows().len(), 1);
    assert_eq!(p.row("One").status, Status::Both);
}

#[test]
fn different_versions_are_never_overwritten() {
    let p = Pair::new();
    p.add("pc", "a1 (One - M)", "One", "old");
    p.add("frame", "a1 (One - M)", "One", "new");
    let all = p.plan_all();
    assert!(all.copies.is_empty());
    assert_eq!(all.skipped[0].1, Why::Different);
}

#[test]
fn damaged_and_built_in_songs_stay_put() {
    let p = Pair::new();
    p.add("pc", "a1 (One - M)", "One", "1");
    fs::remove_file(p.songs("pc").join("a1 (One - M)/song.egg")).unwrap();
    p.add("pc", "b2 (Two - M)", "Two", "2");
    fs::write(p.songs("pc").join("b2 (Two - M)/Info.dat"), "not json").unwrap();
    fs::create_dir(p.songs("pc").join("empty")).unwrap();
    p.add("pc", "Band - Song (Built in)", "Song", "s");
    let all = p.plan_all();
    assert!(all.copies.is_empty());
    assert_eq!(all.skipped.len(), 3);
}

#[test]
fn a_damaged_copy_does_not_cause_a_second_copy() {
    let p = Pair::new();
    p.add("pc", "a1 (One - M)", "One", "1");
    p.add("frame", "a1 (One - M)", "One", "1");
    fs::remove_file(p.songs("frame").join("a1 (One - M)/Easy.dat")).unwrap();
    assert!(p.plan_all().copies.is_empty());
}

#[test]
fn reads_version_4_maps() {
    let p = Pair::new();
    let at = p.songs("pc").join("d4 (Four - M)");
    fs::create_dir(&at).unwrap();
    let info = r#"{"version":"4.0.0","song":{"title":"Four","author":"Band"},"audio":{"songFilename":"song.ogg","audioDataFilename":"Audio.dat"},"difficultyBeatmaps":[{"beatmapDataFilename":"Hard.dat","lightshowDataFilename":"Lights.dat","beatmapAuthors":{"mappers":["M","N"]}}]}"#;
    fs::write(at.join("info.dat"), format!("\u{feff}{info}")).unwrap();
    for f in ["song.ogg", "Audio.dat", "Hard.dat", "Lights.dat"] {
        fs::write(at.join(f), f).unwrap();
    }
    let song = scan(&p.pc).unwrap().remove(0);
    assert_eq!((song.title.as_str(), song.mapper.as_str(), &song.problem), ("Four", "M, N", &None));
    let before = song.fingerprint;
    fs::write(at.join("Lights.dat"), "other").unwrap();
    assert_ne!(scan(&p.pc).unwrap()[0].fingerprint, before);
}

#[test]
fn folder_names_are_made_safe_for_windows_without_clashing() {
    assert_eq!(windows_safe("a1 (What? - M)"), "a1 (What_ - M)");
    assert_eq!(windows_safe("dots..."), "dots");
    assert_eq!(windows_safe("con"), "_con");
    assert_eq!(windows_safe("COM1.x"), "_COM1.x");
    assert_eq!(windows_safe("Company"), "Company");
    assert_eq!(key_of("1a2b (x)"), Some("1a2b".into()));
    assert_eq!(key_of("Dead (x)"), None);
    assert_eq!(key_of("1a2b3c4d (x)"), None);
}

#[cfg(unix)]
#[test]
fn clashing_names_get_a_number() {
    let p = Pair::new();
    p.add("frame", "What?", "One", "1");
    p.add("frame", "What*", "Two", "2");
    p.add("pc", "what_", "Three", "3");
    p.run(&p.plan_all());
    assert_eq!(p.names("pc"), ["What_ (2)", "What_ (3)", "what_"]);
}

#[test]
fn delete_and_restore() {
    let p = Pair::new();
    p.add("pc", "a1 (One - M)", "One", "1");
    let held = holding::delete(&p.pc, "a1 (One - M)", "One", 100).unwrap();
    assert!(p.names("pc").is_empty());
    p.add("pc", "a1 (One - M)", "One", "second");
    let second = holding::delete(&p.pc, "a1 (One - M)", "One", 100).unwrap();
    assert_eq!(holding::list(&p.pc).unwrap(), [second.clone(), held.clone()]);
    holding::restore(&p.pc, &held.id).unwrap();
    assert_eq!(fs::read_to_string(p.songs("pc").join("a1 (One - M)/Easy.dat")).unwrap(), "1");
    // the name is taken now, so the second one stays safe in the holding folder
    assert!(matches!(holding::restore(&p.pc, &second.id), Err(Error::AlreadyExists(_))));
    assert_eq!(holding::list(&p.pc).unwrap(), [second]);
}

#[test]
fn delete_refuses_paths_outside_the_songs() {
    let p = Pair::new();
    p.add("pc", "a1 (One - M)", "One", "1");
    for bad in ["", "..", "../CustomLevels", "a1 (One - M)/Easy.dat", "x\\y"] {
        assert!(holding::delete(&p.pc, bad, "x", 1).is_err(), "{bad}");
    }
    for bad in ["CustomLevels", "CustomLevels/a1 (One - M)", "MapmuleHolding", "MapmuleHolding/../CustomLevels"] {
        assert!(p.pc.discard(bad).is_err(), "{bad}");
    }
    assert_eq!(p.names("pc").len(), 1);
}

#[test]
fn a_change_after_the_preview_stops_that_copy() {
    let p = Pair::new();
    p.add("pc", "a1 (One - M)", "One", "1");
    let all = p.plan_all();
    p.add("pc", "a1 (One - M)", "One", "edited");
    assert!(matches!(copy_song(&p.pc, &p.frame, &all.copies[0]), Err(Error::Changed(_))));
    p.add("pc", "a1 (One - M)", "One", "1");
    p.add("frame", "a1 (One - M)", "One", "someone else's");
    assert!(matches!(copy_song(&p.pc, &p.frame, &all.copies[0]), Err(Error::AlreadyExists(_))));
    assert_eq!(fs::read_to_string(p.songs("frame").join("a1 (One - M)/Easy.dat")).unwrap(), "someone else's");
}

/// A device that fails or damages data after a number of files.
struct Flaky<'a> {
    inner: &'a LocalStore,
    good: AtomicI32,
    damage: bool,
}

impl Store for Flaky<'_> {
    fn list(&self, p: &str) -> Result<Vec<Entry>> { self.inner.list(p) }
    fn exists(&self, p: &str) -> Result<bool> { self.inner.exists(p) }
    fn open(&self, p: &str) -> Result<Box<dyn Read + '_>> { self.inner.open(p) }
    fn create(&self, p: &str, from: &mut dyn Read) -> Result<()> {
        if self.good.fetch_sub(1, SeqCst) > 0 {
            return self.inner.create(p, from);
        }
        let mut data = Vec::new();
        from.read_to_end(&mut data).unwrap();
        data.pop();
        self.inner.create(p, &mut data.as_slice())?;
        if self.damage { Ok(()) } else {
            Err(Error::Io { path: p.into(), source: std::io::Error::other("connection lost") })
        }
    }
    fn make_dirs(&self, p: &str) -> Result<()> { self.inner.make_dirs(p) }
    fn rename(&self, a: &str, b: &str) -> Result<()> { self.inner.rename(a, b) }
    fn discard(&self, p: &str) -> Result<()> {
        // a lost connection cannot tidy up either
        if self.good.load(SeqCst) < 0 && !self.damage { Ok(()) } else { self.inner.discard(p) }
    }
}

#[test]
fn a_lost_connection_or_bad_copy_never_reaches_the_game() {
    for damage in [false, true] {
        for good in 0..3 {
            let p = Pair::new();
            p.add("pc", "a1 (One - M)", "One", "1");
            let all = p.plan_all();
            let flaky = Flaky { inner: &p.frame, good: AtomicI32::new(good), damage };
            assert!(copy_song(&p.pc, &flaky, &all.copies[0]).is_err());
            assert!(p.names("frame").is_empty());
            // the next try works
            clean_up(&p.frame).unwrap();
            p.run(&p.plan_all());
            assert_eq!(p.row("One").status, Status::Both);
        }
    }
}

#[cfg(unix)]
#[test]
fn a_linked_songs_folder_works_and_links_inside_songs_are_refused() {
    use std::os::unix::fs::symlink;
    let p = Pair::new();
    p.add("pc", "a1 (One - M)", "One", "1");
    let version = p.dir.path().join("version");
    fs::create_dir(&version).unwrap();
    symlink(p.songs("pc"), version.join("CustomLevels")).unwrap();
    let linked = LocalStore::new(&version.join("CustomLevels")).unwrap();
    holding::delete(&linked, "a1 (One - M)", "One", 1).unwrap();
    assert!(p.dir.path().join("pc/MapmuleHolding").exists(), "held beside the real folder");

    p.add("pc", "b2 (Two - M)", "Two", "2");
    symlink("/etc/hostname", p.songs("pc").join("b2 (Two - M)/extra")).unwrap();
    let all = p.plan_all();
    assert!(copy_song(&p.pc, &p.frame, &all.copies[0]).is_err());
    assert!(p.names("frame").is_empty());
}

/// A device that goes away after a number of files were opened.
struct Leaving<'a>(&'a LocalStore, AtomicI32);

impl Store for Leaving<'_> {
    fn list(&self, p: &str) -> Result<Vec<Entry>> { self.0.list(p) }
    fn exists(&self, p: &str) -> Result<bool> { self.0.exists(p) }
    fn open(&self, p: &str) -> Result<Box<dyn Read + '_>> {
        if self.1.fetch_sub(1, SeqCst) > 0 { return self.0.open(p) }
        Err(Error::Io { path: p.into(), source: std::io::Error::other("connection lost") })
    }
    fn create(&self, p: &str, from: &mut dyn Read) -> Result<()> { self.0.create(p, from) }
    fn make_dirs(&self, p: &str) -> Result<()> { self.0.make_dirs(p) }
    fn rename(&self, a: &str, b: &str) -> Result<()> { self.0.rename(a, b) }
    fn discard(&self, p: &str) -> Result<()> { self.0.discard(p) }
}

#[test]
fn reading_many_at_once_keeps_the_order_and_never_returns_part_of_the_list() {
    let p = Pair::new();
    for i in 0..40 {
        p.add("frame", &format!("{i:x} (Song {i} - M)"), &format!("Song {i}"), &i.to_string());
    }
    let list = |readers| -> Vec<_> {
        scan_with(&p.frame, readers).unwrap().into_iter().map(|s| (s.folder, s.fingerprint)).collect()
    };
    assert_eq!(list(1).len(), 40);
    assert_eq!(list(1), list(16));
    for good in [0, 1, 39, 79] {
        assert!(scan(&Leaving(&p.frame, AtomicI32::new(good))).is_err(), "lost after {good} files");
    }
}

/// A file saved before the "ask first" choice existed.
fn old_choices() -> Prefs {
    serde_json::from_str(r#"{"keep_off": []}"#).unwrap()
}

#[test]
fn asks_first_unless_told_otherwise() {
    assert!(Prefs::default().ask_first && old_choices().ask_first);
    let off: Prefs = serde_json::from_str(r#"{"ask_first": false}"#).unwrap();
    assert!(!off.ask_first);
}

#[test]
fn songs_deleted_under_the_old_name_can_still_be_put_back() {
    use sync_core::store::{Store, HOLDING, OLD_HOLDING};
    let p = Pair::new();
    p.add("pc", "a1 (One - M)", "One", "x");
    p.add("pc", "b2 (Two - M)", "Two", "y");
    assert!(!holding::adopt(&p.pc).unwrap());
    let one = holding::delete(&p.pc, "a1 (One - M)", "One", 5).unwrap();
    p.pc.rename(HOLDING, OLD_HOLDING).unwrap();
    assert!(holding::list(&p.pc).unwrap().is_empty());

    // both folders are there
    let two = holding::delete(&p.pc, "b2 (Two - M)", "Two", 6).unwrap();
    assert!(holding::adopt(&p.pc).unwrap());
    assert_eq!(holding::list(&p.pc).unwrap(), [two, one.clone()]);

    // only the old one is there
    fs::remove_dir_all(p.dir.path().join("pc").join(OLD_HOLDING)).unwrap();
    p.pc.rename(HOLDING, OLD_HOLDING).unwrap();
    assert!(holding::adopt(&p.pc).unwrap());
    assert_eq!(holding::list(&p.pc).unwrap().len(), 2);
    holding::restore(&p.pc, &one.id).unwrap();
    assert!(p.pc.exists("CustomLevels/a1 (One - M)").unwrap());
}

#[test]
fn erasing_removes_only_what_was_named() {
    let p = Pair::new();
    for (folder, title) in [("a1 (One - M)", "One"), ("b2 (Two - M)", "Two"), ("c3 (Three - M)", "Three")] {
        p.add("pc", folder, title, title);
    }
    let one = holding::delete(&p.pc, "a1 (One - M)", "One", 5).unwrap();
    let two = holding::delete(&p.pc, "b2 (Two - M)", "Two", 6).unwrap();

    // one wrong name: nothing is erased
    for bad in ["nope", "../CustomLevels", ""] {
        assert!(holding::erase(&p.pc, &[one.id.clone(), bad.into()]).is_err());
    }
    assert_eq!(holding::list(&p.pc).unwrap().len(), 2);

    holding::erase(&p.pc, &[one.id.clone()]).unwrap();
    assert_eq!(holding::list(&p.pc).unwrap(), [two.clone()]);
    assert!(!p.pc.exists("MapmuleHolding/emptying").unwrap());
    assert!(holding::restore(&p.pc, &one.id).is_err());
    holding::restore(&p.pc, &two.id).unwrap();
    assert_eq!(p.pc.list("CustomLevels").unwrap().len(), 2);
}
