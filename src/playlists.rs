//! The Playlists screen: the saved list, checking it for new songs, and syncing.

use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::engine::{Control, CREATE_NO_WINDOW};
use crate::job::{self, Job};
use crate::view::{Card, Ui};
use crate::{data_dir, engine_exe, file_type, App};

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
    /// What the list held at the last check, in its own order.
    songs: Vec<ListSong>,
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
    songs: Vec<ListSong>,
    #[serde(default)]
    text: String,
}

/// One song in a saved list.
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct ListSong {
    /// Its Spotify link.
    id: String,
    title: String,
    artists: String,
    /// Already in the save folder.
    have: bool,
    /// Where its file is, or would be.
    path: PathBuf,
}

/// The settings that decide where a song is saved.
#[derive(Clone)]
struct Where {
    folder: String,
    format: String,
    name: String,
}

impl Where {
    fn now(ui: &Ui) -> Self {
        ui.read(|view| Where {
            folder: view.folder.clone(),
            format: file_type(&view.format).into(),
            name: view.name.clone(),
        })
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
    /// The lookup that is running; cancelled when the app closes.
    control: Control,
}

#[derive(Clone)]
pub struct Checker(Arc<Mutex<State>>);

impl Checker {
    pub fn load() -> Self {
        let library = data_dir().map(|d| load(&d.join("playlists.json"))).unwrap_or_default();
        Checker(Arc::new(Mutex::new(State { library, ..Default::default() })))
    }

    /// On closing: stop a lookup that is still running.
    pub fn shut_down(&self) {
        self.0.lock().unwrap().control.cancel();
    }

    /// The screen was opened: the folder or format may have changed since the last look.
    pub fn opened(&self, ui: &Ui) {
        ui.update(|view| view.playlists.message.clear());
        show(ui, &self.0.lock().unwrap());
    }

    /// True if the link was accepted.
    pub fn add(&self, ui: &Ui, link: &str) -> bool {
        let say = |text: &str| ui.update(|view| view.playlists.message = text.into());
        let Some(url) = clean_link(link) else {
            say("That is not a Spotify playlist or album link.");
            return false;
        };
        {
            let mut state = self.0.lock().unwrap();
            if state.library.playlists.iter().any(|p| p.url == url) {
                say("That one is already here.");
            } else {
                say("");
                state.library.playlists.push(Playlist { url: url.clone(), ..Default::default() });
                save(ui, &state.library);
            }
        }
        check(ui, &self.0, vec![url]);
        true
    }

    pub fn songs(&self, url: &str) -> Vec<ListSong> {
        let state = self.0.lock().unwrap();
        let found = state.library.playlists.iter().find(|p| p.url == url);
        found.map(|p| p.songs.clone()).unwrap_or_default()
    }

    /// The file of a saved song. By its link: its place can change with a check.
    pub fn file(&self, url: &str, id: &str) -> Option<PathBuf> {
        let song = self.songs(url).into_iter().find(|s| s.id == id)?;
        (song.have && !song.path.as_os_str().is_empty()).then_some(song.path)
    }

    /// One list was opened: check it if its songs are unknown or out of date.
    pub fn open(&self, ui: &Ui, url: &str) {
        let key = Where::now(ui).key();
        let stale = {
            let state = self.0.lock().unwrap();
            state.checking.as_deref() != Some(url)
                && state.library.playlists.iter().any(|p| {
                    // Lists checked by an older version lack links or file paths.
                    let old = |s: &ListSong| {
                        s.id.is_empty() || (s.have && s.path.as_os_str().is_empty())
                    };
                    p.url == url
                        && (p.songs.is_empty() || p.counted_with != key || p.songs.iter().any(old))
                })
        };
        if stale {
            check(ui, &self.0, vec![url.to_string()]);
        }
    }

    pub fn remove(&self, ui: &Ui, url: &str) {
        let mut state = self.0.lock().unwrap();
        state.queue.retain(|u| u != url);
        state.errors.remove(url);
        let list = &mut state.library.playlists;
        let Some(i) = list.iter().position(|p| p.url == url) else { return };
        // Only the app's own picture; downloaded songs stay.
        if let (Some(cover), Some(dir)) = (list.remove(i).cover, covers_dir()) {
            if is_own_cover(&cover, &dir) {
                let _ = std::fs::remove_file(cover);
            }
        }
        save(ui, &state.library);
        show(ui, &state);
    }

    pub fn check_all(&self, ui: &Ui) {
        check(ui, &self.0, self.all_urls());
    }

    pub fn all_urls(&self) -> Vec<String> {
        self.0.lock().unwrap().library.playlists.iter().map(|p| p.url.clone()).collect()
    }

    /// Runs the normal download job for these lists. True if it started.
    pub fn sync(&self, ui: &Ui, app: &App, mut urls: Vec<String>) -> bool {
        // A short link is only known to be a list once a check has resolved it.
        urls.retain(|url| !url.starts_with("https://spotify.link/"));
        if ui.read(|view| view.busy) {
            return false;
        }
        if urls.is_empty() {
            ui.update(|view| {
                view.detail =
                    "Press Check all first, so that the short link can be looked up.".into();
            });
            return false;
        }
        self.0.lock().unwrap().synced = urls.clone();
        let mut fresh = Job::default();
        fresh.add_only = true;
        *app.job.lock().unwrap() = fresh;
        ui.clear_songs();
        let batches = job::batches(urls, 30_000)
            .into_iter()
            .map(|queries| job::Batch { queries, extra: Vec::new() })
            .collect();
        app.start(ui, batches);
        true
    }

    /// Counts the synced lists again once their download is over.
    pub fn job_ended(&self, ui: &Ui, has_retryable: bool) {
        let synced = {
            let mut state = self.0.lock().unwrap();
            let State { synced, library, .. } = &mut *state;
            // A list may have been removed while it was being synced.
            synced.retain(|url| library.playlists.iter().any(|p| p.url == *url));
            // Kept while songs can still be retried, to recount after that too.
            if has_retryable {
                synced.clone()
            } else {
                std::mem::take(synced)
            }
        };
        if !synced.is_empty() {
            check(ui, &self.0, synced);
        }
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

fn save(ui: &Ui, library: &Library) {
    let Some(dir) = data_dir() else { return };
    if let Err(e) = store(&dir.join("playlists.json"), library) {
        ui.update(|view| view.playlists.message = format!("Could not save your playlists: {e}"));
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

/// When the picture was last written, so a replaced one is loaded again.
fn modified(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |t| t.as_secs())
}

/// Rebuilds the grid from the state.
fn show(ui: &Ui, state: &State) {
    let key = Where::now(ui).key();
    let cards: Vec<Card> = state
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
            Card {
                url: p.url.clone(),
                name: if p.name.is_empty() { &p.url } else { &p.name }.clone(),
                info,
                has_new: has_new && !checking,
                checking,
                cover: p.cover.as_ref().map(|c| c.display().to_string()),
                version: p.cover.as_deref().map_or(0, modified),
            }
        })
        .collect();
    ui.update(|view| {
        view.playlists.cards = cards;
        view.playlists.checking = state.checking.is_some();
    });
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
    playlist.songs = found.songs.clone();
    playlist.new = found.songs.iter().filter(|s| !s.have).count();
    playlist.counted_with = key.to_string();
}

/// Starts checking the next queued list, if none is being checked.
fn next_check(ui: &Ui, state: &Arc<Mutex<State>>) {
    let mut locked = state.lock().unwrap();
    if locked.checking.is_none() && !locked.control.cancelled() {
        if let Some(url) = locked.queue.pop_front() {
            locked.checking = Some(url.clone());
            locked.errors.remove(&url);
            let (ui, state, place) = (ui.clone(), state.clone(), Where::now(ui));
            thread::spawn(move || {
                let answer = look_up(&url, &place, &state);
                {
                    let mut state = state.lock().unwrap();
                    state.checking = None;
                    match answer {
                        Ok(found) => {
                            apply(&mut state.library, &url, &found, &place.key());
                            save(&ui, &state.library);
                        }
                        Err(why) => {
                            state.errors.insert(url, why);
                        }
                    }
                }
                next_check(&ui, &state);
            });
        }
    }
    show(ui, &locked);
}

fn check(ui: &Ui, state: &Arc<Mutex<State>>, urls: Vec<String>) {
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
        assert_eq!(playlist.songs.len(), 2);
        assert!(playlist.songs[0].have && !playlist.songs[1].have);
        assert_eq!(describe(playlist, "k", None), ("2 songs · 1 new".into(), true));
        assert_eq!(describe(playlist, "other", None).0, "2 songs · Not checked");
        assert_eq!(read_answer(b"@@{\"type\":\"error\",\"text\":\"why\"}").err().unwrap(), "why");
        assert!(read_answer(b"crash").is_err());
    }
}
