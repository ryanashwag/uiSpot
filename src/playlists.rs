//! The Playlists screen: the saved list, checking it for new songs, and syncing.

use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};

use crate::engine::{Control, CREATE_NO_WINDOW};
use crate::job::{self, Job};
use crate::{
    data_dir, engine_exe, pick, App, AppWindow, PlaylistCard, PlaylistStore, FORMATS, NAMES,
};

/// Twice the size a cover is drawn at, for high-DPI screens.
const THUMB: u32 = 320;
/// A lookup that has not answered by now is stopped.
const CHECK_LIMIT: Duration = Duration::from_secs(300);

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
struct Playlist {
    url: String,
    name: String,
    /// Our own copy of the picture; the engine's is in the temp folder.
    cover: Option<PathBuf>,
    total: Option<usize>,
    new: usize,
    /// The folder, format and naming `new` was counted with.
    counted_with: String,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Library {
    playlists: Vec<Playlist>,
}

#[derive(Deserialize)]
struct Found {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    cover: String,
    #[serde(default)]
    songs: Vec<FoundSong>,
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
struct FoundSong {
    have: bool,
}

/// The settings that decide where a song is saved.
#[derive(Clone)]
struct Where {
    folder: String,
    format: &'static str,
    name: &'static str,
}

impl Where {
    fn now(ui: &AppWindow) -> Self {
        Where {
            folder: ui.get_folder().into(),
            format: pick(&FORMATS, ui.get_format_index()),
            name: pick(&NAMES, ui.get_name_index()),
        }
    }

    fn key(&self) -> String {
        format!("{}|{}|{}", self.folder, self.format, self.name)
    }
}

#[derive(Default)]
struct State {
    library: Library,
    queue: VecDeque<String>,
    checking: Option<String>,
    /// Problems from the latest checks, by link.
    errors: HashMap<String, String>,
    /// Waiting for the running download to end before being checked again.
    synced: Vec<String>,
    /// Decoded covers, so redrawing the grid does not read every file again.
    pictures: HashMap<PathBuf, SharedPixelBuffer<Rgba8Pixel>>,
    /// The lookup that is running; cancelled when the app closes.
    control: Control,
}

pub struct Checker(Arc<Mutex<State>>);

impl Checker {
    /// On closing: stop a lookup that is still running.
    pub fn shut_down(&self) {
        self.0.lock().unwrap().control.cancel();
    }
}

/// The link without tracking and language parts, or None if it is not a list.
fn clean_link(text: &str) -> Option<String> {
    let text = text.trim();
    let text = text.split(['?', '#']).next()?.trim_end_matches('/');
    let rest = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://")).unwrap_or(text);
    let (host, path) = rest.split_once('/')?;
    // Short links are resolved by the engine.
    if host == "spotify.link" && !path.is_empty() {
        return Some(format!("https://spotify.link/{path}"));
    }
    if host != "open.spotify.com" {
        return None;
    }
    let mut parts: Vec<&str> = path.split('/').collect();
    if parts[0].starts_with("intl-") {
        parts.remove(0);
    }
    match parts[..] {
        [kind @ ("playlist" | "album"), id]
            if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            Some(format!("https://open.spotify.com/{kind}/{id}"))
        }
        _ => None,
    }
}

/// A missing file is an empty list; a damaged one is set aside, not overwritten.
fn load(file: &Path) -> Library {
    let Ok(text) = std::fs::read_to_string(file) else { return Library::default() };
    match serde_json::from_str::<Library>(text.trim_start_matches('\u{feff}')) {
        Ok(mut library) => {
            library.playlists.retain(|p| !p.url.is_empty());
            library
        }
        Err(e) => {
            eprintln!("Damaged {}: {e}", file.display());
            let _ = std::fs::rename(file, file.with_extension("damaged.json"));
            Library::default()
        }
    }
}

fn store(file: &Path, library: &Library) -> std::io::Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Write aside and rename, so a crash leaves no half list.
    let part = file.with_extension("json.part");
    std::fs::write(&part, serde_json::to_string_pretty(library)?)?;
    std::fs::rename(part, file)
}

fn save(ui: &AppWindow, library: &Library) {
    let Some(dir) = data_dir() else { return };
    if let Err(e) = store(&dir.join("playlists.json"), library) {
        ui.global::<PlaylistStore>()
            .set_message(format!("Could not save your playlists: {e}").into());
    }
}

/// Where the app keeps its own copies of list pictures.
fn covers_dir() -> Option<PathBuf> {
    Some(data_dir()?.join("playlist-covers"))
}

/// True if `cover` is a file directly in `dir`. The path comes from the saved
/// list, so nothing else may be deleted on its say-so.
fn is_own_cover(cover: &Path, dir: &Path) -> bool {
    cover.file_name().is_some() && cover.parent() == Some(dir)
}

/// Copies a cover out of the temp folder.
fn keep_cover(url: &str, from: &Path) -> Option<PathBuf> {
    let dir = covers_dir()?;
    let mut hasher = DefaultHasher::new();
    url.hash(&mut hasher);
    let to = dir.join(format!("{:016x}.{}", hasher.finish(), from.extension()?.to_str()?));
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::copy(from, &to).ok()?;
    Some(to)
}

fn thumbnail(path: &Path) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let picture = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let small = picture.thumbnail(THUMB, THUMB).into_rgba8();
    Some(SharedPixelBuffer::clone_from_slice(small.as_raw(), small.width(), small.height()))
}

/// The line under a card's name, and whether it has new songs.
fn describe(playlist: &Playlist, key: &str, error: Option<&String>) -> (String, bool) {
    if let Some(error) = error {
        return (error.clone(), false);
    }
    let Some(total) = playlist.total else { return ("Not checked".into(), false) };
    let songs = if total == 1 { "1 song".into() } else { format!("{total} songs") };
    if playlist.counted_with != key {
        (format!("{songs} · Not checked"), false)
    } else if playlist.new > 0 {
        (format!("{songs} · {} new", playlist.new), true)
    } else {
        (format!("{songs} · Up to date"), false)
    }
}

/// Rebuilds the grid from the state.
fn show(ui: &AppWindow, state: &mut State) {
    for path in state.library.playlists.iter().filter_map(|p| p.cover.as_ref()) {
        if !state.pictures.contains_key(path) {
            if let Some(pixels) = thumbnail(path) {
                state.pictures.insert(path.clone(), pixels);
            }
        }
    }
    let key = Where::now(ui).key();
    let cards: Vec<PlaylistCard> = state
        .library
        .playlists
        .iter()
        .map(|p| {
            let checking = state.checking.as_ref() == Some(&p.url);
            let (mut info, has_new) = describe(p, &key, state.errors.get(&p.url));
            if checking {
                info = "Checking…".into();
            } else if state.queue.contains(&p.url) {
                info = "Waiting to be checked".into();
            }
            let pixels = p.cover.as_ref().and_then(|c| state.pictures.get(c)).cloned();
            PlaylistCard {
                url: p.url.as_str().into(),
                name: if p.name.is_empty() { &p.url } else { &p.name }.into(),
                info: info.into(),
                has_new: has_new && !checking,
                checking,
                has_cover: pixels.is_some(),
                cover: pixels.map(Image::from_rgba8).unwrap_or_default(),
            }
        })
        .collect();
    let screen = ui.global::<PlaylistStore>();
    screen.set_cards(ModelRc::new(VecModel::from(cards)));
    screen.set_checking(state.checking.is_some());
}

/// Asks the engine what is in a list. Always returns within CHECK_LIMIT.
fn look_up(url: &str, place: &Where, state: &Mutex<State>) -> Result<Found, String> {
    let mut command = Command::new(engine_exe());
    command
        .arg("--list-only")
        .arg(format!("--query={url}"))
        .arg(format!("--out={}", place.folder))
        // Required by the engine; nothing is written there.
        .arg(format!("--staging={}", std::env::temp_dir().join("uiSpot-list").display()))
        .arg(format!("--format={}", place.format))
        .arg(format!("--name={}", place.name))
        .env("PYTHONUTF8", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let mut child: Child = {
        let mut state = state.lock().unwrap();
        if state.control.cancelled() {
            return Err("Closing".into());
        }
        state.control.spawn(&mut command).map_err(|e| format!("Could not start the engine: {e}"))?
    };

    let mut stdout = child.stdout.take().expect("stdout is piped");
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = BufReader::new(&mut stdout).read_to_end(&mut bytes);
        bytes
    });
    let started = Instant::now();
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(None) if started.elapsed() < CHECK_LIMIT => thread::sleep(Duration::from_millis(100)),
            Ok(None) => {
                timed_out = true;
                state.lock().unwrap().control.kill();
                let _ = child.wait();
                break;
            }
            _ => break,
        }
    }
    state.lock().unwrap().control.ended();
    if timed_out {
        return Err("The check took too long".into());
    }
    read_answer(&reader.join().unwrap_or_default())
}

fn read_answer(output: &[u8]) -> Result<Found, String> {
    let found = output
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Found>(line.trim_end().strip_prefix("@@")?).ok())
        .find(|f| f.kind == "playlist" || f.kind == "error");
    match found {
        Some(found) if found.kind == "playlist" => Ok(found),
        Some(error) => Err(error.text),
        None => Err("The check failed".into()),
    }
}

/// Writes one check's answer into the list.
fn apply(library: &mut Library, url: &str, found: &Found, key: &str) {
    // Removed while it was being checked.
    let Some(i) = library.playlists.iter().position(|p| p.url == url) else { return };
    // A short link turns into the full one, which may be listed already.
    let full = clean_link(&found.url).unwrap_or_else(|| url.to_string());
    if full != url && library.playlists.iter().any(|p| p.url == full) {
        library.playlists.remove(i);
        return;
    }
    let playlist = &mut library.playlists[i];
    playlist.url = full;
    playlist.name = found.name.clone();
    if let Some(cover) = keep_cover(&playlist.url, Path::new(&found.cover)) {
        playlist.cover = Some(cover);
    }
    playlist.total = Some(found.songs.len());
    playlist.new = found.songs.iter().filter(|s| !s.have).count();
    playlist.counted_with = key.to_string();
}

/// Starts checking the next queued list, if none is being checked.
fn next_check(ui: &AppWindow, state: &Arc<Mutex<State>>) {
    let mut locked = state.lock().unwrap();
    if locked.checking.is_none() && !locked.control.cancelled() {
        if let Some(url) = locked.queue.pop_front() {
            locked.checking = Some(url.clone());
            locked.errors.remove(&url);
            let (weak, state, place) = (ui.as_weak(), state.clone(), Where::now(ui));
            thread::spawn(move || {
                let answer = look_up(&url, &place, &state);
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    {
                        let mut state = state.lock().unwrap();
                        state.checking = None;
                        match answer {
                            Ok(found) => {
                                apply(&mut state.library, &url, &found, &place.key());
                                // The picture files may have been replaced.
                                state.pictures.clear();
                                save(&ui, &state.library);
                            }
                            Err(why) => {
                                state.errors.insert(url, why);
                            }
                        }
                    }
                    next_check(&ui, &state);
                });
            });
        }
    }
    show(ui, &mut locked);
}

fn check(ui: &AppWindow, state: &Arc<Mutex<State>>, urls: Vec<String>) {
    {
        let mut state = state.lock().unwrap();
        for url in urls {
            if !state.queue.contains(&url) {
                state.queue.push_back(url);
            }
        }
    }
    next_check(ui, state);
}

fn all_urls(state: &Mutex<State>) -> Vec<String> {
    state.lock().unwrap().library.playlists.iter().map(|p| p.url.clone()).collect()
}

/// Runs the normal download job for these lists on the Home screen.
fn sync(ui: &AppWindow, app: &App, state: &Mutex<State>, urls: Vec<String>) {
    // A short link is only known to be a list once a check has resolved it.
    let mut urls = urls;
    urls.retain(|url| !url.starts_with("https://spotify.link/"));
    if ui.get_busy() {
        return;
    }
    if urls.is_empty() {
        let message = "Press Check all first, so that the short link can be looked up.";
        ui.global::<PlaylistStore>().set_message(message.into());
        return;
    }
    state.lock().unwrap().synced = urls.clone();
    ui.global::<PlaylistStore>().set_shown(false);
    let mut fresh = Job::default();
    fresh.add_only = true;
    *app.job.lock().unwrap() = fresh;
    ui.set_songs(ModelRc::new(VecModel::<crate::SongRow>::default()));
    let batches = job::batches(urls, 30_000)
        .into_iter()
        .map(|queries| job::Batch { queries, extra: Vec::new() })
        .collect();
    app.start(ui, batches);
}

pub fn setup(ui: &AppWindow, app: Rc<App>) -> Checker {
    let library = data_dir().map(|d| load(&d.join("playlists.json"))).unwrap_or_default();
    let state = Arc::new(Mutex::new(State { library, ..Default::default() }));
    let screen = ui.global::<PlaylistStore>();

    screen.on_opened({
        let (weak, state) = (ui.as_weak(), state.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.global::<PlaylistStore>().set_message("".into());
            // The folder or format may have changed since the last look.
            show(&ui, &mut state.lock().unwrap());
        }
    });

    screen.on_add({
        let (weak, state) = (ui.as_weak(), state.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let screen = ui.global::<PlaylistStore>();
            let Some(url) = clean_link(&screen.get_link()) else {
                screen.set_message("That is not a Spotify playlist or album link.".into());
                return;
            };
            {
                let mut state = state.lock().unwrap();
                if state.library.playlists.iter().any(|p| p.url == url) {
                    screen.set_message("That one is already here.".into());
                } else {
                    screen.set_message("".into());
                    state.library.playlists.push(Playlist { url: url.clone(), ..Default::default() });
                    save(&ui, &state.library);
                }
            }
            screen.set_link("".into());
            check(&ui, &state, vec![url]);
        }
    });

    screen.on_remove({
        let (weak, state) = (ui.as_weak(), state.clone());
        move |url| {
            let Some(ui) = weak.upgrade() else { return };
            let mut state = state.lock().unwrap();
            state.queue.retain(|u| u != url.as_str());
            state.errors.remove(url.as_str());
            let list = &mut state.library.playlists;
            let Some(i) = list.iter().position(|p| p.url == url.as_str()) else { return };
            // Only the app's own picture; downloaded songs stay.
            if let (Some(cover), Some(dir)) = (list.remove(i).cover, covers_dir()) {
                if is_own_cover(&cover, &dir) {
                    let _ = std::fs::remove_file(cover);
                }
            }
            save(&ui, &state.library);
            show(&ui, &mut state);
        }
    });

    screen.on_check_all({
        let (weak, state) = (ui.as_weak(), state.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            check(&ui, &state, all_urls(&state));
        }
    });

    screen.on_sync({
        let (weak, state, app) = (ui.as_weak(), state.clone(), app.clone());
        move |url| {
            let Some(ui) = weak.upgrade() else { return };
            sync(&ui, &app, &state, vec![url.into()]);
        }
    });

    screen.on_sync_all({
        let (weak, state) = (ui.as_weak(), state.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            sync(&ui, &app, &state, all_urls(&state));
        }
    });

    screen.on_job_ended({
        let (weak, state) = (ui.as_weak(), state.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let synced = {
                let mut state = state.lock().unwrap();
                let State { synced, library, .. } = &mut *state;
                // A list may have been removed while it was being synced.
                synced.retain(|url| library.playlists.iter().any(|p| p.url == *url));
                // Kept while songs can still be retried, to recount after that too.
                if ui.get_has_retryable() {
                    synced.clone()
                } else {
                    std::mem::take(synced)
                }
            };
            if !synced.is_empty() {
                check(&ui, &state, synced);
            }
        }
    });

    Checker(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_lists() {
        let full = Some("https://open.spotify.com/playlist/37i9".to_string());
        assert_eq!(clean_link(" https://open.spotify.com/playlist/37i9?si=abc "), full);
        assert_eq!(clean_link("open.spotify.com/intl-de/playlist/37i9/"), full);
        assert!(clean_link("https://open.spotify.com/album/0B0M").is_some());
        assert!(clean_link("https://spotify.link/AbC").is_some());
        assert_eq!(clean_link("https://open.spotify.com/track/0JOk"), None);
        assert_eq!(clean_link("https://evil.example/playlist/37i9"), None);
        assert_eq!(clean_link("Kevin MacLeod"), None);
    }

    #[test]
    fn only_own_covers_are_deleted() {
        let dir = Path::new(r"C:\data\playlist-covers");
        assert!(is_own_cover(&dir.join("1.jpg"), dir));
        for other in [r"C:\data\settings.json", r"C:\Music\a.mp3", "1.jpg"] {
            assert!(!is_own_cover(Path::new(other), dir), "{other}");
        }
        assert!(!is_own_cover(&dir.join(".."), dir));
        assert!(!is_own_cover(&dir.join("..").join("settings.json"), dir));
        assert!(!is_own_cover(dir, dir));
    }

    #[test]
    fn survives_missing_and_damaged_files() {
        let dir = std::env::temp_dir().join(format!("uispot-test-{}", std::process::id()));
        let file = dir.join("playlists.json");
        assert!(load(&file).playlists.is_empty());

        let library = Library {
            playlists: vec![Playlist { url: "u".into(), total: Some(3), ..Default::default() }],
        };
        store(&file, &library).unwrap();
        store(&file, &library).unwrap();
        assert_eq!(load(&file).playlists[0].total, Some(3));

        std::fs::write(&file, "{not json").unwrap();
        assert!(load(&file).playlists.is_empty());
        assert!(dir.join("playlists.damaged.json").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn counts_new_songs() {
        let answer = br#"noise
@@{"type":"playlist","name":"N","url":"https://open.spotify.com/album/x","cover":"","songs":[{"have":true},{"have":false}]}
"#;
        let found = read_answer(answer).unwrap();
        let url = "https://open.spotify.com/album/x";
        let mut library = Library {
            playlists: vec![Playlist { url: url.into(), ..Default::default() }],
        };
        apply(&mut library, url, &found, "k");
        let playlist = &library.playlists[0];
        assert_eq!(describe(playlist, "k", None), ("2 songs · 1 new".into(), true));
        assert_eq!(describe(playlist, "other", None).0, "2 songs · Not checked");
        assert_eq!(read_answer(b"@@{\"type\":\"error\",\"text\":\"why\"}").err().unwrap(), "why");
        assert!(read_answer(b"crash").is_err());
    }
}
