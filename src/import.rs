//! Playlists imported from an Exportify file: what is kept about each one, and
//! reading the file. The engine reads it (engine/imports.py); the songs pass
//! through here as they are.

use std::hash::{BuildHasher, RandomState};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::ipc::{InvokeBody, Request};
use tauri::{State, WebviewWindow};

use crate::engine::{ask, Control};
use crate::job::LeftOut;
use crate::view::Ui;
use crate::{data_dir, engine_exe, fix, App};

/// The "link" of an imported list, before its id. Also in engine/imports.py.
pub const PREFIX: &str = "uispot:import:";
/// Also in engine/imports.py.
pub const GONE: &str = "The imported file is gone. Import it again.";
/// Also in engine/engine.py. The message bar offers the import beside it.
pub const PRIVATE: &str = "This playlist can't be opened. If it is private, make it public in \
                           Spotify, or import it from a file.";
const NOT_READ: &str = "That file could not be read.";
const TOO_BIG: &str = "That file is too big for uiSpot to read.";
/// The largest file taken. Also in engine/imports.py and ui/app.js.
const FILE_LIMIT: u64 = 50 * 1024 * 1024;
const EXPORTIFY: &str = "https://exportify.app/";
/// A reading that takes longer than this is stuck.
const TIME_LIMIT: Duration = Duration::from_secs(180);

/// The id in an imported list's link. Checked, as it becomes part of a path.
pub fn id(url: &str) -> Option<&str> {
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    url.strip_prefix(PREFIX).filter(|id| id.len() == 16 && id.bytes().all(hex))
}

pub fn is_import(url: &str) -> bool {
    id(url).is_some()
}

/// Sixteen hex digits nobody has had.
pub fn random_id() -> String {
    // A new RandomState is keyed at random.
    format!("{:016x}", RandomState::new().hash_one(now()))
}

/// Milliseconds since 1970, which tell one import of a list from the next.
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_millis() as u64)
}

/// Where imported lists are kept.
pub fn folder() -> Option<PathBuf> {
    Some(data_dir()?.join("imports"))
}

/// The file of an imported list, or None if `url` is not one.
pub fn file(folder: &Path, url: &str) -> Option<PathBuf> {
    Some(folder.join(format!("{}.json", id(url)?)))
}

/// What an imported list's own file holds.
#[derive(Serialize)]
pub struct Stored {
    pub name: String,
    pub imported: u64,
    pub songs: Vec<Value>,
}

/// The same without the songs, which are the engine's business.
#[derive(Deserialize, Clone, Default, Debug)]
pub struct Head {
    pub name: String,
    pub imported: u64,
    songs: Vec<IgnoredAny>,
}

impl Head {
    pub fn new(name: &str, imported: u64) -> Head {
        Head { name: name.into(), imported, songs: Vec::new() }
    }
}

/// None if the file is missing or damaged.
pub fn head(file: &Path) -> Option<Head> {
    let mut head: Head = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    head.songs = Vec::new();
    Some(head)
}

/// Takes the internal links out of a text: they mean nothing to anyone.
pub fn scrub(text: &str) -> String {
    let mut parts = text.split(PREFIX);
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        out.push_str("an imported list");
        out.push_str(part.trim_start_matches(|c: char| c.is_ascii_alphanumeric()));
    }
    out
}

// ---- Reading a file

/// One list found in a file.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct List {
    pub name: String,
    pub songs: Vec<Value>,
    files: usize,
    podcasts: usize,
    gone: usize,
    other: usize,
    /// It has more songs than are taken.
    capped: bool,
}

impl List {
    /// What to say about the songs that were not taken.
    pub fn notes(&self) -> Vec<String> {
        let left = LeftOut {
            name: self.name.clone(),
            files: self.files,
            podcasts: self.podcasts,
            gone: self.gone,
            other: self.other,
            albums: 0,
        };
        let capped = self
            .capped
            .then(|| format!("{}: only the first 50,000 songs were taken.", self.name));
        left.message().into_iter().chain(capped).collect()
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Event {
    Imported { lists: Vec<List> },
    Error { text: String },
}

/// The one reading that may be going on, and what the last one found.
#[derive(Default)]
struct Reading {
    /// Counts them, so that a late answer changes nothing.
    number: u64,
    control: Arc<Mutex<Control>>,
    /// The file picked, until it is read.
    picked: Option<PathBuf>,
    /// The dropped file, written out for the engine.
    dropped: Option<PathBuf>,
    lists: Vec<List>,
    closed: bool,
}

#[derive(Default)]
pub struct Importer(Mutex<Reading>);

impl Importer {
    /// Stops the reading and forgets what was found. Returns the number of the
    /// next one.
    pub fn cancel(&self) -> u64 {
        let mut reading = self.0.lock().unwrap();
        reading.control.lock().unwrap().cancel();
        reading.control = Arc::default();
        reading.number += 1;
        reading.picked = None;
        if let Some(file) = reading.dropped.take() {
            let _ = std::fs::remove_file(file);
        }
        reading.lists = Vec::new();
        reading.number
    }

    pub fn shut_down(&self) {
        self.cancel();
        self.0.lock().unwrap().closed = true;
    }

    /// What stops reading number `number`, if that is still wanted.
    fn control(&self, number: u64) -> Option<Arc<Mutex<Control>>> {
        let reading = self.0.lock().unwrap();
        (reading.number == number && !reading.closed).then(|| reading.control.clone())
    }

    fn keep(&self, number: u64, lists: Vec<List>) -> bool {
        let mut reading = self.0.lock().unwrap();
        let current = reading.number == number;
        if current {
            reading.lists = lists;
        }
        current
    }

    /// The chosen lists of reading `number`, which is then over. None if it is
    /// not the latest one.
    fn take(&self, number: u64, chosen: &[usize]) -> Option<Vec<List>> {
        let mut reading = self.0.lock().unwrap();
        if reading.number != number || reading.lists.is_empty() {
            return None;
        }
        let lists = std::mem::take(&mut reading.lists);
        Some(lists.into_iter().enumerate().filter(|(i, _)| chosen.contains(i)).map(|(_, l)| l).collect())
    }
}

/// What the card is told about a file.
#[derive(Serialize, Default, Debug)]
pub struct Answer {
    /// Names this reading. 0: it was stopped.
    number: u64,
    file: String,
    lists: Vec<Offered>,
    error: String,
}

#[derive(Serialize, Debug)]
struct Offered {
    name: String,
    songs: usize,
    /// A list of this name was imported before, and will be updated.
    here: bool,
}

/// Asks the engine what is in the file.
fn run_engine(path: &Path, name: &str, control: &Mutex<Control>) -> Result<Vec<List>, String> {
    let mut command = Command::new(engine_exe());
    command
        .arg("--read-import")
        .arg(format!("--query={}", path.display()))
        .arg(format!("--import-name={name}"));
    let mut found = None;
    let late = ask(&mut command, control, TIME_LIMIT, |json| {
        match serde_json::from_str::<Event>(json) {
            Ok(Event::Imported { lists }) => found = Some(Ok(lists)),
            Ok(Event::Error { text }) => found = Some(Err(text)),
            Err(_) => {}
        }
    })
    .map_err(|e| format!("Could not start the engine: {e}"))?;
    found.unwrap_or_else(|| {
        Err(if late { "Reading the file took too long." } else { NOT_READ }.into())
    })
}

/// Reads `path`, which is called `name`, as reading number `number`.
fn read(app: &App, number: u64, path: &Path, name: String) -> Answer {
    let Some(control) = app.importer.control(number) else { return Answer::default() };
    let found = if std::fs::metadata(path).is_ok_and(|m| m.len() > FILE_LIMIT) {
        Err(TOO_BIG.into())
    } else {
        run_engine(path, &name, &control)
    };
    if app.importer.control(number).is_none() {
        return Answer::default();
    }
    let answer = Answer { number, file: name, ..Default::default() };
    match found {
        Err(error) => Answer { error, ..answer },
        Ok(lists) => {
            let here = app.checker.imported_names();
            let offered = lists
                .iter()
                .map(|list| Offered {
                    name: list.name.clone(),
                    songs: list.songs.len(),
                    here: here.contains(&list.name.to_lowercase()),
                })
                .collect();
            if !app.importer.keep(number, lists) {
                return Answer::default();
            }
            Answer { lists: offered, ..answer }
        }
    }
}

/// The Choose file button. None if nothing was chosen.
// Async, so the dialog does not block the window's own thread.
#[tauri::command]
pub async fn import_pick(window: WebviewWindow, app: State<'_, App>) -> Result<Option<u64>, ()> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .add_filter("Exportify file", &["csv", "zip"]);
    if let Some(downloads) = dirs::download_dir() {
        dialog = dialog.set_directory(downloads);
    }
    let Some(picked) = dialog.pick_file().await else { return Ok(None) };
    let number = app.importer.cancel();
    app.importer.0.lock().unwrap().picked = Some(picked.path().to_path_buf());
    Ok(Some(number))
}

/// Reads the file that was picked as number `number`.
#[tauri::command]
pub async fn import_read(app: State<'_, App>, number: u64) -> Result<Answer, ()> {
    let path = {
        let mut reading = app.importer.0.lock().unwrap();
        if reading.number != number {
            return Ok(Answer::default());
        }
        reading.picked.take()
    };
    let Some(path) = path else { return Ok(Answer::default()) };
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Ok(read(&app, number, &path, name))
}

/// Undoes the page's encodeURIComponent.
fn percent_decoded(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        let code = (first == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        match code {
            Some(byte) => {
                bytes.push(byte);
                rest = &tail[2..];
            }
            None => {
                bytes.push(first);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A file dropped on the page: its bytes, and its name in a header.
#[tauri::command]
pub async fn import_drop(request: Request<'_>, app: State<'_, App>) -> Result<Answer, ()> {
    let number = app.importer.cancel();
    let name = request.headers().get("x-file-name").and_then(|name| name.to_str().ok());
    let name = percent_decoded(name.unwrap_or_default());
    let failed = |error: &str| Answer { number, error: error.into(), ..Default::default() };
    let InvokeBody::Raw(bytes) = request.body() else { return Ok(failed(NOT_READ)) };
    if bytes.len() as u64 > FILE_LIMIT {
        return Ok(failed(TOO_BIG));
    }
    let path = std::env::temp_dir().join(format!("uiSpot-import-{}", random_id()));
    {
        // Known before it is there, so that closing the app removes it.
        let mut reading = app.importer.0.lock().unwrap();
        if reading.number != number {
            return Ok(Answer::default());
        }
        reading.dropped = Some(path.clone());
    }
    let answer = match std::fs::write(&path, bytes) {
        Ok(()) => read(&app, number, &path, name),
        Err(_) => failed(NOT_READ),
    };
    let _ = std::fs::remove_file(path);
    Ok(answer)
}

/// Adds the chosen lists of reading `number`. The page names them by place only.
#[tauri::command]
pub async fn import_add(
    app: State<'_, App>,
    ui: State<'_, Ui>,
    number: u64,
    chosen: Vec<usize>,
) -> Result<(), String> {
    let lists = app.importer.take(number, &chosen).ok_or("Choose the file again.")?;
    app.checker.import(&ui, lists)
}

/// The card was closed, or its reading given up.
#[tauri::command]
pub fn import_cancel(app: State<App>) {
    app.importer.cancel();
}

#[tauri::command]
pub fn open_exportify(ui: State<Ui>) {
    if fix::open_url(EXPORTIFY).is_err() {
        ui.update(|view| view.detail = format!("Exportify is at {EXPORTIFY}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_id_becomes_a_path() {
        let url = format!("{PREFIX}0123456789abcdef");
        assert_eq!(id(&url), Some("0123456789abcdef"));
        assert!(is_import(&url) && is_import(&format!("{PREFIX}{}", random_id())));
        assert_ne!(random_id(), random_id());
        let folder = Path::new(r"C:\data\imports");
        assert_eq!(file(folder, &url), Some(folder.join("0123456789abcdef.json")));
        for bad in [
            "",
            "0123456789abcde",
            "0123456789abcdef0",
            "0123456789ABCDEF",
            r"..\..\..\settings",
            "../0123456789abc",
            "0123456789abcde:",
        ] {
            assert_eq!(file(folder, &format!("{PREFIX}{bad}")), None, "{bad}");
        }
        assert_eq!(file(folder, "https://open.spotify.com/playlist/0123456789abcdef"), None);
    }

    #[test]
    fn a_missing_or_damaged_file_has_no_name() {
        let dir = std::env::temp_dir().join(format!("uispot-head-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.json");
        assert!(head(&file).is_none());
        for damaged in ["", "{", "[]", r#"{"name":"N"}"#, r#"{"name":"N","imported":1}"#] {
            std::fs::write(&file, damaged).unwrap();
            assert!(head(&file).is_none(), "{damaged}");
        }
        std::fs::write(&file, r#"{"name":"N","imported":5,"songs":[{"url":"u"}]}"#).unwrap();
        let head = head(&file).unwrap();
        assert_eq!((head.name.as_str(), head.imported), ("N", 5));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_internal_link_is_never_shown() {
        let url = format!("{PREFIX}0123456789abcdef");
        assert_eq!(scrub("No link here."), "No link here.");
        assert_eq!(
            scrub(&format!("{url}: failed for '{url}', and {PREFIX}")),
            "an imported list: failed for 'an imported list', and an imported list"
        );
    }

    #[test]
    fn a_late_answer_adds_nothing() {
        let importer = Importer::default();
        let list = |name: &str| List { name: name.into(), ..Default::default() };
        let first = importer.cancel();
        let control = importer.control(first).unwrap();
        // Another file, or the card was closed: the first reading is stopped.
        let second = importer.cancel();
        assert!(control.lock().unwrap().cancelled() && importer.control(first).is_none());
        assert!(!importer.keep(first, vec![list("a")]));
        assert!(importer.keep(second, vec![list("b"), list("c"), list("d")]));
        assert!(importer.take(first, &[0]).is_none());
        // By place, and only once.
        let taken = importer.take(second, &[2, 0, 9]).unwrap();
        assert_eq!(taken.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["b", "d"]);
        assert!(importer.take(second, &[0]).is_none());
        importer.shut_down();
        assert!(importer.control(importer.cancel()).is_none());
    }

    #[test]
    fn what_was_left_out_is_said_by_kind() {
        let answer = r#"{"type":"imported","lists":[{"name":"Road trip","songs":[{}],"files":1,
            "podcasts":0,"gone":0,"other":0,"capped":true}]}"#;
        let Ok(Event::Imported { lists }) = serde_json::from_str(answer) else { panic!() };
        assert_eq!(
            lists[0].notes(),
            [
                "Road trip: 1 song was left out. It is a file from a computer.",
                "Road trip: only the first 50,000 songs were taken."
            ]
        );
        assert!(List::default().notes().is_empty());
    }

    #[test]
    fn a_name_from_a_header_is_read_back() {
        assert_eq!(percent_decoded("Road%20trip%20%E2%99%A5.csv"), "Road trip ♥.csv");
        assert_eq!(percent_decoded("100%.csv%2"), "100%.csv%2");
    }
}
