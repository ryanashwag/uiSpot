//! What the window shows. Rust owns it; the screens in ui/ only draw it.

use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::job::{Song, State};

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
    pub cover: Option<String>,
    /// Changes when the picture file is replaced.
    pub version: u64,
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
    pub name: String,
    pub detail: String,
    pub cover: Option<String>,
}

/// What is waiting to be downloaded.
#[derive(Serialize, Clone, Default, PartialEq)]
pub struct QueueView {
    pub items: Vec<QueueRow>,
    pub paused: bool,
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
    pub progress: f32,
    pub busy: bool,
    /// The number of the running job, which Cancel names.
    pub job: u64,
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
    View(View),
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
}

impl Ui {
    pub fn new(app: AppHandle, view: View) -> Self {
        let (events, queue) = mpsc::channel();
        // One thread sends them all: Tauri lets events sent from the window's own
        // thread overtake those from others.
        thread::spawn(move || {
            for event in queue {
                let _ = match event {
                    Event::View(view) => app.emit("view", view),
                    Event::Song(change) => app.emit("song", change),
                    Event::SongRemoved(index) => app.emit("song-removed", index),
                    Event::SongsCleared => app.emit("songs-cleared", ()),
                    Event::Queue(queue) => app.emit("queue", queue),
                };
            }
        });
        let screen = Screen { view, ..Default::default() };
        Ui { events, screen: Arc::new(Mutex::new(screen)) }
    }

    pub fn read<T>(&self, f: impl FnOnce(&View) -> T) -> T {
        f(&self.screen.lock().unwrap().view)
    }

    pub fn update<T>(&self, f: impl FnOnce(&mut View) -> T) -> T {
        let mut screen = self.screen.lock().unwrap();
        let out = f(&mut screen.view);
        let _ = self.events.send(Event::View(screen.view.clone()));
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
        status,
        error: match &song.state {
            State::Failed(why) => why.clone(),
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
