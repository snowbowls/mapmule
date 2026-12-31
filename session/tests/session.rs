use session::{demo, find, settings::Settings, Session};
use std::{collections::BTreeSet, fs, io::Read, path::Path};
use sync_core::{
    library::Status,
    store::{Entry, LocalStore, Store},
    Device,
};

fn id(s: &Session, title: &str) -> String {
    s.snapshot().unwrap().rows.iter().find(|r| r.any().title == title).unwrap().id.clone()
}
fn status(s: &Session, title: &str) -> Status {
    s.snapshot().unwrap().rows.iter().find(|r| r.any().title == title).unwrap().status
}

#[test]
fn the_demo_syncs() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open_all(dir.path()).unwrap();
    assert_eq!(s.snapshot().unwrap().rows.len(), 12);
    let plan = s.preview(None);
    assert_eq!((plan.copies.len(), plan.skipped.len()), (8, 2));
    let mut seen = vec![];
    let out = s.run(|n, t| { seen.push((n, t.to_string())); true }).unwrap();
    assert_eq!((out.copied, out.failed.len(), seen.len()), (8, 0, 8));
    assert!(s.preview(None).copies.is_empty());
    assert_eq!(status(&s, "Orbit Again"), Status::Different);
}

#[test]
fn only_a_previewed_plan_runs_and_it_can_be_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open_all(dir.path()).unwrap();
    assert!(s.run(|_, _| true).is_err());
    s.preview(None);
    let out = s.run(|n, _| n < 3).unwrap();
    assert_eq!((out.copied, out.stopped), (3, true));
    assert!(s.run(|_, _| true).is_err(), "a plan runs once");
    // a change to the choices makes the preview stale
    s.preview(None);
    let any = id(&s, "Midnight Tram");
    s.decide(&[(any.clone(), Device::Frame, Some(false))]).unwrap();
    assert!(s.run(|_, _| true).is_err());
}

#[test]
fn a_song_deleted_from_one_device_stays_away_until_restored() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open_all(dir.path()).unwrap();
    let song = id(&s, "Paper Lanterns");
    s.delete(std::slice::from_ref(&song), &BTreeSet::from([Device::Frame])).unwrap();
    assert_eq!(status(&s, "Paper Lanterns"), Status::PcOnly);
    assert!(s.preview(None).copies.iter().all(|c| c.title != "Paper Lanterns"));
    let held = s.snapshot().unwrap().held;
    assert_eq!((held.len(), held[0].0), (1, Device::Frame));
    s.restore(Device::Frame, &held[0].1.id).unwrap();
    assert_eq!(status(&s, "Paper Lanterns"), Status::Both);
    let snap = s.snapshot().unwrap();
    assert!(snap.rows.iter().all(|r| r.keep_off.is_empty()) && snap.held.is_empty());
}

#[test]
fn deleting_from_both_leaves_no_mark() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open_all(dir.path()).unwrap();
    let song = id(&s, "Paper Lanterns");
    s.delete(std::slice::from_ref(&song), &BTreeSet::from([Device::Pc, Device::Frame])).unwrap();
    let held = s.snapshot().unwrap().held;
    assert_eq!(held.len(), 2);
    s.restore(Device::Pc, &held[0].1.id).unwrap();
    assert!(s.preview(None).copies.iter().any(|c| c.title == "Paper Lanterns"));
}

#[test]
fn finds_folders_on_the_pc() {
    let dir = tempfile::tempdir().unwrap();
    let mk = |p: &str| fs::create_dir_all(dir.path().join(p)).unwrap();
    mk("home/BSManager/BSInstances/1.44.1/Beat Saber_Data/CustomLevels/a song");
    mk("home/BSManager/BSInstances/1.45.3");
    mk("home/BSManager/SharedContent/SharedMaps/CustomLevels");
    mk("steam/steamapps");
    mk("lib/steamapps/common/Beat Saber/Beat Saber_Data/CustomLevels");
    let vdf = format!("\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}", dir.path().join("lib").display().to_string().replace('\\', "\\\\"));
    fs::write(dir.path().join("steam/steamapps/libraryfolders.vdf"), vdf).unwrap();
    let home = dir.path().join("home");
    let found = find::song_folders(&[home.clone(), home.clone()], &[dir.path().join("steam")]);
    let seen: Vec<_> = found.iter().map(|f| (f.label.as_str(), f.songs)).collect();
    assert_eq!(seen, [("BSManager, shared maps", 0), ("BSManager, 1.44.1", 1), ("Steam copy", 0)]);
    let game = home.join("BSManager/BSInstances/1.44.1");
    assert!(find::chosen(&game).unwrap().ends_with("CustomLevels"));
    assert_eq!(find::chosen(Path::new(&home)), None);
}

#[test]
fn settings_are_private_and_survive() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Settings::load(dir.path()).unwrap();
    s.frame_folder = Some("/x/CustomLevels".into());
    s.save(dir.path()).unwrap();
    assert_eq!(Settings::load(dir.path()).unwrap().frame_folder, s.frame_folder);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(dir.path().join("settings.json")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    fs::write(dir.path().join("settings.json"), "{").unwrap();
    assert!(Settings::load(dir.path()).is_err());
}

#[test]
fn deleting_several_stops_nothing_else_and_refuses_unknown_songs() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = open_all(temp.path()).unwrap();
    let on_both: Vec<String> =
        s.snapshot().unwrap().rows.iter().filter(|r| r.status == Status::Both).map(|r| r.id.clone()).collect();
    assert_eq!(on_both.len(), 2);
    assert!(s.delete(&[on_both[0].clone(), "nope".into()], &BTreeSet::from([Device::Frame])).is_err());
    assert!(s.snapshot().unwrap().held.is_empty(), "nothing moves when one of the songs is unknown");
    s.delete(&on_both, &BTreeSet::from([Device::Frame])).unwrap();
    let snap = s.snapshot().unwrap();
    assert_eq!(snap.held.len(), 2);
    assert_eq!(snap.rows.len(), 12, "the PC copies stay");
    let kept = snap.rows.iter().filter(|r| r.keep_off.contains(&Device::Frame)).count();
    assert_eq!(kept, 2);
}

#[test]
fn deleting_one_of_two_versions_lets_the_other_replace_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open_all(dir.path()).unwrap();
    let song = id(&s, "Orbit Again");
    s.delete(&[song], &BTreeSet::from([Device::Frame])).unwrap();
    assert!(s.preview(None).copies.iter().any(|c| c.title == "Orbit Again" && c.to == Device::Frame));
}

#[test]
fn an_open_game_stops_every_change_until_it_is_closed() {
    use std::sync::{atomic::{AtomicBool, Ordering::SeqCst}, Arc};
    let dir = tempfile::tempdir().unwrap();
    let mut s = open_all(dir.path()).unwrap();
    let open = Arc::new(AtomicBool::new(true));
    let game = open.clone();
    s.check_game_with(Box::new(move |d| Some(d == Device::Frame && game.load(SeqCst))));
    let song = id(&s, "Paper Lanterns");

    let seen = s.preview_and_check(None).unwrap();
    assert_eq!(seen.obstacles, ["Beat Saber is running on your Frame. Close it first."]);
    assert!(s.run(|_, _| true).is_err());
    assert!(s.delete(std::slice::from_ref(&song), &BTreeSet::from([Device::Frame])).is_err());
    assert_eq!(status(&s, "Paper Lanterns"), Status::Both);
    assert_eq!(status(&s, "Copper Sky"), Status::PcOnly);

    open.store(false, SeqCst);
    assert!(s.preview_and_check(None).unwrap().obstacles.is_empty());
    assert_eq!(s.run(|_, _| true).unwrap().copied, 8);
}

/// A device with almost no space left.
struct Full(LocalStore);

impl Store for Full {
    fn free(&self) -> sync_core::Result<Option<u64>> { Ok(Some(500_100_000)) }
    fn list(&self, p: &str) -> sync_core::Result<Vec<Entry>> { self.0.list(p) }
    fn exists(&self, p: &str) -> sync_core::Result<bool> { self.0.exists(p) }
    fn open(&self, p: &str) -> sync_core::Result<Box<dyn Read + '_>> { self.0.open(p) }
    fn create(&self, p: &str, from: &mut dyn Read) -> sync_core::Result<()> { self.0.create(p, from) }
    fn make_dirs(&self, p: &str) -> sync_core::Result<()> { self.0.make_dirs(p) }
    fn rename(&self, a: &str, b: &str) -> sync_core::Result<()> { self.0.rename(a, b) }
    fn discard(&self, p: &str) -> sync_core::Result<()> { self.0.discard(p) }
}

#[test]
fn a_full_device_is_noticed_before_anything_is_copied() {
    let dir = tempfile::tempdir().unwrap();
    drop(open_all(dir.path()).unwrap());
    let store = |d: &str| LocalStore::new(&dir.path().join("demo").join(d).join("CustomLevels")).unwrap();
    let mut s = Session::new(Box::new(store("pc")), Box::new(Full(store("frame"))), dir.path().join("c.json")).unwrap();
    s.ask_first(false).unwrap();
    let seen = s.preview_and_check(None).unwrap().obstacles;
    assert!(seen.len() == 1 && seen[0].starts_with("Not enough space on your Frame"), "{seen:?}");
    assert!(s.run(|_, _| true).is_err());
    assert_eq!(status(&s, "Copper Sky"), Status::PcOnly);
}

#[test]
fn the_log_tells_what_happened_without_private_paths() {
    use session::log::Log;
    let dir = tempfile::tempdir().unwrap();
    let mut s = open_all(dir.path()).unwrap();
    let log = Log::in_folder(dir.path());
    log.hide(dir.path());
    s.log_to(log.clone());
    let song = id(&s, "Copper Sky");
    s.preview_and_check(None).unwrap();
    fs::remove_dir_all(dir.path().join("demo/pc/CustomLevels").join(&s.snapshot().unwrap().rows.iter().find(|r| r.id == song).unwrap().pc[0].folder)).unwrap();
    assert_eq!(s.run(|_, _| true).unwrap().failed.len(), 1);
    let gone = id(&s, "Paper Lanterns");
    s.delete(&[gone], &BTreeSet::from([Device::Pc])).unwrap();
    let held = s.snapshot().unwrap().held[0].1.id.clone();
    s.restore(Device::Pc, &held).unwrap();
    log.add(format!("{} is missing", dir.path().display()));

    let text = fs::read_to_string(dir.path().join("log.txt")).unwrap();
    println!("{text}");
    for part in ["songs opened: ", "sync asked: ", "NOT copied “Copper Sky” to the Frame: ", " MB in ", "7 of 8 copied",
        "deleted “Paper Lanterns” from the PC", "put “Paper Lanterns” back on the PC", "(PC songs) is missing"] {
        assert!(text.contains(part), "{part}");
    }
    assert!(!text.contains(dir.path().to_str().unwrap()));
}

#[test]
fn covers_come_from_either_device_and_the_headsets_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let s = open_all(dir.path()).unwrap();
    assert!(s.cover(&id(&s, "Copper Sky")).unwrap().starts_with(b"BM"));
    assert!(s.cover(&id(&s, "Loud Neighbours")).unwrap().is_empty());
    let kept = dir.path().join("demo/covers");
    assert!(!kept.exists());
    let frame_only = id(&s, "Slow Comet");
    let first = s.cover(&frame_only).unwrap();
    assert_eq!(fs::read_dir(&kept).unwrap().count(), 1);
    fs::remove_dir_all(dir.path().join("demo/frame")).unwrap();
    assert_eq!(s.cover(&frame_only).unwrap(), first);
}

#[test]
fn ask_first_copies_only_what_was_approved_and_asks_again_later() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = demo::open(dir.path()).unwrap();
    let undecided = |s: &Session| s.snapshot().unwrap().rows.iter().filter(|r| r.undecided).count();
    assert_eq!(undecided(&s), 8, "on from the start");
    s.ask_first(false).unwrap();
    assert_eq!(undecided(&s), 0);
    s.ask_first(true).unwrap();
    assert_eq!(undecided(&s), 8);
    assert!(s.preview_and_check(None).unwrap().plan.copies.is_empty());
    assert_eq!(s.run(|_, _| true).unwrap().copied, 0);

    // one yes, one no
    let (yes, no) = (id(&s, "Copper Sky"), id(&s, "Slow Comet"));
    s.decide(&[(yes.clone(), Device::Frame, Some(true)), (no.clone(), Device::Pc, Some(false))]).unwrap();
    assert_eq!(undecided(&s), 6);
    let seen = s.preview_and_check(None).unwrap().plan;
    assert_eq!(seen.copies.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Copper Sky"]);
    assert_eq!(s.run(|_, _| true).unwrap().copied, 1);

    // removed by hand from one device: asked again, not copied back
    let song = s.snapshot().unwrap().rows.iter().find(|r| r.id == yes).unwrap().frame[0].folder.clone();
    fs::remove_dir_all(dir.path().join("demo/frame/CustomLevels").join(song)).unwrap();
    s.scan().unwrap();
    assert_eq!(undecided(&s), 7);
    assert!(s.preview_and_check(None).unwrap().plan.copies.is_empty());

    // picking an undecided song by hand copies it, but a "no" still holds
    let two = BTreeSet::from([yes.clone(), no]);
    assert_eq!(s.preview_and_check(Some(two)).unwrap().plan.copies.len(), 1);

    // deleting the bad one of two versions lets the other take its place
    let twice = id(&s, "Orbit Again");
    s.delete(&[twice], &BTreeSet::from([Device::Frame])).unwrap();
    assert_eq!(s.preview_and_check(None).unwrap().plan.copies.len(), 1);

    // saved, and switching off brings back the old way but keeps every "no"
    let saved = sync_core::prefs::Prefs::load(&dir.path().join("demo/choices.json")).unwrap();
    assert!(saved.ask_first);
    s.ask_first(false).unwrap();
    assert_eq!(s.preview_and_check(None).unwrap().plan.copies.len(), 8);
}

/// The made-up songs with "ask first" off, so sync all means all.
fn open_all(data: &std::path::Path) -> session::Result<Session> {
    let mut s = demo::open(data)?;
    s.ask_first(false)?;
    Ok(s)
}

#[test]
fn the_setup_of_the_old_name_moves_along_once() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = (dir.path().join("app.songsync.desktop"), dir.path().join("app.mapmule.desktop"));
    fs::create_dir_all(old.join("covers")).unwrap();
    fs::create_dir_all(&new).unwrap();
    assert!(!session::settings::adopt(&new).unwrap());
    fs::write(old.join("settings.json"), "{}").unwrap();
    fs::write(old.join("choices.json"), "mine").unwrap();
    assert!(session::settings::adopt(&new).unwrap());
    assert_eq!(fs::read_to_string(new.join("choices.json")).unwrap(), "mine");
    assert!(new.join("settings.json").exists() && new.join("covers").exists() && !old.join("settings.json").exists());
    fs::write(old.join("settings.json"), "other").unwrap();
    assert!(!session::settings::adopt(&new).unwrap());
    assert_eq!(fs::read_to_string(new.join("settings.json")).unwrap(), "{}");
}
