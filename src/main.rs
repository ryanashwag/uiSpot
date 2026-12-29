#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod fix;
mod job;
mod now_playing;
mod playlists;
mod zoom;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use slint::{ModelRc, VecModel};

use engine::{Control, Run};
use job::{Batch, Job};

slint::include_modules!();

/// In the order of the list in ui/app.slint.
const FORMATS: [&str; 6] = ["mp3", "m4a", "opus", "flac", "ogg", "wav"];
/// spotDL bitrates, in the order of the list in ui/app.slint.
const QUALITIES: [&str; 3] = ["128k", "96k", "auto"];
/// Presets in engine/engine.py, in the order of the list in ui/app.slint.
const NAMES: [&str; 5] =
    ["artist-title", "title-artist", "title", "artist-folder", "artist-album-folder"];

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Settings {
    folder: Option<PathBuf>,
    /// Where newer builds appear, such as the dist folder of a local checkout.
    update_from: Option<PathBuf>,
    format: Option<String>,
    quality: Option<String>,
    name: Option<String>,
    lyrics: bool,
    overwrite: bool,
    /// Interface size in percent. Unset means 100.
    scale: Option<u32>,
}

/// Set by scripts/build.ps1; 0 for a plain `cargo build`.
fn this_build() -> u64 {
    option_env!("UISPOT_BUILD").and_then(|b| b.parse().ok()).unwrap_or(0)
}

#[derive(Deserialize)]
struct Latest {
    build: u64,
}

/// Returns the installer to run, or None if this is already the newest build.
fn find_update(from: &Path) -> Result<Option<PathBuf>, String> {
    let manifest = std::fs::read_to_string(from.join("latest.json"))
        .map_err(|_| format!("No build found in {}", from.display()))?;
    let latest: Latest = serde_json::from_str(manifest.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("latest.json is unreadable: {e}"))?;
    if latest.build <= this_build() {
        return Ok(None);
    }
    let setup = from.join("uiSpot-Setup.exe");
    if !setup.is_file() {
        return Err(format!("{} is missing", setup.display()));
    }
    Ok(Some(setup))
}

fn settings_file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("uiSpot").join("settings.json"))
}

fn load_settings() -> Settings {
    settings_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_settings(settings: &Settings) -> std::io::Result<()> {
    let Some(path) = settings_file() else { return Ok(()) };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(settings)?)
}

/// Where a remembered choice is in its list; the first entry if unknown.
fn index_of(list: &[&str], value: Option<&str>) -> usize {
    list.iter().position(|item| Some(*item) == value).unwrap_or(0)
}

fn pick(list: &[&'static str], index: i32) -> &'static str {
    list.get(index.max(0) as usize).copied().unwrap_or(list[0])
}

fn engine_options(format: &str, quality: &str, name: &str, lyrics: bool, overwrite: bool) -> Vec<String> {
    let mut options = vec![
        format!("--format={format}"),
        format!("--bitrate={quality}"),
        format!("--name={name}"),
    ];
    if lyrics {
        options.push("--lyrics".into());
    }
    if overwrite {
        options.push("--overwrite".into());
    }
    options
}

/// Changes the settings file, showing a failure on both screens.
fn remember(ui: &AppWindow, change: impl FnOnce(&mut Settings)) {
    let mut settings = load_settings();
    change(&mut settings);
    match save_settings(&settings) {
        Ok(()) => ui.set_settings_error("".into()),
        Err(e) => {
            let message = format!("Could not remember this setting: {e}");
            ui.set_detail(message.as_str().into());
            ui.set_settings_error(message.into());
        }
    }
}

fn default_folder() -> PathBuf {
    dirs::audio_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Music")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("uiSpot")
}

/// A long path with the middle left out, so the drive and the last folders show.
fn short_path(path: &str, max: usize) -> String {
    if path.chars().count() <= max {
        return path.to_string();
    }
    let parts: Vec<&str> = path.split('\\').collect();
    let head = parts[0];
    let mut tail = String::new();
    for part in parts.iter().skip(1).rev() {
        let longer = if tail.is_empty() { part.to_string() } else { format!("{part}\\{tail}") };
        if !tail.is_empty() && head.chars().count() + longer.chars().count() + 3 > max {
            break;
        }
        tail = longer;
    }
    let short = format!("{head}\\…\\{tail}");
    if tail.is_empty() || short.chars().count() >= path.chars().count() {
        path.to_string()
    } else {
        short
    }
}

fn show_folder(ui: &AppWindow, folder: &Path) {
    let full = folder.display().to_string();
    ui.set_folder_short(short_path(&full, 48).into());
    ui.set_folder(full.into());
}

/// The folder holding engine\ and tools\. UISPOT_DIR overrides it for development.
fn app_dir() -> PathBuf {
    std::env::var_os("UISPOT_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok()?.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The list and the one job that may be running over it.
struct App {
    folder: RefCell<PathBuf>,
    /// The unfinished-songs folder of the latest job.
    staging: RefCell<PathBuf>,
    job: Arc<Mutex<Job>>,
    control: RefCell<Arc<Mutex<Control>>>,
    worker: RefCell<Option<thread::JoinHandle<()>>>,
    search: fix::Search,
    /// The song the Fix screen is about.
    fixing: RefCell<String>,
}

impl App {
    fn start(&self, ui: &AppWindow, batches: Vec<Batch>) {
        let control = Arc::<Mutex<Control>>::default();
        *self.control.borrow_mut() = control.clone();
        ui.set_busy(true);
        ui.set_cancelling(false);
        ui.set_has_retryable(false);
        ui.set_progress(0.0);
        ui.set_summary("".into());
        ui.set_status("Starting…".into());
        ui.set_detail("".into());
        let run = Run {
            ui: ui.as_weak(),
            job: self.job.clone(),
            control,
            batches,
            folder: self.folder.borrow().clone(),
            staging: {
                let staging = engine::new_staging(&self.folder.borrow());
                *self.staging.borrow_mut() = staging.clone();
                staging
            },
            options: engine_options(
                pick(&FORMATS, ui.get_format_index()),
                pick(&QUALITIES, ui.get_quality_index()),
                pick(&NAMES, ui.get_name_index()),
                ui.get_lyrics(),
                ui.get_overwrite() && !self.job.lock().unwrap().add_only,
            ),
            engine: app_dir().join("engine").join("engine.exe"),
        };
        *self.worker.borrow_mut() = Some(thread::spawn(move || run.start()));
    }

    /// A new download, which replaces the list.
    fn download(&self, ui: &AppWindow, query: String) {
        *self.job.lock().unwrap() = Job::default();
        ui.set_songs(ModelRc::new(VecModel::<SongRow>::default()));
        self.start(ui, vec![Batch { queries: vec![query], extra: Vec::new() }]);
    }

    /// Re-runs the failed or cancelled songs among `ids`, updating their rows.
    fn retry(&self, ui: &AppWindow, ids: Vec<String>) {
        if ui.get_busy() {
            return;
        }
        let (batches, songs): (_, Vec<_>) = {
            let mut job = self.job.lock().unwrap();
            let rows: Vec<usize> = job.start_retry(&ids).into_iter().map(|(i, _)| i).collect();
            (job.plan(&rows), rows.iter().map(|&i| (i, job.songs[i].clone())).collect())
        };
        if songs.is_empty() {
            return;
        }
        engine::update_rows(ui, songs);
        self.start(ui, batches);
    }

    /// Opens the Fix screen for a finished song and searches for other audio.
    fn open_fix(&self, ui: &AppWindow, id: String) {
        if ui.get_busy() {
            return;
        }
        let song = {
            let job = self.job.lock().unwrap();
            job.position(&id).map(|i| job.songs[i].clone())
        };
        let Some(song) = song.filter(job::Song::fixable) else { return };
        ui.set_fix_title(song.title.as_str().into());
        ui.set_fix_artists(song.artists.as_str().into());
        ui.set_fix_length("".into());
        ui.set_fix_link("".into());
        ui.set_fix_link_error("".into());
        ui.set_show_settings(false);
        ui.set_show_fix(true);
        *self.fixing.borrow_mut() = id.clone();
        self.search.start(ui, app_dir().join("engine").join("engine.exe"), id);
    }

    fn close_fix(&self, ui: &AppWindow) {
        self.search.cancel();
        ui.set_show_fix(false);
    }

    /// Downloads the song on the Fix screen again, from `link`.
    fn use_link(&self, ui: &AppWindow, link: &str) {
        if ui.get_busy() {
            return;
        }
        let link = match fix::clean_link(link) {
            Ok(link) => link,
            Err(e) => return ui.set_fix_link_error(e.into()),
        };
        self.close_fix(ui);
        let (batches, songs) = {
            let mut job = self.job.lock().unwrap();
            let Some(i) = job.start_fix(&self.fixing.borrow(), link) else { return };
            (job.plan(&[i]), vec![(i, job.songs[i].clone())])
        };
        engine::update_rows(ui, songs);
        self.start(ui, batches);
    }

    /// On closing: stop a running download and remove what it left half-written.
    fn shut_down(&self) {
        self.search.cancel();
        let Some(worker) = self.worker.take() else { return };
        if worker.is_finished() {
            return;
        }
        self.control.borrow().lock().unwrap().cancel();
        // The job cleans up after itself; do it here if it cannot finish in time.
        for _ in 0..100 {
            if worker.is_finished() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        engine::remove_staging(&self.staging.borrow());
    }
}

thread_local! {
    /// Set once the window is ready; closes the app after an installer was started.
    static UPDATE_STARTED: RefCell<Option<Rc<dyn Fn()>>> = RefCell::default();
}

fn main() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let settings = load_settings();
    let app = Rc::new(App {
        folder: RefCell::new(settings.folder.unwrap_or_else(default_folder)),
        staging: RefCell::default(),
        job: Arc::default(),
        control: RefCell::default(),
        worker: RefCell::default(),
        search: fix::Search::default(),
        fixing: RefCell::default(),
    });
    show_folder(&ui, &app.folder.borrow());
    ui.set_format_index(index_of(&FORMATS, settings.format.as_deref()) as i32);
    ui.set_quality_index(index_of(&QUALITIES, settings.quality.as_deref()) as i32);
    ui.set_name_index(index_of(&NAMES, settings.name.as_deref()) as i32);
    ui.set_lyrics(settings.lyrics);
    ui.set_overwrite(settings.overwrite);
    ui.set_songs(ModelRc::new(VecModel::<SongRow>::default()));
    let scale = settings.scale.unwrap_or(100);
    ui.set_scale_index(zoom::index_of(scale) as i32);
    let size = zoom::Zoom::start(&ui, zoom::percent(zoom::index_of(scale) as i32));

    ui.on_scale_selected({
        let (weak, size) = (ui.as_weak(), size.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let percent = zoom::percent(ui.get_scale_index());
            size.set(&ui, percent);
            remember(&ui, |settings| settings.scale = Some(percent));
        }
    });

    ui.on_download({
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let query = ui.get_query().trim().to_string();
            if query.is_empty() || ui.get_busy() {
                return;
            }
            ui.global::<NowPlaying>().invoke_dismiss();
            app.download(&ui, query);
        }
    });

    ui.on_retry({
        let (weak, app) = (ui.as_weak(), app.clone());
        move |id| {
            let Some(ui) = weak.upgrade() else { return };
            app.retry(&ui, vec![id.into()]);
        }
    });

    ui.on_fix({
        let (weak, app) = (ui.as_weak(), app.clone());
        move |id| {
            let Some(ui) = weak.upgrade() else { return };
            app.open_fix(&ui, id.into());
        }
    });

    ui.on_fix_back({
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            app.close_fix(&ui);
        }
    });

    ui.on_fix_listen({
        let weak = ui.as_weak();
        move |link| {
            let Some(ui) = weak.upgrade() else { return };
            if let Err(e) = fix::open_link(&link) {
                ui.set_fix_link_error(e.into());
            }
        }
    });

    ui.on_fix_use({
        let (weak, app) = (ui.as_weak(), app.clone());
        move |link| {
            let Some(ui) = weak.upgrade() else { return };
            app.use_link(&ui, &link);
        }
    });

    ui.on_retry_failed({
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let ids = app.job.lock().unwrap().retryable_ids();
            app.retry(&ui, ids);
        }
    });

    ui.on_cancel({
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            if !ui.get_busy() {
                return;
            }
            ui.set_cancelling(true);
            ui.set_status("Cancelling…".into());
            app.control.borrow().lock().unwrap().cancel();
        }
    });

    ui.on_format_selected({
        let weak = ui.as_weak();
        move |format| {
            let Some(ui) = weak.upgrade() else { return };
            remember(&ui, |settings| settings.format = Some(format.into()));
        }
    });

    ui.on_settings_changed({
        let weak = ui.as_weak();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            remember(&ui, |settings| {
                settings.quality = Some(pick(&QUALITIES, ui.get_quality_index()).into());
                settings.name = Some(pick(&NAMES, ui.get_name_index()).into());
                settings.lyrics = ui.get_lyrics();
                settings.overwrite = ui.get_overwrite();
            });
        }
    });

    ui.on_choose_folder({
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            let current = app.folder.borrow().clone();
            let Some(picked) = rfd::FileDialog::new().set_directory(&current).pick_folder() else {
                return;
            };
            *app.folder.borrow_mut() = picked.clone();
            if let Some(ui) = weak.upgrade() {
                show_folder(&ui, &picked);
                remember(&ui, |settings| settings.folder = Some(picked));
            }
        }
    });

    ui.on_open_folder({
        let app = app.clone();
        move || {
            let folder = app.folder.borrow().clone();
            if std::fs::create_dir_all(&folder).is_ok() {
                let _ = Command::new("explorer").arg(folder).spawn();
            }
        }
    });

    ui.on_update({
        let weak = ui.as_weak();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            if ui.get_busy() {
                return;
            }
            let Some(from) = load_settings().update_from else {
                ui.set_status("Update failed".into());
                ui.set_detail(
                    "Get new versions from github.com/ryanashwag/uiSpot/releases".into(),
                );
                return;
            };
            ui.set_detail("".into());
            let started = find_update(&from).and_then(|setup| {
                let Some(setup) = setup else { return Ok(false) };
                Command::new(setup)
                    .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/UPDATE=1"])
                    .spawn()
                    .map(|_| true)
                    .map_err(|e| format!("Could not start the installer: {e}"))
            });
            match started {
                // Quit so the installer can replace our files; it reopens the app.
                Ok(true) => {
                    if let Some(leave) = UPDATE_STARTED.with(|done| done.borrow().clone()) {
                        leave();
                    }
                }
                Ok(false) => ui.set_status("You have the newest version".into()),
                Err(e) => {
                    ui.set_status("Update failed".into());
                    ui.set_detail(e.into());
                }
            }
        }
    });

    let checker = playlists::setup(&ui, app.clone());
    let finder = now_playing::setup(&ui, app_dir().join("engine").join("engine.exe"), {
        let app = app.clone();
        move |ui, link| app.download(ui, link)
    });

    // Ends the program here rather than by way of the event loop, which could keep
    // running with its window gone after a download.
    let leave: Rc<dyn Fn()> = Rc::new(move || {
        checker.shut_down();
        finder.cancel();
        app.shut_down();
        std::process::exit(0);
    });
    ui.window().on_close_requested({
        let leave = leave.clone();
        move || {
            leave();
            slint::CloseRequestResponse::HideWindow
        }
    });
    UPDATE_STARTED.with(|done| *done.borrow_mut() = Some(leave.clone()));

    ui.run()?;
    leave();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembered_choices() {
        assert_eq!(index_of(&FORMATS, None), 0);
        assert_eq!(index_of(&FORMATS, Some("flac")), 3);
        assert_eq!(index_of(&FORMATS, Some("exe")), 0);
        assert_eq!(pick(&QUALITIES, 2), "auto");
        assert_eq!(pick(&QUALITIES, -1), "128k");
    }

    #[test]
    fn old_settings_still_load() {
        let old: Settings = serde_json::from_str(r#"{"folder":"C:\\m","update_from":null}"#).unwrap();
        assert!(old.folder.is_some() && old.format.is_none() && old.quality.is_none());
        assert!(!old.lyrics && !old.overwrite);
    }

    #[test]
    fn long_paths_keep_both_ends() {
        assert_eq!(short_path(r"C:\Music", 48), r"C:\Music");
        let long = r"C:\Users\someone\Music\A collection\Road trips\uiSpot";
        assert_eq!(short_path(long, 30), r"C:\…\Road trips\uiSpot");
        assert_eq!(short_path(long, 5), r"C:\…\uiSpot");
    }

    #[test]
    fn options_for_the_engine() {
        assert_eq!(
            engine_options("mp3", "128k", "artist-title", false, false),
            ["--format=mp3", "--bitrate=128k", "--name=artist-title"]
        );
        let all = engine_options("m4a", "auto", "title", true, true);
        assert_eq!(all[3..], ["--lyrics", "--overwrite"]);
    }
}
