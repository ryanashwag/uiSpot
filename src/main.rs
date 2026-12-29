#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod fix;
mod job;
mod playlists;
mod system;
mod zoom;

use std::cell::RefCell;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use slint::winit_030::WinitWindowAccessor;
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
/// Where installers are published, for copies without their own update folder.
const RELEASES: &str = "https://github.com/ryanashwag/uiSpot/releases/latest";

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
    /// Of uiSpot-Setup.exe, as written by scripts/build.ps1.
    #[serde(default)]
    sha256: String,
}

/// What the Install update button was offered for. Only exactly this is run.
#[derive(Clone, PartialEq, Debug)]
struct Offer {
    path: PathBuf,
    build: u64,
    sha256: String,
}

/// A checked installer. The open file keeps anything from changing it until it
/// has been started.
#[derive(Debug)]
struct Installer {
    offer: Offer,
    _held: File,
}

/// Returns the installer to run, or None if this is already the newest build.
fn find_update(from: &Path) -> Result<Option<Installer>, String> {
    if !system::on_this_computer(from) {
        return Err(format!(
            "The update folder must be a full path on this computer, not {}",
            from.display()
        ));
    }
    let manifest = std::fs::read_to_string(from.join("latest.json"))
        .map_err(|_| format!("No build found in {}", from.display()))?;
    let latest: Latest = serde_json::from_str(manifest.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("latest.json is unreadable: {e}"))?;
    if latest.build <= this_build() {
        return Ok(None);
    }
    let path = from.join("uiSpot-Setup.exe");
    let mut file = OpenOptions::new()
        .read(true)
        // Others may read, but not write or delete.
        .share_mode(1)
        .open(&path)
        .map_err(|_| format!("{} is missing or in use", path.display()))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    let Some(sha256) =
        system::sha256(&bytes).filter(|sum| sum.eq_ignore_ascii_case(&latest.sha256))
    else {
        return Err("uiSpot-Setup.exe does not match latest.json. Build it again.".into());
    };
    Ok(Some(Installer { offer: Offer { path, build: latest.build, sha256 }, _held: file }))
}

/// Where settings and playlists are kept. A debug build can be pointed elsewhere
/// with UISPOT_DATA, to try things out without touching the real ones.
fn data_dir() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        if let Some(dir) = std::env::var_os("UISPOT_DATA") {
            return Some(dir.into());
        }
    }
    Some(dirs::config_dir()?.join("uiSpot"))
}

fn settings_file() -> Option<PathBuf> {
    Some(data_dir()?.join("settings.json"))
}

/// A missing file means nothing is set yet. A damaged one is set aside, so that
/// the next change does not overwrite what it held.
fn read_settings(file: &Path) -> Result<Settings, String> {
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(e) => return Err(format!("Could not read your settings: {e}")),
    };
    // Some editors start a file with a byte order mark.
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    serde_json::from_slice(text).map_err(|e| {
        let aside = file.with_extension("damaged.json");
        match std::fs::rename(file, &aside) {
            Ok(()) => format!(
                "Your settings could not be read ({e}). The file was renamed to {}.",
                aside.display()
            ),
            Err(why) => format!("Your settings could not be read ({e}) or set aside: {why}"),
        }
    })
}

fn write_settings(file: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Write aside and rename, so a crash leaves no half file.
    let part = file.with_extension("json.part");
    std::fs::write(&part, serde_json::to_string_pretty(settings)?)?;
    std::fs::rename(part, file)
}

fn load_settings() -> Result<Settings, String> {
    settings_file().map_or_else(|| Ok(Settings::default()), |file| read_settings(&file))
}

fn save_settings(settings: &Settings) -> std::io::Result<()> {
    settings_file().map_or(Ok(()), |file| write_settings(&file, settings))
}

/// The folder the Update button installs from, in a build of one's own.
fn update_folder(settings: Settings) -> Option<PathBuf> {
    settings.update_from.filter(|p| !p.as_os_str().is_empty())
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
    let saved = load_settings().and_then(|mut settings| {
        change(&mut settings);
        save_settings(&settings).map_err(|e| format!("Could not remember this setting: {e}"))
    });
    match saved {
        Ok(()) => ui.set_settings_error("".into()),
        Err(message) => show_settings_error(ui, message),
    }
}

fn show_settings_error(ui: &AppWindow, message: String) {
    ui.set_detail(message.as_str().into());
    ui.set_settings_error(message.into());
}

fn default_folder() -> PathBuf {
    dirs::audio_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Music")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("uiSpot")
}

/// Shows the Install update button. Nothing runs until it is pressed.
fn offer(ui: &AppWindow, offered: &RefCell<Option<Offer>>, found: Offer, status: &str) {
    let (path, build) = (found.path.display(), found.build);
    ui.set_status(status.into());
    ui.set_detail(format!("Install update runs {path} (build {build}) and reopens uiSpot.").into());
    ui.set_update_ready(true);
    *offered.borrow_mut() = Some(found);
}

fn update_failed(ui: &AppWindow, why: String) {
    ui.set_status("Update failed".into());
    ui.set_detail(why.into());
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

/// The engine to run. The installer gives each build's engine a folder of its
/// own (installer/uispot.iss), so that an update never writes into the one in
/// use. A development build has the plain engine\ folder.
fn engine_exe() -> PathBuf {
    engine_in(&app_dir(), this_build())
}

fn engine_in(dir: &Path, build: u64) -> PathBuf {
    let own = dir.join(format!("engine-{build}")).join("engine.exe");
    if own.is_file() {
        own
    } else {
        dir.join("engine").join("engine.exe")
    }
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
        ui.set_update_ready(false);
        ui.set_progress(0.0);
        ui.set_summary("".into());
        ui.set_status("Starting…".into());
        ui.set_detail("".into());
        self.job.lock().unwrap().folder = self.folder.borrow().clone();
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
            engine: engine_exe(),
        };
        *self.worker.borrow_mut() = Some(thread::spawn(move || run.start()));
    }

    /// Re-runs the failed or cancelled songs among `ids`, updating their rows.
    fn retry(&self, ui: &AppWindow, ids: Vec<String>) {
        if ui.get_busy() {
            return;
        }
        let (batches, songs): (_, Vec<_>) = {
            let mut job = self.job.lock().unwrap();
            let rows: Vec<usize> = job.start_retry(&ids).into_iter().map(|(i, _)| i).collect();
            let batches = job.plan(&rows, &self.folder.borrow());
            (batches, rows.iter().map(|&i| (i, job.songs[i].clone())).collect())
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
        self.search.start(ui, engine_exe(), id);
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
            (job.plan(&[i], &self.folder.borrow()), vec![(i, job.songs[i].clone())])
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
    if !system::only_instance() {
        return Ok(());
    }
    let ui = AppWindow::new()?;
    let settings = load_settings().unwrap_or_else(|why| {
        show_settings_error(&ui, why);
        Settings::default()
    });
    let app = Rc::new(App {
        folder: RefCell::new(settings.folder.clone().unwrap_or_else(default_folder)),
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
    let scale = settings.scale.unwrap_or(100);
    ui.set_local_updates(update_folder(settings).is_some());
    ui.set_songs(ModelRc::new(VecModel::<SongRow>::default()));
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
            // A new download replaces the list.
            *app.job.lock().unwrap() = Job::default();
            ui.set_songs(ModelRc::new(VecModel::<SongRow>::default()));
            app.start(&ui, vec![Batch { queries: vec![query], extra: Vec::new() }]);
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
            let Some(ui) = weak.upgrade() else { return };
            let current = app.folder.borrow().clone();
            // Owned by the window, which then cannot be used behind the dialog.
            let dialog = ui.window().with_winit_window(|window| {
                rfd::FileDialog::new().set_directory(&current).set_parent(window)
            });
            let Some(picked) = dialog.and_then(rfd::FileDialog::pick_folder) else { return };
            *app.folder.borrow_mut() = picked.clone();
            show_folder(&ui, &picked);
            remember(&ui, |settings| settings.folder = Some(picked));
        }
    });

    ui.on_open_folder({
        let app = app.clone();
        move || {
            let folder = app.folder.borrow().clone();
            if std::fs::create_dir_all(&folder).is_ok() {
                // Quoted by hand: Explorer splits an unquoted path at a comma.
                let quoted = format!("\"{}\"", folder.display());
                let _ = Command::new("explorer").raw_arg(quoted).spawn();
            }
        }
    });

    let offered = Rc::<RefCell<Option<Offer>>>::default();
    ui.on_update({
        let (weak, offered) = (ui.as_weak(), offered.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            if ui.get_busy() {
                return;
            }
            ui.set_detail("".into());
            ui.set_update_ready(false);
            let Some(from) = load_settings().ok().and_then(update_folder) else {
                if fix::open_url(RELEASES).is_ok() {
                    let version = env!("CARGO_PKG_VERSION");
                    ui.set_status(
                        format!("Opened the download page in your browser. You have {version}.")
                            .into(),
                    );
                } else {
                    ui.set_status("Could not open your browser".into());
                    ui.set_detail(format!("New versions are at {RELEASES}").into());
                }
                return;
            };
            match find_update(&from) {
                Ok(Some(setup)) => offer(&ui, &offered, setup.offer, "A newer build is ready"),
                Ok(None) => ui.set_status("You have the newest version".into()),
                Err(why) => update_failed(&ui, why),
            }
        }
    });

    ui.on_install_update({
        let weak = ui.as_weak();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            if ui.get_busy() {
                return;
            }
            ui.set_update_ready(false);
            ui.set_detail("".into());
            let Some(agreed) = offered.take() else { return };
            let Some(from) = load_settings().ok().and_then(update_folder) else { return };
            // Checked again, and still held open while it is started.
            let setup = match find_update(&from) {
                Ok(Some(setup)) => setup,
                Ok(None) => return ui.set_status("You have the newest version".into()),
                Err(why) => return update_failed(&ui, why),
            };
            if setup.offer != agreed {
                return offer(&ui, &offered, setup.offer, "The build changed. Install this one?");
            }
            let started = Command::new(&setup.offer.path)
                .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/UPDATE=1"])
                .spawn();
            match started {
                // Quit so the installer can replace our files; it reopens the app.
                Ok(_) => {
                    if let Some(leave) = UPDATE_STARTED.with(|done| done.borrow().clone()) {
                        leave();
                    }
                }
                Err(e) => update_failed(&ui, format!("Could not start the installer: {e}")),
            }
        }
    });

    let checker = playlists::setup(&ui, app.clone());

    // Ends the program here rather than by way of the event loop, which could keep
    // running with its window gone after a download.
    let leave: Rc<dyn Fn()> = Rc::new(move || {
        checker.shut_down();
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
    fn settings_survive_editing_by_hand() {
        let dir = std::env::temp_dir().join(format!("uispot-settings-{}", std::process::id()));
        let file = dir.join("settings.json");
        assert!(read_settings(&file).unwrap().folder.is_none());

        let settings = Settings { scale: Some(150), ..Default::default() };
        write_settings(&file, &settings).unwrap();
        write_settings(&file, &settings).unwrap();
        assert_eq!(read_settings(&file).unwrap().scale, Some(150));

        std::fs::write(&file, "\u{feff}{\"update_from\":\"C:\\\\dist\"}").unwrap();
        assert_eq!(read_settings(&file).ok().and_then(update_folder), Some(r"C:\dist".into()));

        // Single backslashes are not JSON: keep the file rather than lose it.
        std::fs::write(&file, r#"{"update_from":"C:\dist"}"#).unwrap();
        assert!(read_settings(&file).is_err());
        assert!(dir.join("settings.damaged.json").exists() && !file.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn installs_only_a_build_that_matches() {
        let dir = std::env::temp_dir().join(format!("uispot-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = |build: u64, sum: &str| {
            let text = format!(r#"{{"build": {build}, "sha256": "{sum}"}}"#);
            std::fs::write(dir.join("latest.json"), text).unwrap();
        };
        assert!(find_update(&dir).is_err(), "no latest.json");
        std::fs::write(dir.join("uiSpot-Setup.exe"), b"abc").unwrap();
        let sum = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";

        manifest(0, sum);
        assert!(find_update(&dir).unwrap().is_none(), "not newer");
        manifest(1, "");
        assert!(find_update(&dir).is_err(), "no checksum");
        manifest(1, sum);
        let setup = find_update(&dir).unwrap().unwrap();
        assert!(std::fs::write(&setup.offer.path, b"other").is_err(), "held while checked");
        drop(setup);
        std::fs::write(dir.join("uiSpot-Setup.exe"), b"other").unwrap();
        assert!(find_update(&dir).is_err(), "changed");
        assert!(find_update(Path::new("dist")).is_err(), "relative");

        // A held installer can still be started.
        std::fs::copy(std::env::var_os("ComSpec").unwrap(), dir.join("uiSpot-Setup.exe")).unwrap();
        let bytes = std::fs::read(dir.join("uiSpot-Setup.exe")).unwrap();
        manifest(1, &system::sha256(&bytes).unwrap());
        let setup = find_update(&dir).unwrap().unwrap();
        let agreed = setup.offer.clone();
        assert!(Command::new(&agreed.path).args(["/c", "exit 0"]).status().unwrap().success());
        drop(setup);

        // The offer no longer holds once the build or its contents change.
        let found = |dir: &Path| find_update(dir).unwrap().unwrap().offer;
        assert_eq!(found(&dir), agreed);
        manifest(2, &agreed.sha256);
        assert_ne!(found(&dir), agreed, "another build");
        std::fs::write(dir.join("uiSpot-Setup.exe"), b"abc").unwrap();
        manifest(1, sum);
        assert_ne!(found(&dir), agreed, "other contents");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn each_build_uses_its_own_engine() {
        let dir = std::env::temp_dir().join(format!("uispot-engine-{}", std::process::id()));
        let plain = dir.join("engine").join("engine.exe");
        assert_eq!(engine_in(&dir, 7), plain);
        std::fs::create_dir_all(dir.join("engine-7")).unwrap();
        std::fs::write(dir.join("engine-7").join("engine.exe"), "").unwrap();
        assert_eq!(engine_in(&dir, 7), dir.join("engine-7").join("engine.exe"));
        assert_eq!(engine_in(&dir, 8), plain);
        std::fs::remove_dir_all(dir).unwrap();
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
