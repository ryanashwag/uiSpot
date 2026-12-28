#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use serde::{Deserialize, Serialize};

slint::include_modules!();

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Serialize, Deserialize, Default)]
struct Settings {
    folder: Option<PathBuf>,
    /// Where newer builds appear. Unset means the dist folder this app was built in.
    update_from: Option<PathBuf>,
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

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Event {
    Status { text: String },
    Progress { name: String, percent: u32, status: String },
    Done { ok: usize, failed: usize, errors: Vec<String> },
    Error { text: String },
}

/// Runs the engine for one query, forwarding its events to the window.
fn run_engine(ui: slint::Weak<AppWindow>, query: String, folder: PathBuf, pid: Arc<Mutex<Option<u32>>>) {
    let update = |f: Box<dyn FnOnce(AppWindow) + Send>| {
        let _ = ui.upgrade_in_event_loop(f);
    };
    let fail = |text: String| {
        update(Box::new(move |ui| {
            ui.set_status("Download failed".into());
            ui.set_detail(text.into());
            ui.set_busy(false);
        }));
    };

    let child = Command::new(app_dir().join("engine").join("engine.exe"))
        // "=" form so a query starting with "-" is not read as an option.
        .arg(format!("--query={query}"))
        .arg(format!("--out={}", folder.display()))
        .env("PYTHONUTF8", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => return fail(format!("Could not start the download engine: {e}")),
    };
    *pid.lock().unwrap() = Some(child.id());

    // Drain stderr so the engine never blocks, keeping the last lines for errors.
    let stderr = child.stderr.take().expect("stderr is piped");
    let tail = thread::spawn(move || {
        let mut lines = VecDeque::new();
        for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
            lines.push_back(String::from_utf8_lossy(&line).trim().to_string());
            if lines.len() > 4 {
                lines.pop_front();
            }
        }
        Vec::from(lines).join("\n")
    });

    let mut songs: HashMap<String, u32> = HashMap::new();
    let mut total = 1usize;
    let mut finished = false;
    let stdout = child.stdout.take().expect("stdout is piped");
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let Some(json) = line.strip_prefix("@@") else { continue };
        let Ok(event) = serde_json::from_str::<Event>(json) else { continue };
        match event {
            Event::Status { text } => {
                // "Downloading N song(s)…" tells us how many to average over.
                if let Some(n) = text.strip_prefix("Downloading ").and_then(|t| t.split(' ').next()) {
                    total = n.parse().unwrap_or(1).max(1);
                }
                update(Box::new(move |ui| ui.set_status(text.into())));
            }
            Event::Progress { name, percent, status } => {
                let detail = format!("{name}: {status}");
                songs.insert(name, percent.min(100));
                let overall = songs.values().sum::<u32>() as f32 / (total as f32 * 100.0);
                update(Box::new(move |ui| {
                    ui.set_progress(overall.min(1.0));
                    ui.set_detail(detail.into());
                }));
            }
            Event::Done { ok, failed, errors } => {
                finished = true;
                let status = if failed == 0 {
                    format!("Done: {ok} song(s) saved")
                } else {
                    format!("Finished: {ok} saved, {failed} failed")
                };
                update(Box::new(move |ui| {
                    ui.set_status(status.into());
                    ui.set_detail(errors.join("\n").into());
                    ui.set_busy(false);
                }));
            }
            Event::Error { text } => {
                finished = true;
                fail(text);
            }
        }
    }

    let _ = child.wait();
    *pid.lock().unwrap() = None;
    let tail = tail.join().unwrap_or_default();
    if !finished {
        fail(format!("The download engine stopped unexpectedly.\n{tail}"));
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let folder = Arc::new(Mutex::new(load_settings().folder.unwrap_or_else(default_folder)));
    let pid: Arc<Mutex<Option<u32>>> = Arc::default();
    ui.set_folder(folder.lock().unwrap().display().to_string().into());

    ui.on_download({
        let (weak, folder, pid) = (ui.as_weak(), folder.clone(), pid.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let query = ui.get_query().trim().to_string();
            if query.is_empty() || ui.get_busy() {
                return;
            }
            ui.set_busy(true);
            ui.set_progress(0.0);
            ui.set_status("Starting…".into());
            ui.set_detail("".into());
            let (weak, folder, pid) = (weak.clone(), folder.lock().unwrap().clone(), pid.clone());
            thread::spawn(move || run_engine(weak, query, folder, pid));
        }
    });

    ui.on_choose_folder({
        let (weak, folder) = (ui.as_weak(), folder.clone());
        move || {
            let current = folder.lock().unwrap().clone();
            let Some(picked) = rfd::FileDialog::new().set_directory(&current).pick_folder() else {
                return;
            };
            *folder.lock().unwrap() = picked.clone();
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
        let folder = folder.clone();
        move || {
            let folder = folder.lock().unwrap().clone();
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

    // Closing the window stops a running download, including ffmpeg and deno.
    if let Some(id) = *pid.lock().unwrap() {
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &id.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    Ok(())
}
