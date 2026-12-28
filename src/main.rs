#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod job;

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
use job::Job;

slint::include_modules!();

/// In the order of the list in ui/app.slint.
const FORMATS: [&str; 6] = ["mp3", "m4a", "opus", "flac", "ogg", "wav"];

#[derive(Serialize, Deserialize, Default)]
struct Settings {
    folder: Option<PathBuf>,
    /// Where newer builds appear. Unset means the dist folder this app was built in.
    update_from: Option<PathBuf>,
    format: Option<String>,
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

fn format_index(format: Option<&str>) -> usize {
    FORMATS.iter().position(|f| Some(*f) == format).unwrap_or(0)
}

fn default_folder() -> PathBuf {
    dirs::audio_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Music")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("uiSpot")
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
    job: Arc<Mutex<Job>>,
    control: RefCell<Arc<Mutex<Control>>>,
    worker: RefCell<Option<thread::JoinHandle<()>>>,
}

impl App {
    fn start(&self, ui: &AppWindow, batches: Vec<Vec<String>>) {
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
            format: FORMATS[(ui.get_format_index().max(0) as usize).min(FORMATS.len() - 1)].into(),
            engine: app_dir().join("engine").join("engine.exe"),
        };
        *self.worker.borrow_mut() = Some(thread::spawn(move || run.start()));
    }

    /// Re-runs the failed or cancelled songs among `ids`, updating their rows.
    fn retry(&self, ui: &AppWindow, ids: Vec<String>) {
        if ui.get_busy() {
            return;
        }
        let (queries, songs): (Vec<String>, Vec<_>) = {
            let mut job = self.job.lock().unwrap();
            let picked = job.start_retry(&ids);
            picked.into_iter().map(|(i, id)| (id, (i, job.songs[i].clone()))).unzip()
        };
        if queries.is_empty() {
            return;
        }
        engine::update_rows(ui, songs);
        self.start(ui, job::batches(queries, 30_000));
    }

    /// On closing: stop a running download and remove what it left half-written.
    fn shut_down(&self) {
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
        engine::remove_staging(&self.folder.borrow());
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let settings = load_settings();
    let app = Rc::new(App {
        folder: RefCell::new(settings.folder.unwrap_or_else(default_folder)),
        job: Arc::default(),
        control: RefCell::default(),
        worker: RefCell::default(),
    });
    ui.set_folder(app.folder.borrow().display().to_string().into());
    ui.set_format_index(format_index(settings.format.as_deref()) as i32);
    ui.set_songs(ModelRc::new(VecModel::<SongRow>::default()));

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
            app.start(&ui, vec![vec![query]]);
        }
    });

    ui.on_retry({
        let (weak, app) = (ui.as_weak(), app.clone());
        move |id| {
            let Some(ui) = weak.upgrade() else { return };
            app.retry(&ui, vec![id.into()]);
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
            let mut settings = load_settings();
            settings.format = Some(format.into());
            if let (Err(e), Some(ui)) = (save_settings(&settings), weak.upgrade()) {
                ui.set_detail(format!("Could not remember this format: {e}").into());
            }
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
            let mut settings = load_settings();
            settings.folder = Some(picked.clone());
            let saved = save_settings(&settings);
            if let Some(ui) = weak.upgrade() {
                ui.set_folder(picked.display().to_string().into());
                if let Err(e) = saved {
                    ui.set_detail(format!("Could not remember this folder: {e}").into());
                }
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
            let from = load_settings()
                .update_from
                .unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "\\dist")));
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
                    let _ = slint::quit_event_loop();
                }
                Ok(false) => ui.set_status("You have the newest version".into()),
                Err(e) => {
                    ui.set_status("Update failed".into());
                    ui.set_detail(e.into());
                }
            }
        }
    });

    ui.run()?;
    app.shut_down();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembered_format() {
        assert_eq!(format_index(None), 0);
        assert_eq!(format_index(Some("flac")), 3);
        assert_eq!(format_index(Some("exe")), 0);
        let old: Settings = serde_json::from_str(r#"{"folder":"C:\\m","update_from":null}"#).unwrap();
        assert!(old.format.is_none() && old.folder.is_some());
    }
}
