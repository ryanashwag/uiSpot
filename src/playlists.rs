//! The Playlists screen: the saved list, checking it for new songs, and syncing.

use std::collections::{HashMap, HashSet, VecDeque};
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
use crate::import::{self, Head, Stored};
use crate::job::{self, LeftOut};
use crate::view::{Card, Ui};
use crate::{data_dir, engine_exe, file_type, files, links, App};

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
    /// The file could not be read or set aside, so it is not written over.
    #[serde(skip)]
    locked: bool,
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
    /// Songs the list has that cannot be downloaded.
    #[serde(default)]
    lists: Vec<LeftOut>,
    /// The pictures of an imported list: one, or four.
    #[serde(default)]
    covers: Vec<String>,
}

/// What became of the link given to Add.
#[derive(Serialize, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Added {
    Yes,
    No,
    /// Liked Songs, which are imported instead.
    Liked,
}

/// One song in a saved list.
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct ListSong {
    /// Its Spotify link.
    pub id: String,
    pub title: String,
    pub artists: String,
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
    /// What the imported lists' own files say, by link. None for one whose file
    /// is missing or damaged.
    imports: HashMap<String, Head>,
    /// The four pictures of the imported lists that have them.
    mosaics: HashMap<String, Vec<PathBuf>>,
    /// Imported lists whose pictures the next check fetches.
    pictures: HashSet<String>,
}

#[derive(Clone)]
pub struct Checker(Arc<Mutex<State>>);

impl Checker {
    pub fn load() -> Self {
        let library = data_dir().map(|d| load(&d.join("playlists.json"))).unwrap_or_default();
        let mut state = State { library, ..Default::default() };
        if let (Some(folder), covers) = (import::folder(), covers_dir()) {
            for url in state.library.playlists.iter().map(|p| &p.url) {
                let Some(file) = import::file(&folder, url) else { continue };
                if let Some(head) = import::head(&file) {
                    state.imports.insert(url.clone(), head);
                }
                if let Some(mosaic) = covers.as_deref().and_then(|dir| find_mosaic(dir, url)) {
                    state.mosaics.insert(url.clone(), mosaic);
                }
            }
        }
        Checker(Arc::new(Mutex::new(state)))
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

    pub fn add(&self, ui: &Ui, link: &str) -> Added {
        let say = |text: &str| ui.update(|view| view.playlists.message = text.into());
        // They cannot be added by link, but can be imported.
        if links::canonical(link) == Err(links::Refusal::Liked) {
            say("");
            return Added::Liked;
        }
        let Some(url) = links::list_link(link) else {
            say("That is not a Spotify playlist or album link.");
            return Added::No;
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
        Added::Yes
    }

    /// The names of the lists imported before, in small letters.
    pub fn imported_names(&self) -> HashSet<String> {
        let state = self.0.lock().unwrap();
        let lists = state.library.playlists.iter().filter(|p| import::is_import(&p.url));
        lists.map(|p| name_of(&state, p).to_lowercase()).collect()
    }

    /// Keeps lists read from a file: each a new one, or the one of its name
    /// brought up to date.
    pub fn import(&self, ui: &Ui, lists: Vec<import::List>) -> Result<(), String> {
        let folder = import::folder().ok_or("uiSpot has no folder to keep it in.")?;
        let library = library_file().ok_or("uiSpot has no folder to keep it in.")?;
        let (mut urls, mut added, mut updated, mut said) = (Vec::new(), 0, 0, String::new());
        let mut failed = None;
        for list in lists {
            let notes = list.notes();
            let songs = list.songs.len();
            let stored = Stored { name: list.name, imported: import::now(), songs: list.songs };
            match keep_import(&self.0, &folder, &library, &stored) {
                Ok((url, was_here)) => {
                    show(ui, &self.0.lock().unwrap());
                    urls.push(url);
                    *(if was_here { &mut updated } else { &mut added }) += 1;
                    let verb = if was_here { "Updated" } else { "Added" };
                    said = format!("{verb} {}, {}.", stored.name, count(songs, "song"));
                    for line in notes {
                        ui.update(|view| view.add_note(&line));
                    }
                }
                Err(why) => {
                    ui.update(|view| view.playlists.message = why.clone());
                    failed = Some(why);
                    break;
                }
            }
        }
        if urls.len() > 1 {
            said = match (added, updated) {
                (_, 0) => format!("Added {}.", count(added, "playlist")),
                (0, _) => format!("Updated {}.", count(updated, "playlist")),
                _ => format!("Added {} and updated {updated}.", count(added, "playlist")),
            };
        }
        if !urls.is_empty() {
            ui.update(|view| view.playlists.message = said);
            check(ui, &self.0, urls);
        }
        failed.map_or(Ok(()), Err)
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
        let list = &mut state.library.playlists;
        let Some(i) = list.iter().position(|p| p.url == url) else { return };
        let removed = list.remove(i);
        // Its files go only once the list is gone for good.
        if !save(ui, &state.library) {
            state.library.playlists.insert(i, removed);
            return;
        }
        delete_files(&removed, covers_dir().as_deref(), import::folder().as_deref());
        state.queue.retain(|u| u != url);
        state.errors.remove(url);
        state.imports.remove(url);
        state.mosaics.remove(url);
        state.pictures.remove(url);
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
        // And only saved lists are synced, whatever the page asks for.
        let saved = self.all_urls();
        urls.retain(|url| saved.contains(url) && !url.starts_with("https://spotify.link/"));
        if ui.read(|view| view.busy) {
            return false;
        }
        // An imported list without its file has nothing to sync.
        let folder = import::folder();
        let gone = |url: &String| {
            let file = folder.as_deref().and_then(|folder| import::file(folder, url));
            file.is_some_and(|file| !file.is_file())
        };
        let asked = urls.len();
        urls.retain(|url| !gone(url));
        if urls.is_empty() && asked > 0 {
            ui.update(|view| view.detail = import::GONE.into());
            return false;
        }
        if urls.is_empty() {
            ui.update(|view| {
                view.detail =
                    "Press Check all first, so that the short link can be looked up.".into();
            });
            return false;
        }
        let format = ui.read(|view| view.format.clone());
        app.run_now(ui, true, |job| {
            // Songs of an earlier sync are still listed, and may yet be retried.
            let synced = &mut self.0.lock().unwrap().synced;
            synced.extend(urls.iter().filter(|url| !synced.contains(url)).cloned().collect::<Vec<_>>());
            job.begin();
            let batches = job::batches(urls, 30_000).into_iter();
            Some(batches.map(|queries| job::Batch::new(queries, &format, true)).collect())
        })
    }

    /// A song picked from list `url` was downloaded, or was not.
    pub fn downloaded(&self, ui: &Ui, url: &str, id: &str, saved: Option<Saved>) {
        let mut state = self.0.lock().unwrap();
        if saved.is_some_and(|saved| note_saved(&mut state, url, id, &saved)) {
            save(ui, &state.library);
            show(ui, &state);
        } else if !state.synced.iter().any(|synced| synced == url) {
            // It may yet be retried: the list is counted again after that.
            state.synced.push(url.into());
        }
    }

    /// Counts the synced lists again once their download is over. `waiting`:
    /// songs from that sync can still be retried. `touched`: this job was about them.
    pub fn job_ended(&self, ui: &Ui, waiting: bool, touched: bool) {
        // Some other download: nothing about these lists has changed.
        if waiting && !touched {
            return;
        }
        let synced = {
            let mut state = self.0.lock().unwrap();
            let State { synced, library, .. } = &mut *state;
            // A list may have been removed while it was being synced.
            synced.retain(|url| library.playlists.iter().any(|p| p.url == *url));
            // Kept while songs can still be retried, to recount after that too.
            if waiting {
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

fn load(file: &Path) -> Library {
    let (mut library, safe): (Library, bool) = files::load(file);
    library.locked = !safe;
    library.playlists.retain(|p| !p.url.is_empty());
    library
}

/// Deletes what the app itself keeps for a removed list. Downloaded songs stay.
fn delete_files(removed: &Playlist, covers: Option<&Path>, imports: Option<&Path>) {
    if let Some(dir) = covers {
        if let Some(cover) = removed.cover.as_deref().filter(|c| is_own_cover(c, dir)) {
            let _ = std::fs::remove_file(cover);
        }
        remove_mosaic(dir, &removed.url);
    }
    if let Some(file) = imports.and_then(|folder| import::file(folder, &removed.url)) {
        let _ = std::fs::remove_file(file);
    }
}

fn library_file() -> Option<PathBuf> {
    Some(data_dir()?.join("playlists.json"))
}

/// Writes the list, or says why not.
fn write(library: &Library, file: &Path) -> Result<(), String> {
    if library.locked {
        return Err("Your playlists file could not be read, so changes are not saved.".into());
    }
    files::store(file, library).map_err(|e| format!("Could not save your playlists: {e}"))
}

/// True if it was saved; if not, the screen says why.
fn save(ui: &Ui, library: &Library) -> bool {
    let done = library_file().map_or(Ok(()), |file| write(library, &file));
    done.map_err(|why| ui.update(|view| view.playlists.message = why)).is_ok()
}

/// Puts one file over another. A reader can hold the old one for a moment.
fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    for _ in 0..20 {
        if std::fs::rename(from, to).is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(25));
    }
    std::fs::rename(from, to)
}

/// Where the list of this name that was imported before is, if there is one.
fn imported_at(state: &State, name: &str) -> Option<usize> {
    let name = name.to_lowercase();
    let same =
        |p: &Playlist| import::is_import(&p.url) && name_of(state, p).to_lowercase() == name;
    state.library.playlists.iter().position(same)
}

/// An imported list's name is in its own file; the library's copy is what is
/// left if that file is gone.
fn name_of<'a>(state: &'a State, playlist: &'a Playlist) -> &'a str {
    state.imports.get(&playlist.url).map_or(&playlist.name, |head| &head.name)
}

/// Saves one imported list: its own file first, then the library. If either
/// fails, what was there before stays. Returns its link and whether it was here.
fn keep_import(
    state: &Mutex<State>,
    folder: &Path,
    library: &Path,
    stored: &Stored,
) -> Result<(String, bool), String> {
    let unsaved = |e: std::io::Error| format!("Could not save {}: {e}", stored.name);
    // Written beside the others first, which takes a moment for a long list.
    let aside = folder.join(format!("{}.new", import::random_id()));
    files::store(&aside, stored).map_err(unsaved)?;

    let mut state = state.lock().unwrap();
    let existing = imported_at(&state, &stored.name);
    let url = match existing {
        Some(i) => state.library.playlists[i].url.clone(),
        None => format!("{}{}", import::PREFIX, import::random_id()),
    };
    let file = import::file(folder, &url).expect("an imported list's link");
    let entry = Playlist {
        url: url.clone(),
        name: stored.name.clone(),
        total: Some(stored.songs.len()),
        ..Default::default()
    };
    let done = match existing {
        // A new one: in place before the library names it.
        None => replace_file(&aside, &file).map_err(unsaved).and_then(|()| {
            state.library.playlists.push(entry);
            write(&state.library, library).inspect_err(|_| {
                state.library.playlists.pop();
                let _ = std::fs::remove_file(&file);
            })
        }),
        // An update: the old file stays until the library is saved.
        Some(i) => {
            let old = state.library.playlists[i].clone();
            let cover = old.cover.clone();
            state.library.playlists[i] = Playlist { cover, ..entry };
            let saved = write(&state.library, library)
                .and_then(|()| replace_file(&aside, &file).map_err(unsaved));
            saved.inspect_err(|_| {
                state.library.playlists[i] = old;
                let _ = write(&state.library, library);
            })
        }
    };
    if let Err(why) = done {
        let _ = std::fs::remove_file(&aside);
        return Err(why);
    }
    state.imports.insert(url.clone(), Head::new(&stored.name, stored.imported));
    state.pictures.insert(url.clone());
    state.errors.remove(&url);
    Ok((url, existing.is_some()))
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

const PICTURE_TYPES: [&str; 2] = ["jpg", "png"];

/// Where one of the four pictures of an imported list is kept.
fn mosaic_file(dir: &Path, url: &str, n: usize, extension: &str) -> Option<PathBuf> {
    Some(dir.join(format!("import-{}-{n}.{extension}", import::id(url)?)))
}

/// The four pictures of an imported list, if all are there.
fn find_mosaic(dir: &Path, url: &str) -> Option<Vec<PathBuf>> {
    let one = |n| {
        let files = PICTURE_TYPES.iter().filter_map(|extension| mosaic_file(dir, url, n, extension));
        files.into_iter().find(|file| file.is_file())
    };
    (1..=4).map(one).collect()
}

fn remove_mosaic(dir: &Path, url: &str) {
    for n in 1..=4 {
        for extension in PICTURE_TYPES {
            if let Some(file) = mosaic_file(dir, url, n, extension) {
                let _ = std::fs::remove_file(file);
            }
        }
    }
}

/// Keeps four pictures side by side. None unless all of them could be.
fn keep_mosaic(dir: &Path, url: &str, from: &[String]) -> Option<Vec<PathBuf>> {
    remove_mosaic(dir, url);
    if from.len() != 4 {
        return None;
    }
    std::fs::create_dir_all(dir).ok()?;
    let one = |(n, from): (usize, &String)| {
        let extension = Path::new(from).extension()?.to_str()?;
        let extension = PICTURE_TYPES.iter().find(|known| **known == extension)?;
        let to = mosaic_file(dir, url, n + 1, extension)?;
        std::fs::copy(from, &to).ok()?;
        Some(to)
    };
    from.iter().enumerate().map(one).collect()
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

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// The line under a card's name, and whether it has new songs.
fn describe(playlist: &Playlist, key: &str, error: Option<&String>) -> (String, bool) {
    if let Some(error) = error {
        return (error.clone(), false);
    }
    let Some(total) = playlist.total else { return ("Not checked".into(), false) };
    let songs = count(total, "song");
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
            let imported = import::is_import(&p.url);
            let head = state.imports.get(&p.url);
            let gone = (imported && head.is_none()).then(|| import::GONE.to_string());
            let error = gone.as_ref().or_else(|| state.errors.get(&p.url));
            let problem = !checking && error.is_some();
            let (mut info, has_new) = describe(p, &key, error);
            if checking {
                info = "Checking…".into();
            } else if state.queue.contains(&p.url) {
                info = "Waiting to be checked".into();
            }
            let name = name_of(state, p);
            let mosaic = state.mosaics.get(&p.url).into_iter().flatten();
            Card {
                url: p.url.clone(),
                name: if name.is_empty() { p.url.clone() } else { name.into() },
                imported: head.map_or(0, |head| head.imported / 1000),
                heart: imported && name == "Liked Songs",
                mosaic: mosaic.map(|file| file.display().to_string()).collect(),
                info,
                has_new: has_new && !checking,
                checking,
                problem,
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
fn look_up(
    url: &str,
    place: &Where,
    pictures: bool,
    state: &Mutex<State>,
) -> Result<Found, String> {
    let mut command = Command::new(engine_exe());
    if let Some(folder) = import::folder() {
        command.arg(format!("--imports={}", folder.display()));
    }
    command
        .args(pictures.then_some("--pictures"))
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
    let mut left_out = Vec::new();
    let found = output
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Found>(line.trim_end().strip_prefix("@@")?).ok())
        .find_map(|mut found| {
            if found.kind == "leftout" {
                left_out.append(&mut found.lists);
            }
            (found.kind == "playlist" || found.kind == "error").then_some(found)
        });
    match found {
        Some(mut found) if found.kind == "playlist" => {
            found.lists = left_out;
            Ok(found)
        }
        Some(error) => Err(error.text),
        None => Err("The check failed".into()),
    }
}

/// Writes one check's answer into the list.
fn apply(library: &mut Library, url: &str, found: &Found, key: &str) {
    // Removed while it was being checked.
    let Some(i) = library.playlists.iter().position(|p| p.url == url) else { return };
    // A short link turns into the full one, which may be listed already.
    let full = links::list_link(&found.url).unwrap_or_else(|| url.to_string());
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

/// Where a song was downloaded to, and the key of the settings it had.
pub struct Saved {
    file: PathBuf,
    key: String,
}

impl Saved {
    /// None if the song was not saved.
    pub fn of(song: &job::Song, folder: &Path) -> Option<Saved> {
        let done = matches!(song.state, job::State::Saved | job::State::Skipped);
        let place = Where {
            folder: folder.display().to_string(),
            format: file_type(&song.format).into(),
            name: song.ran.name.clone(),
        };
        Some(Saved { file: song.file.clone().filter(|_| done)?, key: place.key() })
    }
}

/// Notes that one song is there now in list `url` and in any other that has the
/// same file, without checking them whole. False if list `url` has to be checked.
fn note_saved(state: &mut State, url: &str, id: &str, saved: &Saved) -> bool {
    let mut noted = false;
    for list in &mut state.library.playlists {
        // One checked with other settings expects another file.
        let known = list.counted_with == saved.key;
        let Some(song) = list.songs.iter_mut().find(|song| song.id == id && known) else { continue };
        if list.url != url && song.path != saved.file {
            continue;
        }
        song.have = true;
        song.path = saved.file.clone();
        list.new = list.songs.iter().filter(|song| !song.have).count();
        noted |= list.url == url;
        // A check that is running may have looked before the file was there.
        if state.checking.as_ref() == Some(&list.url) && !state.queue.contains(&list.url) {
            state.queue.push_back(list.url.clone());
        }
    }
    noted
}

/// True if the check of an imported list is about one that has since been
/// removed or imported again. Its answer is dropped, and the new one checked.
fn out_of_date(state: &mut State, url: &str, stamp: Option<u64>) -> bool {
    if !import::is_import(url) {
        return false;
    }
    if !state.library.playlists.iter().any(|p| p.url == url) {
        return true;
    }
    let changed = state.imports.get(url).map(|head| head.imported) != stamp;
    if changed && !state.queue.iter().any(|queued| queued == url) {
        state.queue.push_back(url.into());
    }
    changed
}

/// The pictures of an imported list that a check has fetched. Without any, the
/// old ones stay.
fn take_pictures(state: &mut State, url: &str, covers: &[String]) {
    let Some(first) = covers.first() else { return };
    let Some(playlist) = state.library.playlists.iter_mut().find(|p| p.url == url) else { return };
    if let Some(cover) = keep_cover(url, Path::new(first)) {
        playlist.cover = Some(cover);
    }
    state.mosaics.remove(url);
    if let Some(mosaic) = covers_dir().and_then(|dir| keep_mosaic(&dir, url, covers)) {
        state.mosaics.insert(url.into(), mosaic);
    }
}

/// Starts checking the next queued list, if none is being checked.
fn next_check(ui: &Ui, state: &Arc<Mutex<State>>) {
    let mut locked = state.lock().unwrap();
    if locked.checking.is_none() && !locked.control.cancelled() {
        if let Some(url) = locked.queue.pop_front() {
            locked.checking = Some(url.clone());
            locked.errors.remove(&url);
            let (ui, state, place) = (ui.clone(), state.clone(), Where::now(ui));
            // Which import of the list is being checked.
            let stamp = locked.imports.get(&url).map(|head| head.imported);
            let pictures = locked.pictures.contains(&url);
            thread::spawn(move || {
                let answer = look_up(&url, &place, pictures, &state);
                {
                    let mut state = state.lock().unwrap();
                    state.checking = None;
                    match answer {
                        _ if out_of_date(&mut state, &url, stamp) => {}
                        Ok(found) => {
                            // Said once, when the list is first read.
                            let first = |p: &Playlist| p.url == url && p.total.is_none();
                            if state.library.playlists.iter().any(first) {
                                for line in found.lists.iter().filter_map(LeftOut::message) {
                                    ui.update(|view| view.add_note(&line));
                                }
                            }
                            apply(&mut state.library, &url, &found, &place.key());
                            if pictures && state.pictures.remove(&url) {
                                take_pictures(&mut state, &url, &found.covers);
                            }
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
            ..Default::default()
        };
        files::store(&file, &library).unwrap();
        files::store(&file, &library).unwrap();
        assert_eq!(load(&file).playlists[0].total, Some(3));

        std::fs::write(&file, "{not json").unwrap();
        assert!(load(&file).playlists.is_empty());
        assert!(dir.join("playlists.damaged.json").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("uispot-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn stored(name: &str, imported: u64, songs: usize) -> Stored {
        let songs = (0..songs).map(|n| serde_json::json!({ "url": n })).collect();
        Stored { name: name.into(), imported, songs }
    }

    fn files_in(dir: &Path) -> Vec<String> {
        let names = std::fs::read_dir(dir).into_iter().flatten().flatten();
        let mut names: Vec<_> = names.map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    const LINKED: &str = "https://open.spotify.com/playlist/abc";

    #[test]
    fn a_list_imported_again_is_updated_in_place() {
        let dir = temp("import");
        let (folder, file) = (dir.join("imports"), dir.join("playlists.json"));
        let state = Mutex::new(State::default());
        // Added by link, under the same name: another list.
        let linked = Playlist { url: LINKED.into(), name: "Road trip".into(), ..Default::default() };
        state.lock().unwrap().library.playlists.push(linked);

        let keep = |stored: Stored| keep_import(&state, &folder, &file, &stored).unwrap();
        let (url, here) = keep(stored("Road trip", 1, 3));
        assert!(!here && import::is_import(&url));
        let (other, _) = keep(stored("Sleep", 2, 1));
        let (again, here) = keep(stored("road TRIP", 3, 5));
        assert!(here && again == url && url != other);

        let library = load(&file);
        let found: Vec<_> = library.playlists.iter().map(|p| (p.url.as_str(), p.total)).collect();
        assert_eq!(found, [(LINKED, None), (url.as_str(), Some(5)), (other.as_str(), Some(1))]);
        let head = import::head(&import::file(&folder, &url).unwrap()).unwrap();
        assert_eq!((head.name.as_str(), head.imported), ("road TRIP", 3));
        assert_eq!(files_in(&folder).len(), 2, "nothing left beside them");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_save_leaves_the_list_as_it_was() {
        let dir = temp("unsaved");
        let (folder, file) = (dir.join("imports"), dir.join("playlists.json"));
        let state = Mutex::new(State::default());
        let (url, _) = keep_import(&state, &folder, &file, &stored("Mix", 1, 2)).unwrap();
        let own = import::file(&folder, &url).unwrap();
        let before = std::fs::read(&own).unwrap();

        // The library cannot be written: a folder is in the way.
        let blocked = dir.join("blocked");
        std::fs::create_dir_all(&blocked).unwrap();
        assert!(keep_import(&state, &folder, &blocked, &stored("Mix", 2, 9)).is_err());
        assert!(keep_import(&state, &folder, &blocked, &stored("New", 3, 1)).is_err());
        assert_eq!(std::fs::read(&own).unwrap(), before);
        assert_eq!(files_in(&folder), [own.file_name().unwrap().to_string_lossy()]);
        assert_eq!(state.lock().unwrap().library.playlists.len(), 1);
        assert_eq!(state.lock().unwrap().library.playlists[0].total, Some(2));

        // The list's own file cannot be written: the library is not touched.
        let saved = std::fs::read(&file).unwrap();
        assert!(keep_import(&state, &dir.join("playlists.json"), &file, &stored("New", 4, 1)).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), saved);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_older_uispot_loses_nothing() {
        let dir = temp("older");
        let (folder, file) = (dir.join("imports"), dir.join("playlists.json"));
        let state = Mutex::new(State::default());
        let (url, _) = keep_import(&state, &folder, &file, &stored("Liked Songs", 7, 2)).unwrap();
        // 0.3.0 knows these fields of a list and no others.
        let written = std::fs::read_to_string(&file).unwrap();
        let written: serde_json::Value = serde_json::from_str(&written).unwrap();
        let fields: Vec<_> = written["playlists"][0].as_object().unwrap().keys().collect();
        assert_eq!(fields, ["counted_with", "cover", "name", "new", "songs", "total", "url"]);

        let library = load(&file);
        let mut again = State { library, ..Default::default() };
        let head = import::head(&import::file(&folder, &url).unwrap()).unwrap();
        again.imports.insert(url.clone(), head);
        assert_eq!(imported_at(&again, "liked songs"), Some(0));
        // Its file gone, importing the name again repairs the same entry.
        again.imports.clear();
        std::fs::remove_file(import::file(&folder, &url).unwrap()).unwrap();
        let again = Mutex::new(again);
        let repaired = keep_import(&again, &folder, &file, &stored("Liked Songs", 8, 3)).unwrap();
        assert_eq!(repaired, (url, true));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_song_downloaded_from_its_list_is_marked() {
        let song = |id: &str| ListSong {
            id: id.into(),
            path: format!("C:/m/{id}.mp3").into(),
            ..Default::default()
        };
        let mut list = Playlist {
            songs: vec![song("a"), song("b")],
            total: Some(2),
            new: 2,
            counted_with: "k".into(),
            ..Default::default()
        };
        list.url = "A".into();
        // The same song in another list, and in one checked with other settings.
        let same = Playlist { url: "B".into(), ..list.clone() };
        let other = Playlist { url: "C".into(), counted_with: "other".into(), ..list.clone() };
        let mut state = State::default();
        state.library.playlists = vec![list, same, other];
        state.checking = Some("B".into());

        let saved = |file: &str, key: &str| Saved { file: file.into(), key: key.into() };
        let new = |state: &State| state.library.playlists.iter().map(|p| p.new).collect::<Vec<_>>();
        assert!(!note_saved(&mut state, "A", "a", &saved("C:/m/a.mp3", "another")));
        assert!(!note_saved(&mut state, "A", "x", &saved("C:/m/x.mp3", "k")));
        assert_eq!(new(&state), [2, 2, 2]);
        assert!(note_saved(&mut state, "A", "a", &saved("C:/m/a.mp3", "k")));
        assert_eq!(new(&state), [1, 1, 2]);
        // The check that was running did not know yet.
        assert_eq!(state.queue, ["B"]);
        // Under another name it is the picked list's own.
        assert!(note_saved(&mut state, "A", "b", &saved("C:/m/b (2).mp3", "k")));
        assert_eq!(new(&state), [0, 1, 2]);
        assert_eq!(state.library.playlists[0].songs[1].path, Path::new("C:/m/b (2).mp3"));
    }

    #[test]
    fn only_a_song_that_was_saved_counts() {
        let info = job::SongInfo {
            id: "a".into(),
            title: "A".into(),
            artists: "x".into(),
            list: String::new(),
        };
        let mut job = job::Job::default();
        job.folder = "C:/m".into();
        job.ran.name = "title".into();
        job.add_songs(vec![info], &job::Batch::new(Vec::new(), "original", true));
        assert!(Saved::of(&job.songs[0], &job.folder).is_none());
        job.result("a", true, false, String::new(), Some("C:/m/A.m4a".into()));
        let saved = Saved::of(&job.songs[0], &job.folder).unwrap();
        // Its own settings, whatever is chosen by now.
        assert_eq!((saved.key.as_str(), saved.file.as_path()), ("C:/m|m4a|title", Path::new("C:/m/A.m4a")));
    }

    #[test]
    fn a_check_that_is_out_of_date_is_dropped() {
        let url = format!("{}0123456789abcdef", import::PREFIX);
        let mut state = State::default();
        state.library.playlists.push(Playlist { url: url.clone(), ..Default::default() });
        state.imports.insert(url.clone(), Head::new("N", 1));
        assert!(!out_of_date(&mut state, &url, Some(1)) && state.queue.is_empty());
        // Imported again while it was checked: checked once more.
        state.imports.insert(url.clone(), Head::new("N", 2));
        assert!(out_of_date(&mut state, &url, Some(1)));
        assert!(out_of_date(&mut state, &url, Some(1)) && state.queue.len() == 1);
        // Removed: nothing comes back.
        state.queue.clear();
        state.library.playlists.clear();
        assert!(out_of_date(&mut state, &url, Some(2)) && state.queue.is_empty());
        // A list added by link has no import to be out of date with.
        assert!(!out_of_date(&mut state, LINKED, None));
    }

    #[test]
    fn pictures_of_an_import_are_kept_and_removed_with_it() {
        let dir = temp("pictures");
        let (covers, folder, from) = (dir.join("covers"), dir.join("imports"), dir.join("from"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        let url = format!("{}0123456789abcdef", import::PREFIX);
        let pictures: Vec<String> = ["a.jpg", "b.png", "c.jpg", "d.jpg"]
            .iter()
            .map(|name| {
                std::fs::write(from.join(name), name).unwrap();
                from.join(name).display().to_string()
            })
            .collect();
        let kept = keep_mosaic(&covers, &url, &pictures).unwrap();
        assert_eq!(kept.len(), 4);
        assert_eq!(find_mosaic(&covers, &url), Some(kept));
        // Only four make a picture; fewer take the old ones away.
        assert_eq!(keep_mosaic(&covers, &url, &pictures[..1]), None);
        assert!(find_mosaic(&covers, &url).is_none() && files_in(&covers).is_empty());
        let odd = [pictures[0].clone(), pictures[1].clone(), pictures[2].clone(), "x.exe".into()];
        assert_eq!(keep_mosaic(&covers, &url, &odd), None);

        keep_mosaic(&covers, &url, &pictures).unwrap();
        let cover = covers.join("own.jpg");
        std::fs::write(&cover, "").unwrap();
        std::fs::write(import::file(&folder, &url).unwrap(), "{}").unwrap();
        std::fs::write(folder.join("fedcba9876543210.json"), "{}").unwrap();
        let removed = Playlist { url, cover: Some(cover), ..Default::default() };
        delete_files(&removed, Some(&covers), Some(&folder));
        assert!(files_in(&covers).is_empty());
        assert_eq!(files_in(&folder), ["fedcba9876543210.json"], "other files are left alone");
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
            ..Default::default()
        };
        apply(&mut library, url, &found, "k");
        let playlist = &library.playlists[0];
        assert_eq!(playlist.songs.len(), 2);
        assert!(playlist.songs[0].have && !playlist.songs[1].have);
        assert_eq!(describe(playlist, "k", None), ("2 songs · 1 new".into(), true));
        assert_eq!(describe(playlist, "other", None).0, "2 songs · Not checked");
        assert_eq!(read_answer(b"@@{\"type\":\"error\",\"text\":\"why\"}").err().unwrap(), "why");
        assert!(read_answer(b"crash").is_err());
        let left = br#"@@{"type":"leftout","lists":[{"name":"N","podcasts":1}]}
@@{"type":"playlist","name":"N","songs":[]}
"#;
        let found = read_answer(left).unwrap();
        assert_eq!(found.lists[0].message().unwrap(), "N: 1 song was left out. It is a podcast.");
        // A list of nothing but those has no songs, and none that are new.
        apply(&mut library, url, &found, "k");
        assert_eq!(describe(&library.playlists[0], "k", None), ("0 songs · Up to date".into(), false));
    }
}
