//! What the app can do, without any UI. Everything here blocks, so call it off the UI thread.
pub mod demo;
pub mod find;
pub mod game;
pub mod log;
pub mod settings;

use frame_link::{Link, LinkError, SftpStore};
use log::Log;
use serde::Serialize;
use settings::Settings;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use sync_core::{
    holding::{self, Held},
    library::{apply, build, Row, Status},
    plan::{plan, Choice, Plan},
    prefs::Prefs,
    run::{clean_up, copy_song},
    song::scan,
    store::{read_all, LocalStore, Store, SONGS},
    Device,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Link(#[from] LinkError),
    #[error(transparent)]
    Files(#[from] sync_core::Error),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Two open song folders and the list made from them.
pub struct Session {
    pc: Box<dyn Store + Send>,
    frame: Box<dyn Store + Send>,
    prefs: Prefs,
    prefs_file: PathBuf,
    rows: Vec<Row>,
    /// The plan the user is looking at. Only this can be run.
    preview: Option<Plan>,
    game_running: GameCheck,
    log: Log,
}

/// Whether Beat Saber is running on a device, or `None` when that cannot be told.
pub type GameCheck = Box<dyn Fn(Device) -> Option<bool> + Send>;

/// Never fill a disk to the last byte.
const SPARE: u64 = 500_000_000;

#[derive(Serialize)]
pub struct Snapshot<'a> {
    pub rows: &'a [Row],
    pub held: Vec<(Device, Held)>,
    pub ask_first: bool,
}

/// What the user sees before a sync.
#[derive(Serialize)]
pub struct Preview {
    #[serde(flatten)]
    pub plan: Plan,
    pub obstacles: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Outcome {
    pub copied: usize,
    /// Song title and what went wrong.
    pub failed: Vec<(String, String)>,
    pub stopped: bool,
}

impl Session {
    pub fn new(pc: Box<dyn Store + Send>, frame: Box<dyn Store + Send>, prefs_file: PathBuf) -> Result<Self> {
        let prefs = Prefs::load(&prefs_file)?;
        let mut session = Self { pc, frame, prefs, prefs_file, rows: vec![], preview: None, game_running: Box::new(|_| None), log: Log::default() };
        session.scan()?;
        Ok(session)
    }

    /// Connects to the paired headset and opens both folders from the settings.
    pub fn open(data: &Path, settings: &mut Settings, log: Log) -> Result<Self> {
        let need = |what: &str| Error::Other(format!("Setup is not finished: {what} is missing."));
        let pc = settings.pc_folder.clone().ok_or_else(|| need("the PC song folder"))?;
        let folder = settings.frame_folder.clone().ok_or_else(|| need("the headset song folder"))?;
        log.hide(&pc);
        let pc = LocalStore::new(&pc)?;
        let start = Instant::now();
        let link = Arc::new(connect(data, settings)?);
        log.add(format!("connected to the headset in {:.1} s", start.elapsed().as_secs_f32()));
        let frame = SftpStore::new(&link, &folder)?;
        for (device, store) in [(Device::Pc, &pc as &dyn Store), (Device::Frame, &frame)] {
            match holding::adopt(store) {
                Ok(true) => log.add(format!("the holding folder on the {} has its new name", name(device))),
                Ok(false) => {}
                Err(e) => log.add(format!("the old holding folder on the {} could not be moved: {e}", name(device))),
            }
        }
        let mut session = Self::new(Box::new(pc), Box::new(frame), data.join("choices.json"))?;
        session.check_game_with(Box::new(move |device| match device {
            Device::Pc => game::running(),
            Device::Frame => link.game_running(),
        }));
        session.log_to(log);
        Ok(session)
    }

    pub fn log_to(&mut self, log: Log) {
        self.log = log;
        self.log.add(format!("songs opened: {}", self.summary()));
    }

    fn summary(&self) -> String {
        let on = |d| self.rows.iter().map(|r| r.on(d).len()).sum::<usize>();
        let mut kinds: Vec<(String, usize)> = Vec::new();
        for row in &self.rows {
            let kind = format!("{:?}", row.status);
            match kinds.iter_mut().find(|(k, _)| *k == kind) {
                Some((_, n)) => *n += 1,
                None => kinds.push((kind, 1)),
            }
        }
        kinds.sort();
        let kinds: Vec<_> = kinds.iter().map(|(k, n)| format!("{k} {n}")).collect();
        format!("{} on the PC, {} on the Frame ({})", on(Device::Pc), on(Device::Frame), kinds.join(", "))
    }

    pub fn check_game_with(&mut self, check: GameCheck) {
        self.game_running = check;
    }

    fn game_open(&self, device: Device) -> Option<String> {
        ((self.game_running)(device) == Some(true)).then(|| format!("Beat Saber is running on your {}. Close it first.", name(device)))
    }

    /// Fails while the game is open on one of these devices.
    fn need_game_closed(&self, devices: impl IntoIterator<Item = Device>) -> Result<()> {
        devices.into_iter().find_map(|d| self.game_open(d)).map_or(Ok(()), |why| Err(Error::Other(why)))
    }

    /// What has to be put right before the previewed plan can run.
    pub fn obstacles(&self) -> Result<Vec<String>> {
        let mut out = Vec::new();
        let Some(plan) = self.preview.as_ref().filter(|p| !p.copies.is_empty()) else { return Ok(out) };
        for device in [Device::Pc, Device::Frame] {
            out.extend(self.game_open(device));
            let need: u64 = plan.copies.iter().filter(|c| c.to == device).map(|c| c.size).sum();
            if need == 0 {
                continue;
            }
            if let Some(free) = self.store(device).free()?.filter(|free| *free < need.saturating_add(SPARE)) {
                let gb = |n: u64| n as f64 / 1e9;
                out.push(format!(
                    "Not enough space on your {}: {:.1} GB free, and these songs need {:.1} GB with some to spare.",
                    name(device), gb(free), gb(need + SPARE)
                ));
            }
        }
        Ok(out)
    }

    fn store(&self, device: Device) -> &dyn Store {
        match device {
            Device::Pc => &*self.pc,
            Device::Frame => &*self.frame,
        }
    }

    pub fn scan(&mut self) -> Result<()> {
        self.preview = None;
        let start = Instant::now();
        self.rows = build(scan(&*self.pc)?, scan(&*self.frame)?, &self.prefs);
        self.forget_used_approvals();
        self.log.add(format!("songs read in {:.1} s: {}", start.elapsed().as_secs_f32(), self.summary()));
        Ok(())
    }

    pub fn snapshot(&self) -> Result<Snapshot<'_>> {
        let mut held = Vec::new();
        for device in [Device::Pc, Device::Frame] {
            held.extend(holding::list(self.store(device))?.into_iter().map(|h| (device, h)));
        }
        Ok(Snapshot { rows: &self.rows, held, ask_first: self.prefs.ask_first })
    }

    /// `None` means every song.
    pub fn preview(&mut self, ids: Option<BTreeSet<String>>) -> &Plan {
        let choice = ids.map_or(Choice::All, Choice::Selected);
        self.preview.insert(plan(&self.rows, &choice))
    }

    pub fn preview_and_check(&mut self, ids: Option<BTreeSet<String>>) -> Result<Preview> {
        let plan = self.preview(ids).clone();
        let obstacles = self.obstacles()?;
        let to = |d| plan.copies.iter().filter(|c| c.to == d).count();
        self.log.add(format!("sync asked: {} to the Frame, {} to the PC, {} left alone", to(Device::Frame), to(Device::Pc), plan.skipped.len()));
        obstacles.iter().for_each(|o| self.log.add(format!("in the way: {o}")));
        Ok(Preview { plan, obstacles })
    }

    /// Runs the plan from the last preview. One failed song does not stop the others, unless the
    /// headset is gone. `step` gets the number done and the next title, and returns false to stop.
    pub fn run(&mut self, mut step: impl FnMut(usize, &str) -> bool) -> Result<Outcome> {
        if let Some(why) = self.obstacles()?.into_iter().next() {
            return Err(Error::Other(why));
        }
        let plan = self.preview.take().ok_or_else(|| Error::Other("There is no preview to run.".into()))?;
        clean_up(&*self.pc)?;
        clean_up(&*self.frame)?;
        let mut out = Outcome::default();
        for (i, copy) in plan.copies.iter().enumerate() {
            if !step(i, &copy.title) {
                self.log.add("sync stopped by the user");
                out.stopped = true;
                break;
            }
            let start = Instant::now();
            let what = format!("“{}” to the {}", copy.title, name(copy.to));
            match copy_song(self.store(copy.to.other()), self.store(copy.to), copy) {
                Ok(()) => {
                    self.log.add(format!("copied {what}: {:.1} MB in {:.1} s", copy.size as f64 / 1e6, start.elapsed().as_secs_f32()));
                    out.copied += 1
                }
                Err(e) => {
                    self.log.add(format!("NOT copied {what}: {e}"));
                    out.failed.push((copy.title.clone(), e.to_string()));
                    if self.frame.list(sync_core::store::SONGS).is_err() {
                        out.stopped = true;
                        break;
                    }
                }
            }
        }
        // A lost connection must not hide what was copied before it.
        self.log.add(format!("sync done: {} of {} copied", out.copied, plan.copies.len()));
        if let Err(e) = self.scan() {
            self.log.add(format!("songs could not be read after the sync: {e}"));
            out.failed.push(("Reading the songs again".into(), e.to_string()));
        }
        Ok(out)
    }

    /// The song's cover picture as it is on disk, or nothing. One from the headset is kept on this
    /// PC, so it crosses the network once.
    pub fn cover(&self, id: &str) -> Result<Vec<u8>> {
        let row = self.row(id)?;
        for device in [Device::Pc, Device::Frame] {
            let Some((song, file)) = row.on(device).iter().find_map(|s| Some((s, s.cover.as_ref()?))) else { continue };
            let kept = song.fingerprint.as_ref().filter(|_| device == Device::Frame).map(|f| self.prefs_file.with_file_name("covers").join(f));
            if let Some(bytes) = kept.as_ref().and_then(|k| std::fs::read(k).ok()) {
                return Ok(bytes);
            }
            let bytes = read_all(self.store(device), &format!("{SONGS}/{}/{file}", song.folder))?;
            if let Some(kept) = kept {
                let part = kept.with_extension("part");
                let _ = std::fs::create_dir_all(kept.with_file_name(""));
                let _ = std::fs::write(&part, &bytes).and_then(|()| std::fs::rename(&part, &kept));
            }
            return Ok(bytes);
        }
        Ok(vec![])
    }

    fn row(&self, id: &str) -> Result<&Row> {
        self.rows.iter().find(|r| r.id == id).ok_or_else(|| Error::Other("That song is no longer in the list.".into()))
    }

    /// Saves first, so what is on screen is never better than what is on disk.
    fn change(&mut self, change: impl FnOnce(&mut Prefs)) -> Result<()> {
        let mut prefs = self.prefs.clone();
        change(&mut prefs);
        prefs.save(&self.prefs_file)?;
        self.prefs = prefs;
        self.preview = None;
        apply(&mut self.rows, &self.prefs);
        Ok(())
    }

    /// An approval is for one copy. Once both devices have the song it is used up, so a song that
    /// the user later removes from one device is asked about again.
    fn forget_used_approvals(&mut self) {
        let used: Vec<_> = self.rows.iter().filter(|r| r.status == Status::Both && !r.approved.is_empty()).map(|r| (r.marks.clone(), r.approved.clone())).collect();
        if used.is_empty() {
            return;
        }
        let done = self.change(|p| used.iter().for_each(|(marks, devices)| devices.iter().for_each(|d| p.decide(marks, *d, None))));
        if let Err(e) = done {
            self.log.add(format!("used approvals could not be cleared: {e}"));
        }
    }

    /// Whether each song may be copied to a device: yes, no, or not decided.
    pub fn decide(&mut self, songs: &[(String, Device, Option<bool>)]) -> Result<()> {
        let found = songs.iter().map(|(id, d, may)| self.row(id).map(|r| (r.marks.clone(), r.any().title.clone(), *d, *may))).collect::<Result<Vec<_>>>()?;
        self.change(|p| found.iter().for_each(|(marks, _, device, may)| p.decide(marks, *device, *may)))?;
        for (_, title, device, may) in &found {
            let what = match may { Some(true) => "may go to", Some(false) => "stays off", None => "is undecided for" };
            self.log.add(format!("“{title}” {what} the {}", name(*device)));
        }
        Ok(())
    }

    pub fn ask_first(&mut self, on: bool) -> Result<()> {
        self.change(|p| p.ask_first = on)?;
        self.log.add(format!("ask before syncing new songs: {}", if on { "on" } else { "off" }));
        Ok(())
    }

    /// Moves songs to the holding folder, then reads both devices once. When the other device keeps
    /// its copy, the song is also marked "keep off this device", or the next "sync all" would bring
    /// it straight back. Not when the copies differ or one is damaged: then the point of deleting
    /// one is to have the other replace it.
    pub fn delete(&mut self, ids: &[String], devices: &BTreeSet<Device>) -> Result<()> {
        self.need_game_closed(devices.iter().copied())?;
        let rows = ids.iter().map(|id| self.row(id).cloned()).collect::<Result<Vec<_>>>()?;
        let result = rows.iter().try_for_each(|row| self.delete_row(row, devices));
        self.scan()?;
        result
    }

    fn delete_row(&mut self, row: &Row, devices: &BTreeSet<Device>) -> Result<()> {
        for &device in devices {
            if row.on(device).is_empty() || row.on(device.other()).is_empty() || devices.contains(&device.other()) {
                continue;
            }
            // Deleting the bad one of two copies says the other may take its place.
            let may = row.status != Status::Both;
            self.change(|p| p.decide(&row.marks, device, Some(may)))?;
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        for &device in devices {
            for song in row.on(device) {
                holding::delete(self.store(device), &song.folder, &song.title, now)?;
                self.log.add(format!("deleted “{}” from the {}, into the holding folder", song.title, name(device)));
            }
        }
        Ok(())
    }

    /// Puts a deleted song back, and forgets that it should stay off that device.
    /// Removes deleted songs for good. Only what the user was shown.
    pub fn erase(&mut self, songs: &[(Device, String)]) -> Result<()> {
        for device in [Device::Pc, Device::Frame] {
            let ids: Vec<String> = songs.iter().filter(|(d, _)| *d == device).map(|(_, id)| id.clone()).collect();
            if ids.is_empty() {
                continue;
            }
            let titles: Vec<_> = holding::list(self.store(device))?.into_iter().filter(|h| ids.contains(&h.id)).map(|h| format!("“{}”", h.title)).collect();
            self.log.add(format!("erasing for good from the {}: {}", name(device), titles.join(", ")));
            holding::erase(self.store(device), &ids)?;
        }
        Ok(())
    }

    pub fn restore(&mut self, device: Device, held: &str) -> Result<()> {
        self.need_game_closed([device])?;
        let back = holding::restore(self.store(device), held)?;
        self.log.add(format!("put “{}” back on the {}", back.title, name(device)));
        self.scan()?;
        let row = self.rows.iter().find(|r| r.on(device).iter().any(|s| s.folder == back.folder));
        if let Some(marks) = row.filter(|r| r.keep_off.contains(&device)).map(|r| r.marks.clone()) {
            self.change(|p| p.decide(&marks, device, None))?;
        }
        Ok(())
    }
}

fn name(device: Device) -> &'static str {
    match device {
        Device::Pc => "PC",
        Device::Frame => "Frame",
    }
}

/// Connects to the paired headset. When its address changed, looks for it on the network. The
/// saved fingerprint makes sure it is the same headset.
pub fn connect(data: &Path, settings: &mut Settings) -> Result<Link> {
    let paired = settings.paired.clone().ok_or_else(|| Error::Other("No headset is paired yet.".into()))?;
    let first = match Link::open(&paired) {
        Err(e @ (LinkError::Unreachable | LinkError::HostKeyChanged)) if paired.host_key.is_some() => e,
        other => return Ok(other?),
    };
    for found in frame_link::pair::discover(std::time::Duration::from_secs(4)).unwrap_or_default() {
        let mut moved = paired.clone();
        moved.address = found.address;
        if moved.address == paired.address {
            continue;
        }
        if let Ok(link) = Link::open(&moved) {
            settings.paired = Some(moved);
            settings.save(data)?;
            return Ok(link);
        }
    }
    Err(first.into())
}
