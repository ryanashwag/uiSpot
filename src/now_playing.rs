//! "From Spotify": the song the Spotify app has loaded, or the last one seen.
//!
//! Windows tells us what Spotify is playing but gives no link and keeps no
//! history, so the engine finds the link and we remember the song ourselves.

use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use slint::ComponentHandle;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Sessions,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};

use crate::engine::{Control, CREATE_NO_WINDOW};
use crate::{AppWindow, NowPlaying};

/// How often the song is noted while the app is open.
const WATCH_EVERY: Duration = Duration::from_secs(5);
/// A search that takes longer than this is stuck.
const TIME_LIMIT: Duration = Duration::from_secs(90);

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Track {
    title: String,
    artist: String,
    #[serde(default)]
    album: String,
    #[serde(default)]
    seconds: u32,
}

impl Track {
    /// False for adverts and for a player with nothing loaded.
    fn is_song(&self) -> bool {
        !self.title.is_empty() && !self.artist.is_empty() && self.title != "Advertisement"
    }

    fn details(&self) -> String {
        if self.album.is_empty() {
            self.artist.clone()
        } else {
            format!("{} · {}", self.artist, self.album)
        }
    }
}

/// The desktop app, from Spotify's installer or the Microsoft Store. A browser
/// only names itself, so the web player is not recognised.
fn is_spotify(app: &str) -> bool {
    app.eq_ignore_ascii_case("Spotify.exe") || app.starts_with("SpotifyAB.SpotifyMusic_")
}

fn read(session: &Session) -> windows::core::Result<(Track, bool)> {
    let media = session.TryGetMediaPropertiesAsync()?.join()?;
    let length = session.GetTimelineProperties()?.EndTime()?.Duration;
    let track = Track {
        title: media.Title()?.to_string(),
        artist: media.Artist()?.to_string(),
        album: media.AlbumTitle()?.to_string(),
        // Counted in units of 100 nanoseconds.
        seconds: ((length.max(0) + 5_000_000) / 10_000_000) as u32,
    };
    Ok((track, session.GetPlaybackInfo()?.PlaybackStatus()? == Status::Playing))
}

/// What the Spotify app has loaded, and whether it is playing right now.
fn current() -> Option<(Track, bool)> {
    let sessions = Sessions::RequestAsync().ok()?.join().ok()?.GetSessions().ok()?;
    let found = sessions
        .into_iter()
        .filter(|s| s.SourceAppUserModelId().is_ok_and(|app| is_spotify(&app.to_string())))
        .filter_map(|s| read(&s).ok())
        .filter(|(track, _)| track.is_song())
        // With two Spotify apps open, the one playing counts.
        .max_by_key(|(_, playing)| *playing);
    found
}

fn memory_file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("uiSpot").join("last-played.json"))
}

fn remembered() -> Option<Track> {
    let text = std::fs::read_to_string(memory_file()?).ok()?;
    serde_json::from_str(&text).ok().filter(Track::is_song)
}

/// Losing this is harmless, so a failure to write is ignored.
fn remember(track: &Track) {
    let (Some(path), Ok(text)) = (memory_file(), serde_json::to_string(track)) else { return };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, text);
}

fn watch() {
    thread::spawn(|| {
        let mut last = remembered();
        loop {
            if let Some((track, _)) = current() {
                if last.as_ref() != Some(&track) {
                    remember(&track);
                    last = Some(track);
                }
            }
            thread::sleep(WATCH_EVERY);
        }
    });
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Event {
    Found { url: String },
    Error { text: String },
    Status {},
}

/// Asks the engine for the track's Spotify link.
fn find_link(engine: &Path, track: &Track, control: &Mutex<Control>) -> Result<String, String> {
    let mut command = Command::new(engine);
    command
        .arg("--match")
        .arg(format!("--query={}", track.title))
        .arg(format!("--artist={}", track.artist))
        .arg(format!("--album={}", track.album))
        .arg(format!("--seconds={}", track.seconds))
        .env("PYTHONUTF8", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let mut child = {
        let mut control = control.lock().unwrap();
        if control.cancelled {
            return Err("Cancelled".into());
        }
        let child = command.spawn().map_err(|e| format!("Could not start the search: {e}"))?;
        control.pid = Some(child.id());
        child
    };

    let (done, waiting) = mpsc::channel::<()>();
    let stdout = child.stdout.take().expect("stdout is piped");
    let answer = thread::scope(|scope| {
        scope.spawn(move || {
            if waiting.recv_timeout(TIME_LIMIT) == Err(mpsc::RecvTimeoutError::Timeout) {
                control.lock().unwrap().cancel();
            }
        });
        let mut answer = None;
        for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            let Some(json) = line.trim_end().strip_prefix("@@") else { continue };
            match serde_json::from_str(json) {
                Ok(Event::Found { url }) => answer = Some(Ok(url)),
                Ok(Event::Error { text }) => answer = Some(Err(text)),
                Ok(Event::Status {}) | Err(_) => {}
            }
        }
        // The engine has closed its output; forget its id before it can be reused.
        control.lock().unwrap().pid = None;
        drop(done);
        answer
    });
    let _ = child.wait();
    answer.unwrap_or_else(|| Err("The search stopped or took too long. Try again.".into()))
}

/// The one search that may be running, and the link it found.
#[derive(Default)]
pub struct Finder {
    control: RefCell<Arc<Mutex<Control>>>,
    /// Counts searches, so a stopped one can no longer change the window.
    latest: Arc<AtomicU64>,
    link: Arc<Mutex<Option<String>>>,
}

impl Finder {
    pub fn cancel(&self) {
        self.latest.fetch_add(1, Ordering::SeqCst);
        self.control.borrow().lock().unwrap().cancel();
        *self.link.lock().unwrap() = None;
    }

    fn start(&self, ui: &AppWindow, engine: PathBuf) {
        self.cancel();
        let store = ui.global::<NowPlaying>();
        store.set_shown(true);
        store.set_ready(false);
        store.set_failed(false);

        let found = current()
            .map(|(track, playing)| {
                remember(&track);
                (track, if playing { "Playing on Spotify" } else { "Paused on Spotify" })
            })
            .or_else(|| remembered().map(|track| (track, "Last played on Spotify")));
        let Some((track, heading)) = found else {
            store.set_heading("Spotify".into());
            store.set_title("No song found".into());
            store.set_details("".into());
            store.set_failed(true);
            store.set_status("Play a song in the Spotify app, then try again.".into());
            return;
        };
        store.set_heading(heading.into());
        store.set_title(track.title.as_str().into());
        store.set_details(track.details().into());
        store.set_status("Finding it on Spotify…".into());

        let control = Arc::<Mutex<Control>>::default();
        *self.control.borrow_mut() = control.clone();
        let (weak, latest, link) = (ui.as_weak(), self.latest.clone(), self.link.clone());
        let this = latest.load(Ordering::SeqCst);
        thread::spawn(move || {
            let answer = find_link(&engine, &track, &control);
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if latest.load(Ordering::SeqCst) != this {
                    return;
                }
                let store = ui.global::<NowPlaying>();
                match answer {
                    Ok(url) => {
                        *link.lock().unwrap() = Some(url);
                        store.set_status("Download this song?".into());
                        store.set_ready(true);
                    }
                    Err(why) => {
                        store.set_status(why.into());
                        store.set_failed(true);
                    }
                }
            });
        });
    }
}

/// Connects the button and the card. `download` is called with a confirmed link.
pub fn setup(
    ui: &AppWindow,
    engine: PathBuf,
    download: impl Fn(&AppWindow, String) + 'static,
) -> Rc<Finder> {
    watch();
    let finder = Rc::new(Finder::default());
    let store = ui.global::<NowPlaying>();

    store.on_find({
        let (weak, finder) = (ui.as_weak(), finder.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            if !ui.get_busy() {
                finder.start(&ui, engine.clone());
            }
        }
    });

    store.on_confirm({
        let (weak, finder) = (ui.as_weak(), finder.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            if ui.get_busy() {
                return;
            }
            let Some(link) = finder.link.lock().unwrap().take() else { return };
            ui.global::<NowPlaying>().set_shown(false);
            download(&ui, link);
        }
    });

    store.on_dismiss({
        let (weak, finder) = (ui.as_weak(), finder.clone());
        move || {
            finder.cancel();
            if let Some(ui) = weak.upgrade() {
                ui.global::<NowPlaying>().set_shown(false);
            }
        }
    });

    finder
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, artist: &str) -> Track {
        Track { title: title.into(), artist: artist.into(), album: String::new(), seconds: 1 }
    }

    #[test]
    fn only_the_spotify_app_counts() {
        assert!(is_spotify("Spotify.exe"));
        assert!(is_spotify("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
        assert!(!is_spotify("308046B0AF4A39CB"));
        assert!(!is_spotify("NotSpotify.exe"));
    }

    #[test]
    fn adverts_are_not_songs() {
        assert!(track("Sneaky Snitch", "Kevin MacLeod").is_song());
        assert!(!track("Advertisement", "Someone").is_song());
        assert!(!track("Spotify", "").is_song());
    }

    /// Run by hand with the Spotify app open: cargo test -- --ignored --nocapture
    #[test]
    #[ignore]
    fn what_spotify_reports() {
        println!("{:?}", current());
    }
}
