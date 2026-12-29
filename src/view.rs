//! What the window shows. Rust owns it; the screens in ui/ only draw it.

use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::ask;
use crate::import;
use crate::job::{Song, State};
use crate::links::Refusal;
use crate::report::Failure;
use crate::taskbar::{Shown, Taskbar};

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct SongRow {
    pub id: String,
    pub title: String,
    pub artists: String,
    pub status: String,
    pub error: String,
    pub progress: f32,
    pub active: bool,
    pub can_retry: bool,
    pub can_fix: bool,
    /// There is a file to play.
    pub has_file: bool,
    /// The picture file, if the engine has saved one.
    pub cover: Option<String>,
}

/// Other audio found for a song.
#[derive(Serialize, Clone)]
pub struct Match {
    pub url: String,
    pub title: String,
    pub by: String,
    pub length: String,
    pub difference: String,
    /// How far the length is off: 0 about the same, 1 a little, 2 a lot.
    pub off: u8,
    pub official: bool,
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Fix {
    pub open: bool,
    pub title: String,
    pub artists: String,
    pub length: String,
    /// Progress while searching, or why there is nothing to show.
    pub status: String,
    pub failed: bool,
    pub matches: Vec<Match>,
    pub link_error: String,
}

/// The song found in the Spotify app, waiting to be confirmed.
#[derive(Serialize, Clone, Default)]
pub struct Spotify {
    /// Whether it is playing, paused or was played before.
    pub heading: String,
    /// Empty if there is no song.
    pub title: String,
    pub details: String,
    /// The picture file, once the engine has saved it.
    pub cover: Option<String>,
    /// Progress, the question, or why there is nothing to download.
    pub status: String,
    pub finding: bool,
    pub failed: bool,
    pub ready: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub url: String,
    pub name: String,
    pub info: String,
    pub has_new: bool,
    pub checking: bool,
    /// `info` says what is wrong with it, which may take more than a line.
    pub problem: bool,
    pub cover: Option<String>,
    /// Changes when the picture file is replaced.
    pub version: u64,
    /// When an imported list was imported, in seconds; 0 for any other.
    pub imported: u64,
    /// The imported Liked Songs, whose tile is a heart.
    pub heart: bool,
    /// Four pictures, shown together instead of `cover`.
    pub mosaic: Vec<String>,
}

/// A song found by name.
#[derive(Serialize, Clone, Default)]
pub struct Hit {
    pub url: String,
    pub title: String,
    pub artists: String,
    pub album: String,
    pub length: String,
    pub cover: Option<String>,
}

/// The list of songs under the box.
#[derive(Serialize, Clone, Default)]
pub struct Search {
    pub open: bool,
    /// Why there is no list, or that one is coming.
    pub status: String,
    pub results: Vec<Hit>,
}

#[derive(Serialize, Clone, PartialEq)]
pub struct QueueRow {
    pub id: u64,
    pub url: String,
    pub name: String,
    pub detail: String,
    pub cover: Option<String>,
}

/// What is waiting to be downloaded.
#[derive(Serialize, Clone, Default, PartialEq)]
pub struct QueueView {
    pub items: Vec<QueueRow>,
    pub paused: bool,
    /// The link being downloaded, which has no row of its own.
    pub running: Option<String>,
}

#[derive(Serialize, Clone, Default)]
pub struct Playlists {
    pub cards: Vec<Card>,
    pub message: String,
    pub checking: bool,
}

/// Everything except the song list, which is sent a row at a time.
#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub folder: String,
    pub format: String,
    pub quality: String,
    pub name: String,
    pub lyrics: bool,
    pub overwrite: bool,
    pub theme: String,
    pub scale: u32,
    pub status: String,
    pub summary: String,
    pub detail: String,
    /// An ordinary message, shown when there is no other. It never takes the
    /// place of a failure.
    pub note: String,
    /// The latest failure put in `detail`, with what is behind it.
    #[serde(skip)]
    pub failure: Option<Failure>,
    /// The number of that failure if `detail` is it, so Copy details is offered;
    /// otherwise 0.
    pub copyable: u64,
    /// The message is about a list that can be imported instead.
    pub can_import: bool,
    /// How many failures have been shown, which numbers them.
    #[serde(skip)]
    pub failures: u64,
    pub progress: f32,
    pub busy: bool,
    /// The number of the running job, which Cancel names.
    pub job: u64,
    /// The latest job that was a new download the user started, not a retry or fix.
    pub asked_job: u64,
    /// The queue was paused for want of internet, disk space or the save folder,
    /// and nothing has started since.
    #[serde(skip)]
    pub stopped: bool,
    /// The artist being asked about.
    pub ask: Option<ask::Card>,
    /// This copy's version.
    pub version: String,
    /// The newer version GitHub told of, or empty.
    #[serde(skip)]
    pub found_version: String,
    /// The one whose notice was closed.
    #[serde(skip)]
    pub seen_version: String,
    /// Whether to tell about new versions.
    pub tell_new: bool,
    /// The newer version to show by Settings, or empty.
    pub newer: String,
    /// Whether the notice about it is up.
    pub notice: bool,
    /// Whether to say when downloads finish.
    pub notify: bool,
    pub cancelling: bool,
    pub has_retryable: bool,
    pub settings_error: String,
    /// Updates come from a folder on this computer, not the download page.
    pub local_updates: bool,
    /// A newer build was found; the button now installs it.
    pub update_ready: bool,
    pub update_status: String,
    pub fix: Fix,
    pub search: Search,
    pub spotify: Spotify,
    pub playlists: Playlists,
}

impl View {
    pub fn show_failure(&mut self, mut failure: Failure) {
        failure.message = import::scrub(&failure.message);
        self.detail = failure.message.clone();
        self.failure = Some(failure);
        // Two can read the same, so words do not tell them apart.
        self.failures += 1;
    }

    /// Adds a line to the ordinary message, unless it is there.
    pub fn add_note(&mut self, line: &str) {
        if !self.note.lines().any(|said| said == line) {
            if !self.note.is_empty() {
                self.note.push('\n');
            }
            self.note.push_str(line);
        }
    }

    /// The failure with this number, if it is still the one in the bar.
    pub fn failure_numbered(&self, number: u64) -> Option<&Failure> {
        self.failure.as_ref().filter(|_| number != 0 && number == self.copyable)
    }

    /// What follows from the rest, worked out after every change.
    fn settle(&mut self) {
        // Any other message set since takes the button away.
        let shown = |f: &Failure| f.message == self.detail && !self.detail.is_empty();
        self.copyable = if self.failure.as_ref().is_some_and(shown) { self.failures } else { 0 };
        let offers = |said: &str| self.detail.contains(said);
        self.can_import = offers(import::PRIVATE) || offers(Refusal::Liked.reason());
        self.newer = if self.tell_new { self.found_version.clone() } else { String::new() };
        // Messages come first: the notice waits until there is none.
        self.notice = !self.newer.is_empty()
            && self.newer != self.seen_version
            && self.detail.is_empty()
            && self.note.is_empty();
    }
}

#[derive(Default)]
struct Screen {
    view: View,
    songs: Vec<SongRow>,
    queue: QueueView,
}

#[derive(Serialize, Clone)]
pub struct Snapshot {
    view: View,
    songs: Vec<SongRow>,
    queue: QueueView,
}

#[derive(Serialize, Clone)]
struct RowChange {
    index: usize,
    row: SongRow,
}

/// What the page is told.
enum Event {
    View(Box<View>),
    Song(RowChange),
    SongRemoved(usize),
    SongsCleared,
    /// Sent apart from the view, which goes out with every bit of progress.
    Queue(QueueView),
}

/// A handle on the window, usable from any thread. Events are queued while the
/// lock is held, so they arrive in the order the changes were made.
#[derive(Clone)]
pub struct Ui {
    events: mpsc::Sender<Event>,
    screen: Arc<Mutex<Screen>>,
    taskbar: Arc<Taskbar>,
    app: AppHandle,
}

impl Ui {
    pub fn new(app: AppHandle, view: View) -> Self {
        let (events, queue) = mpsc::channel();
        let taskbar = Arc::<Taskbar>::default();
        let (handle, bar) = (app.clone(), taskbar.clone());
        // One thread sends them all: Tauri lets events sent from the window's own
        // thread overtake those from others. It also keeps the taskbar in step,
        // in the same order and with nothing locked.
        thread::spawn(move || {
            let mut shown = Shown::default();
            for event in queue {
                match &event {
                    Event::View(view) => shown.view(view),
                    Event::Queue(queue) => shown.paused = queue.paused,
                    _ => {}
                }
                bar.show(handle.get_webview_window("main"), shown.bar());
                let _ = match event {
                    Event::View(view) => handle.emit("view", view),
                    Event::Song(change) => handle.emit("song", change),
                    Event::SongRemoved(index) => handle.emit("song-removed", index),
                    Event::SongsCleared => handle.emit("songs-cleared", ()),
                    Event::Queue(queue) => handle.emit("queue", queue),
                };
            }
        });
        let screen = Screen { view, ..Default::default() };
        Ui { events, screen: Arc::new(Mutex::new(screen)), taskbar, app }
    }

    /// On closing: takes the progress off the taskbar.
    pub fn close_taskbar(&self) {
        self.taskbar.close(self.app.get_webview_window("main"));
    }

    pub fn read<T>(&self, f: impl FnOnce(&View) -> T) -> T {
        f(&self.screen.lock().unwrap().view)
    }

    pub fn update<T>(&self, f: impl FnOnce(&mut View) -> T) -> T {
        let mut screen = self.screen.lock().unwrap();
        let out = f(&mut screen.view);
        screen.view.settle();
        let _ = self.events.send(Event::View(Box::new(screen.view.clone())));
        out
    }

    pub fn snapshot(&self) -> Snapshot {
        let screen = self.screen.lock().unwrap();
        let (view, songs, queue) =
            (screen.view.clone(), screen.songs.clone(), screen.queue.clone());
        Snapshot { view, songs, queue }
    }

    pub fn set_queue(&self, queue: QueueView) {
        let mut screen = self.screen.lock().unwrap();
        if screen.queue != queue {
            screen.queue = queue.clone();
            let _ = self.events.send(Event::Queue(queue));
        }
    }

    pub fn clear_songs(&self) {
        let mut screen = self.screen.lock().unwrap();
        screen.songs.clear();
        let _ = self.events.send(Event::SongsCleared);
    }

    /// Takes rows out of the list. `rows` runs from the last to the first.
    pub fn remove_songs(&self, rows: &[usize]) {
        let mut screen = self.screen.lock().unwrap();
        for &index in rows {
            if index < screen.songs.len() {
                screen.songs.remove(index);
                let _ = self.events.send(Event::SongRemoved(index));
            }
        }
    }

    /// Writes songs into the list, appending new ones.
    pub fn update_songs(&self, songs: Vec<(usize, Song)>) {
        let mut screen = self.screen.lock().unwrap();
        for (i, song) in songs {
            let mut new = row(&song);
            let index = i.min(screen.songs.len());
            match screen.songs.get_mut(index) {
                Some(old) => {
                    new.cover = old.cover.take();
                    *old = new.clone();
                }
                None => screen.songs.push(new.clone()),
            }
            let _ = self.events.send(Event::Song(RowChange { index, row: new }));
        }
    }

    pub fn set_cover(&self, index: usize, path: &Path) {
        let mut screen = self.screen.lock().unwrap();
        if let Some(row) = screen.songs.get_mut(index) {
            row.cover = Some(path.display().to_string());
            let row = row.clone();
            let _ = self.events.send(Event::Song(RowChange { index, row }));
        }
    }
}

/// The cover is left empty; `update_songs` keeps the one already shown.
fn row(song: &Song) -> SongRow {
    let (status, progress) = match &song.state {
        State::Waiting => ("Waiting".to_string(), 0.0),
        State::Active { percent, status } => {
            (format!("{status} · {percent}%"), f32::from(*percent) / 100.0)
        }
        State::Saved => ("Saved".into(), 1.0),
        State::Skipped => ("Already downloaded".into(), 1.0),
        State::Failed(why) => {
            let kept = if song.source.is_some() && song.file.is_some() {
                " (old file kept)"
            } else {
                ""
            };
            (format!("Failed{kept}: {}", why.replace(['\r', '\n'], " ")), 0.0)
        }
        State::Cancelled => ("Cancelled".into(), 0.0),
    };
    SongRow {
        id: song.id.clone(),
        title: song.label(),
        artists: song.artists.clone(),
        status: import::scrub(&status),
        error: match &song.state {
            State::Failed(why) => import::scrub(why),
            _ => String::new(),
        },
        progress,
        active: matches!(song.state, State::Active { .. }),
        can_retry: song.state.retryable(),
        can_fix: song.fixable(),
        has_file: song.file.is_some(),
        cover: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_failure_has_a_number_of_its_own() {
        let mut view = View::default();
        let failure = Failure { message: "A: no".into(), ..Default::default() };
        view.show_failure(failure.clone());
        view.settle();
        let first = view.copyable;
        // Another song fails in the very same words.
        view.show_failure(failure);
        view.settle();
        assert!(first != 0 && view.copyable != first);
        assert!(view.failure_numbered(first).is_none());
        assert!(view.failure_numbered(view.copyable).is_some());

        view.detail = "Something else".into();
        view.settle();
        assert_eq!(view.copyable, 0);
        assert!(view.failure_numbered(0).is_none());
    }

    #[test]
    fn the_import_is_offered_where_it_helps() {
        let mut view = View::default();
        let mut offered = |said: &str| {
            view.detail = said.into();
            view.settle();
            view.can_import
        };
        assert!(offered(import::PRIVATE));
        assert!(offered(&format!("Road trip: {}", import::PRIVATE)));
        assert!(offered(Refusal::Liked.reason()));
        assert!(offered(&format!("Added 1 link. Skipped 1: {}", Refusal::Liked.reason())));
        assert!(!offered(Refusal::Podcast.reason()));
        assert!(!offered(""));
    }

    #[test]
    fn the_internal_link_is_not_shown() {
        let url = format!("{}0123456789abcdef", import::PREFIX);
        let mut view = View::default();
        view.show_failure(Failure { message: format!("{url}: no"), ..Default::default() });
        view.settle();
        assert!(!view.detail.contains("uispot:") && view.copyable != 0);

        let mut job = crate::job::Job::default();
        let info = crate::job::SongInfo { id: url.clone(), title: url.clone(), artists: String::new(), list: String::new() };
        job.add_songs(vec![info], &crate::job::Batch::new(Vec::new(), "mp3", true));
        job.result(&url, false, false, format!("could not read {url}"), None);
        let row = row(&job.songs[0]);
        let shown = [row.title.as_str(), &row.status, &row.error];
        assert!(shown.iter().all(|text| !text.contains("uispot:")), "{shown:?}");
        assert_eq!(row.title, "Imported playlist");
        // The name the engine knows is kept.
        job.songs[0].title = "Road trip".into();
        assert_eq!(job.songs[0].label(), "Road trip");
    }

    #[test]
    fn the_notice_gives_way_to_messages() {
        let mut view = View { tell_new: true, ..Default::default() };
        view.settle();
        assert!(!view.notice && view.newer.is_empty());
        view.found_version = "0.3.0".into();
        view.settle();
        assert!(view.notice && view.newer == "0.3.0");

        // A failure or another message is never covered or replaced.
        view.show_failure(Failure { message: "A: no".into(), ..Default::default() });
        view.settle();
        assert!(!view.notice && view.detail == "A: no" && view.copyable != 0);
        view.detail.clear();
        view.add_note("Road trip: 1 song was left out.");
        view.add_note("Road trip: 1 song was left out.");
        view.settle();
        assert!(!view.notice && view.note.lines().count() == 1);
        view.note.clear();
        view.settle();
        assert!(view.notice);

        // Closed: not again for this version, but still shown by Settings.
        view.seen_version = "0.3.0".into();
        view.settle();
        assert!(!view.notice && view.newer == "0.3.0");
        view.found_version = "0.4.0".into();
        view.settle();
        assert!(view.notice);
        // Switched off.
        view.tell_new = false;
        view.settle();
        assert!(!view.notice && view.newer.is_empty());
    }
}
