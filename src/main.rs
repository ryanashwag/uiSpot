#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ask;
mod describe;
mod engine;
mod files;
mod fix;
mod import;
mod job;
mod links;
mod notify;
mod now_playing;
mod playlists;
mod privacy;
mod queue;
mod release;
mod report;
mod search;
mod system;
mod taskbar;
mod view;
mod zoom;

use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, Once};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State, Theme, WebviewWindow, WindowEvent};

use engine::{Control, Ended, Run};
use job::{Batch, Job, Ran, Stop};
use notify::Over;
use report::{Facts, Failure};
use queue::{Answered, Item, Queue, Turns};
use view::{Fix, Snapshot, Ui, View};

/// The choices offered for each setting; the first is the default.
const FORMATS: [&str; 7] = ["mp3", "m4a", "opus", "flac", "ogg", "wav", ORIGINAL];
/// YouTube's own sound, copied instead of converted. See `file_type`.
const ORIGINAL: &str = "original";
/// spotDL bitrates.
const QUALITIES: [&str; 3] = ["128k", "96k", "auto"];
/// Presets in engine/engine.py.
const NAMES: [&str; 5] =
    ["artist-title", "title-artist", "title", "artist-folder", "artist-album-folder"];
const THEMES: [&str; 3] = ["system", "light", "dark"];
/// Where installers are published, for copies without their own update folder.
const RELEASES: &str = "https://github.com/ryanashwag/uiSpot/releases/latest";
/// How long after the window shows GitHub is asked for a newer version.
const RELEASE_DELAY: Duration = Duration::from_secs(4);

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
    /// Light, dark, or whatever Windows uses.
    theme: Option<String>,
    /// Say when downloads finish. Unset means yes.
    notify: Option<bool>,
    /// Say when a newer version is out. Unset means yes.
    tell_new_versions: Option<bool>,
    /// The newer version whose notice was closed.
    seen_version: Option<String>,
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

fn queue_file() -> Option<PathBuf> {
    Some(data_dir()?.join("queue.json"))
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
        match files::set_aside(file) {
            Ok(aside) => format!(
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

/// A remembered or requested choice; the first one if it is not in the list.
fn one_of(list: &[&'static str], value: Option<&str>) -> &'static str {
    list.iter().copied().find(|item| Some(*item) == value).unwrap_or(list[0])
}

/// The kind of file a chosen format makes. For the original that is m4a: AAC sound
/// can be had even when YouTube refuses the usual way in. Opus is missing then,
/// so an opus file would have to be converted.
fn file_type(format: &str) -> &str {
    if format == ORIGINAL { "m4a" } else { format }
}

fn engine_options(format: &str, quality: &str, name: &str, lyrics: bool, overwrite: bool) -> Vec<String> {
    // With "auto" the engine copies sound that is already of the wanted kind.
    let quality = if format == ORIGINAL { "auto" } else { quality };
    let format = file_type(format);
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

/// Changes the settings file, showing a failure on the screen.
fn remember(ui: &Ui, change: impl FnOnce(&mut Settings)) {
    let saved = load_settings().and_then(|mut settings| {
        change(&mut settings);
        save_settings(&settings).map_err(|e| format!("Could not remember this setting: {e}"))
    });
    ui.update(|view| match saved {
        Ok(()) => view.settings_error.clear(),
        Err(message) => show_settings_error(view, message),
    });
}

fn show_settings_error(view: &mut View, message: String) {
    view.detail = message.clone();
    view.settings_error = message;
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

/// Asks GitHub for a newer version, a few seconds from now. `wanted` is asked
/// right before: the switch may be off by then.
fn look_for_release(
    url: String,
    delay: Duration,
    wanted: impl Fn() -> bool + Send + 'static,
    found: impl FnOnce(String) + Send + 'static,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        thread::sleep(delay);
        if !wanted() {
            return;
        }
        if let Some(version) = release::ask(url, env!("CARGO_PKG_VERSION")) {
            found(version);
        }
    })
}

/// The list, the one job that may be running over it, and what waits.
struct App {
    handle: AppHandle,
    /// The unfinished-songs folder of the latest job.
    staging: Mutex<PathBuf>,
    job: Arc<Mutex<Job>>,
    control: Mutex<Arc<Mutex<Control>>>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
    /// Locked first: before the job, the control and the screen.
    turns: Mutex<Turns>,
    describer: describe::Describer,
    lookup: search::Search,
    search: fix::Search,
    /// The song the Fix screen is about.
    fixing: Mutex<String>,
    finder: now_playing::Finder,
    checker: playlists::Checker,
    importer: import::Importer,
    /// The update the Install update button is about.
    offered: Mutex<Option<Offer>>,
    /// Held while looking for an update.
    updating: Mutex<()>,
    asker: ask::Asker,
    /// The settings file could not be read at the start, so a switch may be off
    /// that looks on.
    settings_unread: bool,
    /// GitHub is asked once each time uiSpot opens.
    asked_release: Once,
}

impl App {
    /// Starts job number `number`. Only with `turns` locked, so that the job
    /// cannot end before its thread is noted. `asked`: the user started it;
    /// `anew`: as a new download, not to try or fix something again.
    fn start(&self, ui: &Ui, number: u64, mut batches: Vec<Batch>, asked: bool, anew: bool) {
        let control = Arc::<Mutex<Control>>::default();
        *self.control.lock().unwrap() = control.clone();
        let (folder, quality, name, lyrics, overwrite) = ui.update(|view| {
            view.busy = true;
            view.job = number;
            if anew {
                view.asked_job = number;
            }
            view.cancelling = false;
            view.has_retryable = false;
            view.update_ready = false;
            view.update_status.clear();
            view.progress = 0.0;
            view.summary.clear();
            view.status = "Starting…".into();
            // Moving on by itself, what went wrong before stays to be read.
            if asked {
                view.detail.clear();
                view.note.clear();
            }
            let folder = PathBuf::from(&view.folder);
            (folder, view.quality.clone(), view.name.clone(), view.lyrics, view.overwrite)
        });
        for batch in &mut batches {
            let replace = overwrite && !batch.add_only;
            let options = engine_options(&batch.format, &quality, &name, lyrics, replace);
            batch.extra.extend(options);
        }
        {
            let mut job = self.job.lock().unwrap();
            job.folder = folder.clone();
            job.ran = Ran { quality: quality.clone(), name: name.clone() };
        }
        let staging = engine::new_staging(&folder);
        *self.staging.lock().unwrap() = staging.clone();
        let handle = self.handle.clone();
        let run = Run {
            ui: ui.clone(),
            ended: Box::new(move |ended| {
                let (app, ui) = (handle.state::<App>(), handle.state::<Ui>());
                app.job_ended(&ui, number, ended);
            }),
            job: self.job.clone(),
            control,
            batches,
            folder,
            staging,
            engine: engine_exe(),
        };
        *self.worker.lock().unwrap() = Some(thread::spawn(move || run.start()));
    }

    /// Starts the next one in the queue, if it may. `asked`: the user started it.
    fn advance(&self, ui: &Ui, turns: &mut Turns, asked: bool) -> bool {
        let Some((number, item)) = turns.next() else { return false };
        self.job.lock().unwrap().begin();
        // Queued songs are a new download whether or not it started by itself.
        self.start(ui, number, vec![item.batch()], asked, true);
        true
    }

    /// Writes the queue to disk and shows it.
    fn publish(&self, ui: &Ui, turns: &Turns) {
        if let Some(Err(e)) = queue_file().map(|file| turns.queue.save(&file)) {
            ui.update(|view| {
                // A full disk is the reason for both, and has already been said.
                if !view.detail.contains("disk is full") {
                    view.detail = format!("Could not save your queue: {e}");
                }
            });
        }
        let queue = turns.queue.view();
        // Nothing waits any more, so nothing waits for the user.
        if !queue.paused && ui.read(|view| view.stopped) {
            ui.update(|view| view.stopped = false);
        }
        let card = turns.asks.card();
        if ui.read(|view| view.ask != card) {
            ui.update(|view| view.ask = card);
        }
        ui.set_queue(queue);
    }

    /// Puts an artist in line to be asked about, unless it waits in the queue
    /// already. `known` is its row, if it had one.
    fn ask_about(&self, ui: &Ui, turns: &mut Turns, link: &str, known: Option<&Item>) {
        if turns.queue.waits(link) {
            ui.update(|view| view.add_note("Already waiting in the queue."));
            return;
        }
        let (name, cover) = known.map(|i| (i.name.clone(), i.cover.clone())).unwrap_or_default();
        turns.asks.ask(link, &name, cover);
    }

    fn job_ended(&self, ui: &Ui, number: u64, ended: Ended) {
        // Set if this was the last download.
        let mut over = None;
        {
            let mut turns = self.turns.lock().unwrap();
            let item = turns.queue.running().cloned();
            // Closing, the link stays in the queue file.
            let Some(paused) = turns.end(number, ended.stop, ended.listed) else { return };
            // Read under `turns`, which Cancel takes too: pressed until now, it counts.
            let cancelled = self.control.lock().unwrap().lock().unwrap().cancelled();
            // Short links that turned out to be artists: asked about, now that
            // they are out of the queue.
            let known = item.as_ref().filter(|_| ended.artists.len() == 1);
            for link in &ended.artists {
                self.ask_about(ui, &mut turns, link, known);
            }
            let message = match (&item, ended.why, ended.stop) {
                (_, _, Some(stop)) if paused => Some(stop.queue().to_string()),
                (Some(item), Some(why), _) => Some(format!("{}: {why}", item.label())),
                _ => None,
            };
            if let Some(message) = message {
                let (link, format) = match &item {
                    Some(item) => (item.url.clone(), item.format.clone()),
                    None => (String::new(), ui.read(|view| view.format.clone())),
                };
                // Read before the next download sets its own.
                let ran = self.job.lock().unwrap().ran_for(&format);
                let failure = Failure::job(&message, &link, &format, ran, &ended.cause);
                ui.update(|view| {
                    view.stopped = paused;
                    view.show_failure(failure);
                });
            }
            if let Some(item) = item.as_ref().filter(|item| !item.list.is_empty()) {
                let job = self.job.lock().unwrap();
                let song = job.position(&item.url).map(|i| &job.songs[i]);
                let done = |song: &&job::Song| matches!(song.state, job::State::Saved | job::State::Skipped);
                let file = song.filter(done).and_then(|song| song.file.clone());
                drop(job);
                self.checker.downloaded(ui, &item.list, &item.url, file);
            }
            // The window stays busy from one job to the next.
            if !self.advance(ui, &mut turns, false) {
                let (counts, unlisted) = self.job.lock().unwrap().take_tally();
                // Only a question to show for it is nothing to announce.
                let asking = !ended.artists.is_empty() && counts.total == 0 && unlisted == 0;
                over = (!asking).then_some(Over {
                    counts,
                    unlisted,
                    paused: ended.stop.filter(|_| paused),
                    stopped: ended.stop.filter(|&stop| !paused && stop != Stop::Offline),
                    cancelled,
                });
                ui.update(|view| {
                    view.busy = false;
                    // A Cancel that came too late to stop anything has left its words.
                    view.cancelling = false;
                    view.status = if paused { "Paused".into() } else { ended.status };
                });
            }
            self.publish(ui, &turns);
        }
        // Windows is asked and told with nothing locked.
        if let Some(over) = over {
            let enabled = ui.read(|view| view.notify);
            if let Some(notice) = notify::notice(&over, enabled, system::is_active()) {
                let handle = self.handle.clone();
                // Asked again right before it is shown: much may have changed.
                let wanted = move || {
                    let (app, ui) = (handle.state::<App>(), handle.state::<Ui>());
                    let quiet = app.turns.lock().unwrap().quiet_since(number);
                    quiet && ui.read(|view| view.notify) && !system::is_active()
                };
                notify::show(notice, app_dir().join("icon.png"), Box::new(wanted));
            }
        }
        self.checker.job_ended(ui, ended.sync_waiting, ended.synced);
        self.describer.kick(&self.handle);
        self.asker.kick(&self.handle, false);
    }

    /// Puts links in the queue, starting at once if nothing is in the way.
    /// Returns how many were added.
    fn add(&self, ui: &Ui, items: Vec<Item>) -> usize {
        let added = {
            let mut turns = self.turns.lock().unwrap();
            if turns.closing() {
                return 0;
            }
            let added = self.queue_up(ui, &mut turns, items);
            self.publish(ui, &turns);
            added
        };
        self.describer.kick(&self.handle);
        added
    }

    /// The part of `add` that is done with `turns` locked.
    fn queue_up(&self, ui: &Ui, turns: &mut Turns, items: Vec<Item>) -> usize {
        let idle = !turns.busy();
        let added = turns.queue.add(items);
        if added > 0 {
            ui.update(|view| view.stopped = false);
        }
        if added > 0 && idle {
            turns.queue.resume();
            self.advance(ui, turns, true);
        }
        added
    }

    /// The answer to question `number` about an artist. A number that is no
    /// longer the one on screen does nothing.
    fn answer(&self, ui: &Ui, number: u64, yes: bool) -> Submitted {
        let mut said = Submitted::default();
        {
            let mut turns = self.turns.lock().unwrap();
            let format = ui.read(|view| view.format.clone());
            match turns.answer(number, yes, &format) {
                Answered::Late => return said,
                Answered::No => {}
                Answered::Waiting => {
                    ui.update(|view| view.add_note("Already waiting in the queue."));
                }
                Answered::Yes(item) => {
                    let name = if item.name.is_empty() { "the artist" } else { &item.name };
                    said.announce = format!("Added {name} to the downloads.");
                    self.queue_up(ui, &mut turns, vec![item]);
                }
            }
            self.publish(ui, &turns);
        }
        self.describer.kick(&self.handle);
        self.asker.kick(&self.handle, false);
        said
    }

    /// Starts a job that is not from the queue, if none is running. `prepare`
    /// sets up the list and says what to run. `anew`: not a retry or a fix.
    fn run_now(
        &self,
        ui: &Ui,
        anew: bool,
        prepare: impl FnOnce(&mut Job) -> Option<Vec<Batch>>,
    ) -> bool {
        let mut turns = self.turns.lock().unwrap();
        if turns.busy() || turns.closing() {
            return false;
        }
        let Some(batches) = prepare(&mut self.job.lock().unwrap()) else { return false };
        let Some(number) = turns.claim() else { return false };
        self.start(ui, number, batches, true, anew);
        true
    }

    /// Empties the list on the screen. The files stay.
    fn clear_songs(&self, ui: &Ui) {
        let turns = self.turns.lock().unwrap();
        if turns.busy() || turns.closing() {
            return;
        }
        *self.job.lock().unwrap() = Job::default();
        ui.clear_songs();
        ui.update(|view| {
            view.status.clear();
            view.has_retryable = false;
        });
    }

    /// Stops job `number`, if it is still the one running.
    fn cancel(&self, ui: &Ui, number: u64) {
        let turns = self.turns.lock().unwrap();
        if !turns.is_current(number) {
            return;
        }
        ui.update(|view| {
            view.cancelling = true;
            view.status = "Cancelling…".into();
        });
        self.control.lock().unwrap().lock().unwrap().cancel();
    }

    /// Re-runs the failed or cancelled songs among `ids`, updating their rows.
    fn retry(&self, ui: &Ui, ids: Vec<String>) {
        let folder = PathBuf::from(ui.read(|view| view.folder.clone()));
        self.run_now(ui, false, |job| {
            let rows: Vec<usize> = job.start_retry(&ids).into_iter().map(|(i, _)| i).collect();
            if rows.is_empty() {
                return None;
            }
            ui.update_songs(rows.iter().map(|&i| (i, job.songs[i].clone())).collect());
            Some(job.plan(&rows, &folder))
        });
    }

    /// Opens the Fix screen for a finished song and searches for other audio.
    fn open_fix(&self, ui: &Ui, id: String) {
        if ui.read(|view| view.busy) {
            return;
        }
        let song = {
            let job = self.job.lock().unwrap();
            job.position(&id).map(|i| job.songs[i].clone())
        };
        let Some(song) = song.filter(job::Song::fixable) else { return };
        ui.update(|view| {
            view.fix = Fix {
                open: true,
                title: song.title.clone(),
                artists: song.artists.clone(),
                ..Default::default()
            };
        });
        *self.fixing.lock().unwrap() = id.clone();
        self.search.start(ui, engine_exe(), id);
    }

    fn close_fix(&self, ui: &Ui) {
        self.search.cancel();
        ui.update(|view| view.fix.open = false);
    }

    /// Downloads the song on the Fix screen again, from `link`.
    fn use_link(&self, ui: &Ui, link: &str) {
        if ui.read(|view| view.busy) {
            return;
        }
        let link = match fix::clean_link(link) {
            Ok(link) => link,
            Err(e) => return ui.update(|view| view.fix.link_error = e.into()),
        };
        self.close_fix(ui);
        let (folder, format) =
            ui.read(|view| (PathBuf::from(&view.folder), view.format.clone()));
        let id = self.fixing.lock().unwrap().clone();
        self.run_now(ui, false, |job| {
            let i = job.start_fix(&id, link, &format)?;
            ui.update_songs(vec![(i, job.songs[i].clone())]);
            Some(job.plan(&[i], &folder))
        });
    }

    /// On closing: stop a running download and remove what it left half-written.
    fn shut_down(&self) {
        // First, so that no ending job starts the next one.
        let worker = {
            let mut turns = self.turns.lock().unwrap();
            turns.close();
            self.control.lock().unwrap().lock().unwrap().cancel();
            self.worker.lock().unwrap().take()
        };
        self.asker.shut_down();
        self.importer.shut_down();
        self.handle.state::<Ui>().close_taskbar();
        notify::withdraw();
        self.checker.shut_down();
        self.finder.cancel();
        self.search.cancel();
        self.lookup.stop();
        self.describer.shut_down();
        let Some(worker) = worker else { return };
        // The job cleans up after itself; do it here if it cannot finish in time.
        for _ in 0..100 {
            if worker.is_finished() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        engine::remove_staging(&self.staging.lock().unwrap());
    }
}

/// Ends the program here rather than by way of the event loop.
fn leave(app: &AppHandle) -> ! {
    app.state::<App>().shut_down();
    app.cleanup_before_exit();
    std::process::exit(0);
}

/// Colours the title bar to match; the page follows its own `data-theme`.
fn apply_theme(window: &WebviewWindow, theme: &str) {
    let _ = window.set_theme(match theme {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        _ => None,
    });
}

/// Plays a downloaded song in the default player, or shows it in Explorer.
/// The path comes from the engine, never from the page.
fn open_file(ui: &Ui, file: Option<PathBuf>, show: bool) {
    // Only ever audio, so opening it cannot run a program.
    let audio = |f: &PathBuf| {
        let ext = f.extension().and_then(|e| e.to_str()).unwrap_or_default();
        f.is_file() && FORMATS.iter().any(|a| ext.eq_ignore_ascii_case(a))
    };
    let done = match file.filter(audio) {
        None => Err("That file is no longer there.".to_string()),
        Some(file) if show => opener::reveal(file).map_err(|e| format!("Could not open Explorer: {e}")),
        Some(file) => opener::open(file).map_err(|e| format!("Could not play the song: {e}")),
    };
    if let Err(why) = done {
        ui.update(|view| view.detail = why);
    }
}

#[tauri::command]
fn song_file(app: State<App>, ui: State<Ui>, id: String, show: bool) {
    let file = {
        let job = app.job.lock().unwrap();
        job.position(&id).and_then(|i| job.songs[i].file.clone())
    };
    open_file(&ui, file, show);
}

#[tauri::command]
fn list_file(app: State<App>, ui: State<Ui>, url: String, id: String, show: bool) {
    open_file(&ui, app.checker.file(&url, &id), show);
}

#[tauri::command]
fn snapshot(ui: State<Ui>) -> Snapshot {
    ui.snapshot()
}

/// The page is drawn; show the window without a blank flash first.
#[tauri::command]
fn ready(window: WebviewWindow, app: State<App>, ui: State<Ui>) {
    let _ = window.show();
    // A copy with its own update folder has its own way of updating.
    if app.settings_unread || ui.read(|view| view.local_updates) {
        return;
    }
    let Some(url) = release::address(RELEASES) else { return };
    app.asked_release.call_once(|| {
        let (asked, told) = (ui.inner().clone(), ui.inner().clone());
        look_for_release(
            url,
            RELEASE_DELAY,
            move || asked.read(|view| view.tell_new),
            // Whether it is shown is decided with the switch as it is by then.
            move |version| told.update(|view| view.found_version = version),
        );
    });
}

/// What became of the text in the box.
#[derive(Serialize, Default)]
struct Submitted {
    /// It was taken, so the box can be emptied.
    clear: bool,
    /// For screen readers.
    announce: String,
    /// An artist is now asked about.
    asking: bool,
}

/// The Download or Add button: links are queued, anything else is searched for.
#[tauri::command]
fn download(app: State<App>, ui: State<Ui>, query: String) -> Submitted {
    let found = match links::parse(&query) {
        links::Parsed::Nothing => return Submitted::default(),
        links::Parsed::Name(name) => {
            app.lookup.start(&ui, engine_exe(), name);
            return Submitted::default();
        }
        links::Parsed::Links(found) => found,
    };
    app.lookup.close(&ui);
    let format = ui.read(|view| view.format.clone());
    let item = |url: &String| Item { url: url.clone(), format: format.clone(), ..Default::default() };
    // An artist is every song of theirs: asked about, never just added.
    let (artists, others): (Vec<&String>, Vec<&String>) =
        found.links.iter().partition(|url| links::kind(url) == "Artist");
    let added = app.add(&ui, others.iter().map(|url| item(url)).collect());
    let mut waiting = others.len() - added;
    let asking = !artists.is_empty() && {
        let mut asked = false;
        {
            let mut turns = app.turns.lock().unwrap();
            for url in artists {
                if turns.queue.waits(url) {
                    waiting += 1;
                } else if !turns.closing() {
                    turns.asks.ask(url, "", None);
                    asked = true;
                }
            }
            app.publish(&ui, &turns);
        }
        app.asker.kick(&app.handle, false);
        asked
    };
    let report = links::report(&found, added, waiting);
    let announce = if !report.is_empty() {
        ui.update(|view| view.detail = report);
        String::new()
    } else if added > 0 {
        format!("Added {added} to the downloads.")
    } else {
        String::new()
    };
    Submitted { clear: added > 0 || asking, announce, asking }
}

/// One of the songs found by name was picked.
#[tauri::command]
fn search_pick(app: State<App>, ui: State<Ui>, url: String) -> Submitted {
    // Only what is on the screen, whatever the page sends.
    let (format, hit) = ui.read(|view| {
        let hit = view.search.results.iter().find(|hit| hit.url == url).cloned();
        (view.format.clone(), hit)
    });
    let Some(hit) = hit else { return Submitted::default() };
    app.lookup.close(&ui);
    let name = hit.title.clone();
    let item = Item {
        url: hit.url,
        format,
        name: hit.title,
        detail: hit.artists,
        cover: hit.cover,
        ..Default::default()
    };
    if app.add(&ui, vec![item]) == 0 {
        ui.update(|view| view.detail = "Already waiting in the queue.".into());
        return Submitted::default();
    }
    Submitted { clear: true, announce: format!("Added {name} to the downloads."), asking: false }
}

/// Yes or Cancel on the question about an artist.
#[tauri::command]
fn ask_answer(app: State<App>, ui: State<Ui>, number: u64, yes: bool) -> Submitted {
    app.answer(&ui, number, yes)
}

/// Try again, on a question that found no connection.
#[tauri::command]
fn ask_again(app: State<App>, ui: State<Ui>, number: u64) {
    {
        let mut turns = app.turns.lock().unwrap();
        if turns.asks.current().is_none_or(|q| q.number != number || !q.offline) {
            return;
        }
        turns.asks.update(number, |q| {
            q.offline = false;
            q.counting = true;
        });
        app.publish(&ui, &turns);
    }
    app.asker.kick(&app.handle, true);
}

/// The notice about a newer version was closed: not again for that one.
fn close_notice(ui: &Ui) {
    let version = ui.update(|view| {
        view.seen_version = view.found_version.clone();
        view.seen_version.clone()
    });
    if !version.is_empty() {
        remember(ui, |s| s.seen_version = Some(version));
    }
}

#[tauri::command]
fn dismiss_version(ui: State<Ui>) {
    close_notice(&ui);
}

/// Get it: opens the download page. The address is fixed, never one that was
/// answered, and nothing is installed.
#[tauri::command]
fn get_new_version(ui: State<Ui>) {
    close_notice(&ui);
    if fix::open_url(RELEASES).is_err() {
        ui.update(|view| view.detail = format!("New versions are at {RELEASES}"));
    }
}

#[tauri::command]
fn search_close(app: State<App>, ui: State<Ui>) {
    app.lookup.close(&ui);
}

#[tauri::command]
fn queue_remove(app: State<App>, ui: State<Ui>, id: u64) {
    let mut turns = app.turns.lock().unwrap();
    turns.queue.remove(id);
    app.publish(&ui, &turns);
}

#[tauri::command]
fn queue_clear(app: State<App>, ui: State<Ui>) {
    {
        let mut turns = app.turns.lock().unwrap();
        turns.queue.clear();
        app.publish(&ui, &turns);
    }
    app.describer.cancel();
}

#[tauri::command]
fn songs_clear(app: State<App>, ui: State<Ui>) {
    app.clear_songs(&ui);
}

/// The Start button of a paused queue.
#[tauri::command]
fn queue_start(app: State<App>, ui: State<Ui>) {
    let mut turns = app.turns.lock().unwrap();
    turns.queue.resume();
    app.advance(&ui, &mut turns, true);
    app.publish(&ui, &turns);
}

/// The From Spotify screen was opened, or Check again pressed.
#[tauri::command]
fn spotify_find(app: State<App>, ui: State<Ui>) {
    app.finder.start(&ui, engine_exe());
}

/// The From Spotify screen was left.
#[tauri::command]
fn spotify_leave(app: State<App>) {
    app.finder.cancel();
}

/// Downloads the song that was found, or queues it. True if it started at once.
#[tauri::command]
fn spotify_download(app: State<App>, ui: State<Ui>) -> bool {
    let Some(found) = app.finder.take() else { return false };
    let busy = ui.read(|view| view.busy);
    let format = ui.read(|view| view.format.clone());
    let item = Item {
        url: found.url,
        format,
        name: found.title,
        detail: found.artist,
        cover: found.cover,
        ..Default::default()
    };
    let added = app.add(&ui, vec![item]) > 0;
    let started = added && !busy;
    if !started {
        ui.update(|view| {
            view.spotify.ready = false;
            view.spotify.status =
                if added { "Added to the queue." } else { "Already waiting in the queue." }.into();
        });
    }
    started
}

#[tauri::command]
fn retry(app: State<App>, ui: State<Ui>, id: String) {
    app.retry(&ui, vec![id]);
}

#[tauri::command]
fn retry_failed(app: State<App>, ui: State<Ui>) {
    let ids = app.job.lock().unwrap().retryable_ids();
    app.retry(&ui, ids);
}

#[tauri::command]
fn cancel(app: State<App>, ui: State<Ui>, job: u64) {
    app.cancel(&ui, job);
}

#[tauri::command]
fn dismiss(ui: State<Ui>) {
    ui.update(|view| {
        // The ordinary message waits behind the other one.
        if view.detail.is_empty() {
            view.note.clear();
        } else {
            view.detail.clear();
        }
    });
}

/// Shows one song's error in the message box.
#[tauri::command]
fn explain(app: State<App>, ui: State<Ui>, id: String) {
    let failure = {
        let job = app.job.lock().unwrap();
        job.position(&id).and_then(|i| Failure::of(&job.songs[i]))
    };
    if let Some(failure) = failure {
        ui.update(|view| view.show_failure(failure));
    }
}

/// The text about failure `number`, for the page to put on the clipboard. None
/// if that is not the message in the box.
#[tauri::command]
fn copy_details(ui: State<Ui>, number: u64) -> Option<String> {
    // Nothing if another failure has taken its place since the button was pressed.
    let failure = ui.read(|view| view.failure_numbered(number).cloned())?;
    let internal = engine_exe().with_file_name("_internal");
    let facts = Facts {
        build: this_build(),
        windows: system::windows_version(),
        spotdl: report::package_version(&internal, "spotdl"),
        ytdlp: report::package_version(&internal, "yt_dlp"),
    };
    Some(report::text(&failure, &facts, &report::private()))
}

#[tauri::command]
fn fix_open(app: State<App>, ui: State<Ui>, id: String) {
    app.open_fix(&ui, id);
}

#[tauri::command]
fn fix_close(app: State<App>, ui: State<Ui>) {
    app.close_fix(&ui);
}

#[tauri::command]
fn fix_listen(ui: State<Ui>, url: String) {
    if let Err(e) = fix::open_link(&url) {
        ui.update(|view| view.fix.link_error = e.into());
    }
}

#[tauri::command]
fn fix_use(app: State<App>, ui: State<Ui>, url: String) {
    app.use_link(&ui, &url);
}

/// One setting changed on screen.
#[derive(Deserialize)]
#[serde(tag = "key", content = "value", rename_all = "lowercase")]
enum Change {
    Format(String),
    Quality(String),
    Name(String),
    Lyrics(bool),
    Overwrite(bool),
    Notify(bool),
    NewVersions(bool),
    Theme(String),
    Scale(u32),
}

#[tauri::command]
fn set_setting(window: WebviewWindow, ui: State<Ui>, change: Change) {
    match change {
        Change::Format(value) => {
            let value = one_of(&FORMATS, Some(&value)).to_string();
            ui.update(|view| view.format = value.clone());
            remember(&ui, |s| s.format = Some(value));
        }
        Change::Quality(value) => {
            let value = one_of(&QUALITIES, Some(&value)).to_string();
            ui.update(|view| view.quality = value.clone());
            remember(&ui, |s| s.quality = Some(value));
        }
        Change::Name(value) => {
            let value = one_of(&NAMES, Some(&value)).to_string();
            ui.update(|view| view.name = value.clone());
            remember(&ui, |s| s.name = Some(value));
        }
        Change::Lyrics(on) => {
            ui.update(|view| view.lyrics = on);
            remember(&ui, |s| s.lyrics = on);
        }
        Change::Overwrite(on) => {
            ui.update(|view| view.overwrite = on);
            remember(&ui, |s| s.overwrite = on);
        }
        Change::Notify(on) => {
            ui.update(|view| view.notify = on);
            remember(&ui, |s| s.notify = Some(on));
        }
        Change::NewVersions(on) => {
            ui.update(|view| view.tell_new = on);
            remember(&ui, |s| s.tell_new_versions = Some(on));
        }
        Change::Theme(value) => {
            let value = one_of(&THEMES, Some(&value)).to_string();
            apply_theme(&window, &value);
            ui.update(|view| view.theme = value.clone());
            remember(&ui, |s| s.theme = Some(value));
        }
        Change::Scale(percent) => {
            let percent = zoom::valid(percent);
            let old = ui.update(|view| std::mem::replace(&mut view.scale, percent));
            zoom::set(&window, old, percent);
            remember(&ui, |s| s.scale = Some(percent));
        }
    }
}

// Async, so the dialog does not block the window's own thread.
#[tauri::command]
async fn choose_folder(window: WebviewWindow, ui: State<'_, Ui>) -> Result<(), ()> {
    let current = ui.read(|view| view.folder.clone());
    let dialog = rfd::AsyncFileDialog::new().set_parent(&window).set_directory(current);
    if let Some(picked) = dialog.pick_folder().await {
        let picked = picked.path().to_path_buf();
        ui.update(|view| view.folder = picked.display().to_string());
        remember(&ui, |settings| settings.folder = Some(picked));
    }
    Ok(())
}

#[tauri::command]
fn open_folder(ui: State<Ui>) {
    let folder = PathBuf::from(ui.read(|view| view.folder.clone()));
    if std::fs::create_dir_all(&folder).is_ok() {
        // Quoted by hand: Explorer splits an unquoted path at a comma.
        let quoted = format!("\"{}\"", folder.display());
        let _ = Command::new("explorer").raw_arg(quoted).spawn();
    }
}

/// Reports on an update, next to its button.
fn say_update(ui: &Ui, status: &str, detail: String) {
    ui.update(|view| {
        // A running download reports in the same place.
        if !view.busy {
            view.update_status = status.into();
            view.detail = detail;
        }
    });
}

/// Turns the button into Install update. Nothing runs until it is pressed again.
fn offer(app: &App, ui: &Ui, found: Offer, status: &str) {
    let (path, build) = (found.path.display(), found.build);
    let detail = format!("Install update runs {path} (build {build}) and reopens uiSpot.");
    // Stored first, so that the button never shows without it.
    *app.offered.lock().unwrap() = Some(found);
    ui.update(|view| {
        // A download may have started while the installer was being checked.
        if !view.busy {
            view.update_status = status.into();
            view.detail = detail;
            view.update_ready = true;
        }
    });
}

/// Looks for a newer version, without installing it.
#[tauri::command]
async fn update(app: State<'_, App>, ui: State<'_, Ui>) -> Result<(), ()> {
    // One check at a time; checking the installer takes a moment.
    let Ok(_one) = app.updating.try_lock() else { return Ok(()) };
    if ui.read(|view| view.busy) {
        return Ok(());
    }
    ui.update(|view| view.update_ready = false);
    say_update(&ui, "", String::new());
    let Some(from) = load_settings().ok().and_then(update_folder) else {
        if fix::open_url(RELEASES).is_ok() {
            let version = env!("CARGO_PKG_VERSION");
            let status = format!("Opened the download page in your browser. You have {version}.");
            say_update(&ui, &status, String::new());
        } else {
            let detail = format!("New versions are at {RELEASES}");
            say_update(&ui, "Could not open your browser", detail);
        }
        return Ok(());
    };
    match find_update(&from) {
        Ok(Some(setup)) => offer(&app, &ui, setup.offer, "A newer build is ready"),
        Ok(None) => say_update(&ui, "You have the newest version", String::new()),
        Err(why) => say_update(&ui, "Update failed", why),
    }
    Ok(())
}

/// Runs the installer that was offered, and only that one.
#[tauri::command]
fn install_update(handle: AppHandle, app: State<App>, ui: State<Ui>) {
    if ui.read(|view| view.busy) {
        return;
    }
    ui.update(|view| view.update_ready = false);
    say_update(&ui, "", String::new());
    let Some(agreed) = app.offered.lock().unwrap().take() else { return };
    let Some(from) = load_settings().ok().and_then(update_folder) else { return };
    // Checked again, and still held open while it is started.
    let setup = match find_update(&from) {
        Ok(Some(setup)) => setup,
        Ok(None) => return say_update(&ui, "You have the newest version", String::new()),
        Err(why) => return say_update(&ui, "Update failed", why),
    };
    if setup.offer != agreed {
        return offer(&app, &ui, setup.offer, "The build changed. Install this one?");
    }
    let started = Command::new(&setup.offer.path)
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/UPDATE=1"])
        .spawn();
    match started {
        // Quit so the installer can replace our files; it reopens the app.
        Ok(_) => leave(&handle),
        Err(e) => {
            say_update(&ui, "Update failed", format!("Could not start the installer: {e}"))
        }
    }
}

#[tauri::command]
fn lists_opened(app: State<App>, ui: State<Ui>) {
    app.checker.opened(&ui);
}

#[tauri::command]
fn list_open(app: State<App>, ui: State<Ui>, url: String) {
    app.checker.open(&ui, &url);
}

#[tauri::command]
fn list_songs(app: State<App>, url: String) -> Vec<playlists::ListSong> {
    app.checker.songs(&url)
}

#[tauri::command]
fn list_add(app: State<App>, ui: State<Ui>, link: String) -> playlists::Added {
    app.checker.add(&ui, &link)
}

#[tauri::command]
fn list_remove(app: State<App>, ui: State<Ui>, url: String) {
    app.checker.remove(&ui, &url);
}

#[tauri::command]
fn lists_check(app: State<App>, ui: State<Ui>) {
    app.checker.check_all(&ui);
}

#[tauri::command]
fn list_sync(app: State<App>, ui: State<Ui>, url: String) -> bool {
    app.checker.sync(&ui, &app, vec![url])
}

/// Downloads one song of a saved list, or puts it in the queue.
#[tauri::command]
fn list_download(app: State<App>, ui: State<Ui>, url: String, id: String) {
    let song = app.checker.songs(&url).into_iter().find(|song| song.id == id);
    // Lists checked by an older version lack links.
    let Some(song) = song.filter(|song| links::canonical(&song.id).as_ref() == Ok(&song.id)) else {
        return;
    };
    let item = Item {
        url: song.id,
        format: ui.read(|view| view.format.clone()),
        name: song.title,
        detail: song.artists,
        list: url,
        ..Default::default()
    };
    app.add(&ui, vec![item]);
}

#[tauri::command]
fn lists_sync(app: State<App>, ui: State<Ui>) -> bool {
    app.checker.sync(&ui, &app, app.checker.all_urls())
}

fn setup(handle: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let (settings, problem) = match load_settings() {
        Ok(settings) => (settings, None),
        Err(why) => (Settings::default(), Some(why)),
    };
    let mut view = View {
        folder: settings.folder.clone().unwrap_or_else(default_folder).display().to_string(),
        format: one_of(&FORMATS, settings.format.as_deref()).into(),
        quality: one_of(&QUALITIES, settings.quality.as_deref()).into(),
        name: one_of(&NAMES, settings.name.as_deref()).into(),
        lyrics: settings.lyrics,
        overwrite: settings.overwrite,
        notify: settings.notify.unwrap_or(true),
        tell_new: settings.tell_new_versions.unwrap_or(true),
        seen_version: settings.seen_version.clone().unwrap_or_default(),
        version: env!("CARGO_PKG_VERSION").into(),
        theme: one_of(&THEMES, settings.theme.as_deref()).into(),
        scale: zoom::valid(settings.scale.unwrap_or(100)),
        status: "Ready".into(),
        ..Default::default()
    };
    view.local_updates = update_folder(settings).is_some();
    let settings_unread = problem.is_some();
    if let Some(why) = problem {
        show_settings_error(&mut view, why);
    }

    // The only files the page may show: the cover pictures.
    let scope = handle.asset_protocol_scope();
    scope.allow_directory(std::env::temp_dir().join("uiSpot-covers"), false)?;
    if let Some(dir) = data_dir() {
        scope.allow_directory(dir.join("playlist-covers"), false)?;
    }

    let window = handle.get_webview_window("main").ok_or("no window")?;
    apply_theme(&window, &view.theme);
    if view.scale != 100 {
        zoom::set(&window, 100, view.scale);
    }

    now_playing::watch();
    let queue = queue_file().map(|file| Queue::load(&file, &FORMATS)).unwrap_or_default();
    let ui = Ui::new(handle.clone(), view);
    ui.set_queue(queue.view());
    handle.manage(ui);
    handle.manage(App {
        handle: handle.clone(),
        turns: Mutex::new(Turns::new(queue)),
        describer: Default::default(),
        lookup: Default::default(),
        staging: Mutex::default(),
        job: Arc::default(),
        control: Mutex::default(),
        worker: Mutex::default(),
        search: fix::Search::default(),
        fixing: Mutex::default(),
        finder: now_playing::Finder::default(),
        checker: playlists::Checker::load(),
        importer: Default::default(),
        offered: Mutex::default(),
        updating: Mutex::default(),
        asker: Default::default(),
        settings_unread,
        asked_release: Once::new(),
    });
    // Names still missing for what was waiting.
    handle.state::<App>().describer.kick(handle);
    Ok(())
}

fn main() {
    if !system::only_instance() {
        return;
    }
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            snapshot,
            ready,
            download,
            search_pick,
            search_close,
            ask_answer,
            ask_again,
            dismiss_version,
            get_new_version,
            queue_remove,
            queue_clear,
            songs_clear,
            queue_start,
            spotify_find,
            spotify_leave,
            spotify_download,
            retry,
            retry_failed,
            cancel,
            dismiss,
            explain,
            copy_details,
            fix_open,
            fix_close,
            fix_listen,
            fix_use,
            set_setting,
            choose_folder,
            open_folder,
            update,
            install_update,
            lists_opened,
            list_add,
            list_open,
            list_songs,
            list_file,
            song_file,
            list_remove,
            lists_check,
            list_sync,
            list_download,
            lists_sync,
            import::import_pick,
            import::import_read,
            import::import_drop,
            import::import_add,
            import::import_cancel,
            import::open_exportify,
        ])
        .setup(|app| setup(app.handle()))
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { .. } = event {
                leave(window.app_handle());
            }
        })
        .run(tauri::generate_context!())
        .expect("uiSpot could not start");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembered_choices() {
        assert_eq!(one_of(&FORMATS, None), "mp3");
        assert_eq!(one_of(&FORMATS, Some("flac")), "flac");
        assert_eq!(one_of(&FORMATS, Some("original")), ORIGINAL);
        assert_eq!(one_of(&FORMATS, Some("exe")), "mp3");
        assert_eq!(one_of(&THEMES, Some("dark")), "dark");
    }

    #[test]
    fn old_settings_still_load() {
        let old: Settings = serde_json::from_str(r#"{"folder":"C:\\m","update_from":null}"#).unwrap();
        assert!(old.folder.is_some() && old.format.is_none() && old.theme.is_none());
        assert!(!old.lyrics && !old.overwrite);
        // Saved before there was such a setting: it is on.
        assert_eq!(old.notify, None);
        let off: Settings = serde_json::from_str(r#"{"notify":false}"#).unwrap();
        assert_eq!(off.notify, Some(false));
        assert!(old.tell_new_versions.is_none() && old.seen_version.is_none());
        let kept = r#"{"tell_new_versions":false,"seen_version":"0.3.0"}"#;
        let kept: Settings = serde_json::from_str(kept).unwrap();
        assert_eq!((kept.tell_new_versions, kept.seen_version.as_deref()), (Some(false), Some("0.3.0")));
    }

    #[test]
    fn github_is_asked_only_if_still_wanted() {
        let ask = |wanted: bool| {
            let (send, asked) = std::sync::mpsc::channel();
            // Nobody listens here: what matters is whether it is asked at all.
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let thread = look_for_release(url, Duration::ZERO, move || wanted, move |v| {
                let _ = send.send(v);
            });
            let started = std::time::Instant::now();
            let mut connected = false;
            while !thread.is_finished() && started.elapsed() < Duration::from_secs(5) {
                connected |= listener.accept().is_ok();
                thread::sleep(Duration::from_millis(10));
            }
            connected |= listener.accept().is_ok();
            assert!(asked.try_recv().is_err());
            connected
        };
        assert!(!ask(false));
        assert!(ask(true));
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
    fn options_for_the_engine() {
        assert_eq!(
            engine_options("mp3", "128k", "artist-title", false, false),
            ["--format=mp3", "--bitrate=128k", "--name=artist-title"]
        );
        let all = engine_options("m4a", "auto", "title", true, true);
        assert_eq!(all[3..], ["--lyrics", "--overwrite"]);
        // Whatever the quality setting says, the original is not converted.
        assert_eq!(
            engine_options(ORIGINAL, "96k", "title", false, false),
            ["--format=m4a", "--bitrate=auto", "--name=title"]
        );
    }
}
