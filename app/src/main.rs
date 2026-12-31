#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! The window. Each command hands its work to `session` on a blocking thread.
use frame_link::{
    find_song_folders,
    pair::{self, Approval, Found},
    SongFolder, DEVKIT_PORT, SSH_PORT,
};
use serde::Serialize;
use serde_json::Value;
use session::{connect, demo, find, log::Log, settings::Settings, Outcome, Session};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use sync_core::Device;
use tauri::{async_runtime::spawn_blocking, AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

type Answer<T> = Result<T, String>;

struct App {
    data: PathBuf,
    session: Mutex<Option<Session>>,
    /// Held while the settings are read and written.
    settings: Mutex<()>,
    stop: AtomicBool,
    log: Log,
}

type Shared<'a> = State<'a, Arc<App>>;

/// Runs `job` on a thread that may block, and logs it when it fails.
async fn work<T: Send + 'static>(app: &Shared<'_>, name: &'static str, job: impl FnOnce(&App) -> Answer<T> + Send + 'static) -> Answer<T> {
    let app = Arc::clone(app);
    let log = app.log.clone();
    let answer = spawn_blocking(move || job(&app)).await.unwrap_or_else(|_| Err("Something went wrong inside the app.".into()));
    if let Err(e) = &answer {
        log.add(format!("{name} failed: {e}"));
    }
    answer
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn folders(found: &[SongFolder]) -> String {
    let each: Vec<_> = found.iter().map(|f| format!("{} ({})", f.label, f.songs)).collect();
    if each.is_empty() { "none".into() } else { each.join("; ") }
}

impl App {
    fn with_session<T>(&self, job: impl FnOnce(&mut Session) -> session::Result<T>) -> Answer<T> {
        let mut guard = self.session.lock().map_err(|_| "Restart the app and try again.")?;
        job(guard.as_mut().ok_or("No songs are open.")?).map_err(text)
    }

    fn with_settings<T>(&self, job: impl FnOnce(&mut Settings) -> session::Result<T>) -> Answer<T> {
        let _guard = self.settings.lock().map_err(|_| "Restart the app and try again.")?;
        job(&mut Settings::load(&self.data).map_err(text)?).map_err(text)
    }

    fn snapshot(&self) -> Answer<Value> {
        self.with_session(|s| {
            let snap = s.snapshot()?;
            serde_json::to_value(snap).map_err(|e| session::Error::Other(e.to_string()))
        })
    }
}

#[derive(Serialize)]
struct Setup {
    pc_folder: Option<PathBuf>,
    frame_folder: Option<String>,
    headset: Option<String>,
}

#[tauri::command]
async fn setup(app: Shared<'_>) -> Answer<Setup> {
    work(&app, "setup", |a| {
        a.with_settings(|s| {
            Ok(Setup {
                pc_folder: s.pc_folder.clone(),
                frame_folder: s.frame_folder.clone(),
                headset: s.paired.as_ref().map(|p| p.address.clone()),
            })
        })
    })
    .await
}

#[tauri::command]
async fn pc_folders(app: Shared<'_>, handle: AppHandle) -> Answer<Vec<SongFolder>> {
    work(&app, "pc_folders", move |a| {
        let homes: Vec<PathBuf> = [handle.path().home_dir(), handle.path().document_dir()].into_iter().flatten().collect();
        let mut steam = vec![PathBuf::from(r"C:\Program Files (x86)\Steam")];
        steam.extend(homes.first().map(|h| h.join(".local/share/Steam")));
        let found = find::song_folders(&homes, &steam);
        a.log.add(format!("song folders on this PC: {}", folders(&found)));
        Ok(found)
    })
    .await
}

#[tauri::command]
async fn browse_pc_folder(app: Shared<'_>, handle: AppHandle) -> Answer<Option<PathBuf>> {
    work(&app, "browse_pc_folder", move |_| {
        let Some(picked) = handle.dialog().file().blocking_pick_folder() else { return Ok(None) };
        let picked = picked.into_path().map_err(text)?;
        find::chosen(&picked).map(Some).ok_or("There is no CustomLevels folder in there.".into())
    })
    .await
}

#[tauri::command]
async fn set_pc_folder(app: Shared<'_>, path: PathBuf) -> Answer<()> {
    work(&app, "set_pc_folder", move |a| {
        let path = find::chosen(&path).ok_or("There is no CustomLevels folder in there.")?;
        a.with_settings(|s| {
            s.pc_folder = Some(path);
            s.save(&a.data)
        })
    })
    .await
}

#[tauri::command]
async fn discover(app: Shared<'_>) -> Answer<Vec<Found>> {
    work(&app, "discover", |a| {
        let found = pair::discover(Duration::from_secs(4))?;
        a.log.add(format!("looked for headsets: {} found", found.len()));
        Ok(found)
    })
    .await
}

#[tauri::command]
async fn pair_headset(app: Shared<'_>, address: String) -> Answer<Approval> {
    work(&app, "pair_headset", move |a| {
        let answer = a.with_settings(|s| s.pair(&a.data, address.trim(), DEVKIT_PORT, SSH_PORT))?;
        a.log.add(format!("pairing: {answer:?}"));
        Ok(answer)
    })
    .await
}

#[tauri::command]
async fn frame_folders(app: Shared<'_>) -> Answer<Vec<SongFolder>> {
    work(&app, "frame_folders", |a| {
        a.with_settings(|s| {
            let link = Arc::new(connect(&a.data, s)?);
            let found = find_song_folders(&link)?;
            a.log.add(format!("song folders on the headset: {}", folders(&found)));
            Ok(found)
        })
    })
    .await
}

#[tauri::command]
async fn set_frame_folder(app: Shared<'_>, path: String) -> Answer<()> {
    work(&app, "set_frame_folder", move |a| {
        a.with_settings(|s| {
            s.frame_folder = Some(path);
            s.save(&a.data)
        })
    })
    .await
}

#[tauri::command]
async fn open_songs(app: Shared<'_>, demo: bool) -> Answer<Value> {
    work(&app, "open_songs", move |a| {
        *a.session.lock().map_err(text)? = None;
        let new = if demo {
            a.log.add("made-up songs opened");
            demo::open(&a.data).map_err(text)?
        } else {
            a.with_settings(|s| Session::open(&a.data, s, a.log.clone()))?
        };
        *a.session.lock().map_err(text)? = Some(new);
        a.snapshot()
    })
    .await
}

#[tauri::command]
async fn rescan(app: Shared<'_>) -> Answer<Value> {
    work(&app, "rescan", |a| {
        a.with_session(|s| s.scan())?;
        a.snapshot()
    })
    .await
}

#[tauri::command]
async fn preview(app: Shared<'_>, ids: Option<BTreeSet<String>>) -> Answer<Value> {
    work(&app, "preview", move |a| a.with_session(|s| Ok(serde_json::json!(s.preview_and_check(ids)?)))).await
}

#[derive(Clone, Serialize)]
struct Progress {
    done: usize,
    title: String,
}

#[tauri::command]
async fn run(app: Shared<'_>, handle: AppHandle) -> Answer<Outcome> {
    work(&app, "run", move |a| {
        a.stop.store(false, Ordering::SeqCst);
        a.with_session(|s| {
            s.run(|done, title| {
                let _ = handle.emit("progress", Progress { done, title: title.into() });
                !a.stop.load(Ordering::SeqCst)
            })
        })
    })
    .await
}

#[tauri::command]
fn stop(app: Shared<'_>) {
    app.stop.store(true, Ordering::SeqCst);
}

#[tauri::command]
async fn snapshot(app: Shared<'_>) -> Answer<Value> {
    work(&app, "snapshot", |a| a.snapshot()).await
}

/// The picture's bytes, or none.
#[tauri::command]
async fn cover(app: Shared<'_>, id: String) -> Answer<tauri::ipc::Response> {
    work(&app, "cover", move |a| a.with_session(|s| s.cover(&id)).map(tauri::ipc::Response::new)).await
}

#[tauri::command]
async fn decide(app: Shared<'_>, songs: Vec<(String, Device, Option<bool>)>) -> Answer<Value> {
    work(&app, "decide", move |a| {
        a.with_session(|s| s.decide(&songs))?;
        a.snapshot()
    })
    .await
}

#[tauri::command]
async fn ask_first(app: Shared<'_>, on: bool) -> Answer<Value> {
    work(&app, "ask_first", move |a| {
        a.with_session(|s| s.ask_first(on))?;
        a.snapshot()
    })
    .await
}

#[tauri::command]
async fn delete(app: Shared<'_>, ids: Vec<String>, devices: BTreeSet<Device>) -> Answer<Value> {
    work(&app, "delete", move |a| {
        a.with_session(|s| s.delete(&ids, &devices))?;
        a.snapshot()
    })
    .await
}

#[tauri::command]
async fn restore(app: Shared<'_>, device: Device, held: String) -> Answer<Value> {
    work(&app, "restore", move |a| {
        a.with_session(|s| s.restore(device, &held))?;
        a.snapshot()
    })
    .await
}

#[tauri::command]
async fn erase(app: Shared<'_>, songs: Vec<(Device, String)>) -> Answer<Value> {
    work(&app, "erase", move |a| {
        a.with_session(|s| s.erase(&songs))?;
        a.snapshot()
    })
    .await
}

/// False when the user changed their mind.
#[tauri::command]
async fn save_log(app: Shared<'_>, handle: AppHandle) -> Answer<bool> {
    work(&app, "save_log", move |a| {
        let ask = handle.dialog().file().set_file_name("mapmule-log.txt").add_filter("Text", &["txt"]);
        let Some(to) = ask.blocking_save_file() else { return Ok(false) };
        a.log.save_to(&to.into_path().map_err(text)?).map_err(|e| format!("The log could not be saved: {e}"))?;
        Ok(true)
    })
    .await
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data = app.path().app_local_data_dir()?;
            std::fs::create_dir_all(&data)?;
            let adopted = session::settings::adopt(&data);
            let log = Log::in_folder(&data);
            if let Err(e) = adopted {
                log.add(format!("the old setup could not be moved: {e}"));
            }
            log.add(format!("--- Mapmule {} started on {} {}", app.package_info().version, std::env::consts::OS, std::env::consts::ARCH));
            let crash = log.clone();
            std::panic::set_hook(Box::new(move |info| crash.add(format!("CRASH: {info}"))));
            app.manage(Arc::new(App { data, log, session: Mutex::new(None), settings: Mutex::new(()), stop: AtomicBool::new(false) }));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            setup, pc_folders, browse_pc_folder, set_pc_folder, discover, pair_headset, frame_folders,
            set_frame_folder, open_songs, rescan, preview, run, stop, snapshot, decide, ask_first, delete, restore, erase,
            save_log, cover
        ])
        .run(tauri::generate_context!())
        .expect("the window could not open");
}
