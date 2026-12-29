//! "From Spotify": the song the Spotify app has loaded, or the last one seen.
//!
//! Windows tells us what Spotify is playing but gives no link and keeps no
//! history, so the engine finds the link and we remember the song ourselves.

use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Sessions,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};

use crate::data_dir;
use crate::engine::{Control, CREATE_NO_WINDOW};
use crate::view::{Spotify, Ui};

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
    Some(data_dir()?.join("last-played.json"))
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

/// Notes what Spotify plays for as long as the app is open.
pub fn watch() {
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
        if control.cancelled() {
            return Err("Cancelled".into());
        }
        control.spawn(&mut command).map_err(|e| format!("Could not start the search: {e}"))?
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
        drop(done);
        answer
    });
    let _ = child.wait();
    control.lock().unwrap().ended();
    answer.unwrap_or_else(|| Err("The search stopped or took too long. Try again.".into()))
}

/// The song to offer and how it was found, or None if Spotify never played one.
fn song() -> Option<(Track, &'static str)> {
    if let Some((track, playing)) = current() {
        remember(&track);
        return Some((track, if playing { "Playing on Spotify" } else { "Paused on Spotify" }));
    }
    remembered().map(|track| (track, "Last played on Spotify"))
}

/// The one search that may be running, and the link it found.
#[derive(Default)]
pub struct Finder {
    control: Mutex<Arc<Mutex<Control>>>,
    /// Counts searches, so a stopped one can no longer change the screen.
    latest: Arc<AtomicU64>,
    link: Arc<Mutex<Option<String>>>,
}

impl Finder {
    pub fn cancel(&self) {
        self.latest.fetch_add(1, Ordering::SeqCst);
        self.control.lock().unwrap().lock().unwrap().cancel();
        *self.link.lock().unwrap() = None;
    }

    /// The link of the song on the screen, once.
    pub fn take(&self) -> Option<String> {
        self.link.lock().unwrap().take()
    }

    pub fn start(&self, ui: &Ui, engine: PathBuf) {
        self.cancel();
        let control = Arc::<Mutex<Control>>::default();
        *self.control.lock().unwrap() = control.clone();
        ui.update(|view| {
            view.spotify = Spotify { finding: true, ..Default::default() };
        });

        let (ui, latest, link) = (ui.clone(), self.latest.clone(), self.link.clone());
        let this = latest.load(Ordering::SeqCst);
        // Checked with the screen locked, so a stopped search cannot slip in after.
        let post = move |change: &dyn Fn(&mut Spotify)| {
            ui.update(|view| {
                if latest.load(Ordering::SeqCst) == this {
                    change(&mut view.spotify);
                }
            });
        };
        // Windows can take a moment to answer, so not even that is asked here.
        thread::spawn(move || {
            let Some((track, heading)) = song() else {
                return post(&|spotify| {
                    spotify.finding = false;
                    spotify.failed = true;
                    spotify.status = "Play a song in the Spotify app, then check again.".into();
                });
            };
            post(&|spotify| {
                spotify.heading = heading.into();
                spotify.title = track.title.clone();
                spotify.details = track.details();
                spotify.status = "Looking for its link…".into();
            });
            let answer = find_link(&engine, &track, &control);
            post(&|spotify| {
                spotify.finding = false;
                match &answer {
                    Ok(url) => {
                        *link.lock().unwrap() = Some(url.clone());
                        spotify.ready = true;
                        spotify.status = "Is this the song you want?".into();
                    }
                    Err(why) => {
                        spotify.failed = true;
                        spotify.status = why.clone();
                    }
                }
            });
        });
    }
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
