//! The Fix screen: searching for other audio and checking links.

use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::engine::{Control, CREATE_NO_WINDOW};
use crate::{AppWindow, Match};

/// A search that takes longer than this is stuck.
const TIME_LIMIT: Duration = Duration::from_secs(90);
const NOT_A_LINK: &str = "Paste a link to one song on YouTube, YouTube Music or SoundCloud.";

/// Returns the link in a plain form that is safe to hand to the engine or the
/// browser: http(s), a known site, one video or track.
pub fn clean_link(link: &str) -> Result<String, &'static str> {
    let link = link.trim();
    // "|" separates the two links the engine is given.
    if link.len() > 500 || link.chars().any(|c| !c.is_ascii_graphic() || "|\"'<>\\^`{}".contains(c)) {
        return Err(NOT_A_LINK);
    }
    let (scheme, rest) = link.split_once("://").ok_or(NOT_A_LINK)?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return Err(NOT_A_LINK);
    }
    let rest = rest.split('#').next().unwrap_or_default();
    let (address, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (host, path) = address.split_once('/').unwrap_or((address, ""));
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let video = |id: Option<&str>, site: &str| {
        id.filter(|id| {
            id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .map(|id| format!("https://{site}.youtube.com/watch?v={id}"))
        .ok_or("That link is not one video. Open the song and copy its own link.")
    };
    let watched = || query.split('&').find_map(|pair| pair.strip_prefix("v="));
    match host.to_ascii_lowercase().as_str() {
        "youtu.be" => video(parts.first().copied(), "www"),
        host @ ("youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com") => {
            let id = match parts.as_slice() {
                ["watch"] => watched(),
                ["shorts" | "live" | "embed", id] => Some(*id),
                _ => None,
            };
            video(id, if host.starts_with("music") { "music" } else { "www" })
        }
        "soundcloud.com" | "www.soundcloud.com" | "m.soundcloud.com"
            if parts.len() >= 2 && parts[1] != "sets" =>
        {
            Ok(format!("https://soundcloud.com/{}", parts.join("/")))
        }
        "on.soundcloud.com" if !parts.is_empty() => {
            Ok(format!("https://on.soundcloud.com/{}", parts.join("/")))
        }
        _ => Err(NOT_A_LINK),
    }
}

/// Opens a link in the default browser, without a shell.
pub fn open_link(link: &str) -> Result<(), &'static str> {
    let link = clean_link(link)?;
    Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", &link])
        .spawn()
        .map(drop)
        .map_err(|_| "Could not open the browser.")
}

fn length(seconds: u32) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// How a match's length compares with the song's, and how much that matters.
fn difference(song: u32, found: u32) -> (String, i32) {
    if song == 0 || found == 0 {
        return ("length unknown".into(), 1);
    }
    let gap = song.abs_diff(found);
    if gap <= 2 {
        return ("same length".into(), 0);
    }
    let text = if found > song {
        format!("{} longer", length(gap))
    } else {
        format!("{} shorter", length(gap))
    };
    (text, if gap > 10 { 2 } else { 1 })
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Event {
    Status { text: String },
    Song { title: String, artists: String, seconds: u32 },
    Candidates { items: Vec<Candidate> },
    Error { text: String },
}

#[derive(Deserialize)]
struct Candidate {
    url: String,
    title: String,
    by: String,
    seconds: u32,
    official: bool,
}

fn row(found: Candidate, song: u32) -> Match {
    let (difference, off) = difference(song, found.seconds);
    Match {
        url: found.url.into(),
        title: found.title.into(),
        by: found.by.into(),
        length: if found.seconds == 0 { "?".into() } else { length(found.seconds).into() },
        difference: difference.into(),
        off,
        official: found.official,
    }
}

/// The one search that may be running.
#[derive(Default)]
pub struct Search {
    control: Mutex<Arc<Mutex<Control>>>,
    /// Counts searches, so a stopped one can no longer change the screen.
    latest: Arc<AtomicU64>,
}

impl Search {
    pub fn cancel(&self) {
        self.latest.fetch_add(1, Ordering::SeqCst);
        self.control.lock().unwrap().lock().unwrap().cancel();
    }

    pub fn start(&self, ui: &AppWindow, engine: PathBuf, song: String) {
        self.cancel();
        let control = Arc::<Mutex<Control>>::default();
        *self.control.lock().unwrap() = control.clone();
        ui.set_matches(ModelRc::default());
        ui.set_fix_failed(false);
        ui.set_fix_status("Searching for matches…".into());

        let (weak, latest) = (ui.as_weak(), self.latest.clone());
        let this = latest.load(Ordering::SeqCst);
        let post = move |change: Box<dyn FnOnce(AppWindow) + Send>| {
            let latest = latest.clone();
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if latest.load(Ordering::SeqCst) == this {
                    change(ui);
                }
            });
        };
        thread::spawn(move || {
            if let Err(why) = run(&engine, &song, &control, &post) {
                post(Box::new(move |ui| {
                    ui.set_fix_failed(true);
                    ui.set_fix_status(why.into());
                }));
            }
        });
    }
}

fn run(
    engine: &Path,
    song: &str,
    control: &Arc<Mutex<Control>>,
    post: &impl Fn(Box<dyn FnOnce(AppWindow) + Send>),
) -> Result<(), String> {
    let mut command = Command::new(engine);
    command
        .arg("--candidates")
        .arg(format!("--query={song}"))
        .env("PYTHONUTF8", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let mut child = {
        let mut control = control.lock().unwrap();
        if control.cancelled {
            return Ok(());
        }
        let child = command.spawn().map_err(|e| format!("Could not start the search: {e}"))?;
        control.pid = Some(child.id());
        child
    };

    let (done, waiting) = mpsc::channel::<()>();
    let watchdog = thread::spawn({
        let control = control.clone();
        move || {
            let late = waiting.recv_timeout(TIME_LIMIT) == Err(mpsc::RecvTimeoutError::Timeout);
            if late {
                control.lock().unwrap().cancel();
            }
            late
        }
    });

    let mut seconds = 0;
    let mut answer = None;
    let stdout = child.stdout.take().expect("stdout is piped");
    for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        let Some(json) = line.trim_end().strip_prefix("@@") else { continue };
        match serde_json::from_str(json) {
            Ok(Event::Status { text }) => post(Box::new(move |ui| ui.set_fix_status(text.into()))),
            Ok(Event::Song { title, artists, seconds: s }) => {
                seconds = s;
                post(Box::new(move |ui| {
                    ui.set_fix_title(title.into());
                    ui.set_fix_artists(artists.into());
                    ui.set_fix_length(length(s).into());
                }));
            }
            Ok(Event::Candidates { items }) => {
                let rows: Vec<Match> = items.into_iter().map(|c| row(c, seconds)).collect();
                post(Box::new(move |ui| {
                    if rows.is_empty() {
                        ui.set_fix_status("No matches found. Paste a link below.".into());
                    }
                    ui.set_matches(ModelRc::new(VecModel::from(rows)));
                }));
                answer = Some(Ok(()));
            }
            Ok(Event::Error { text }) => answer = Some(Err(text)),
            Err(_) => {}
        }
    }

    // The engine has closed its output; forget its id before it can be reused.
    control.lock().unwrap().pid = None;
    drop(done);
    let _ = child.wait();
    if watchdog.join().unwrap_or(false) {
        return answer.unwrap_or_else(|| Err("The search took too long. Press Back and try again.".into()));
    }
    answer.unwrap_or_else(|| Err("The search stopped unexpectedly.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_made_plain() {
        let video = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
        for link in [
            video,
            " http://youtu.be/dQw4w9WgXcQ?si=abc ",
            "HTTPS://m.youtube.com/watch?list=x&v=dQw4w9WgXcQ&t=3",
            "https://youtube.com/shorts/dQw4w9WgXcQ",
        ] {
            assert_eq!(clean_link(link).as_deref(), Ok(video), "{link}");
        }
        assert_eq!(
            clean_link("https://music.youtube.com/watch?v=dQw4w9WgXcQ&si=1").as_deref(),
            Ok("https://music.youtube.com/watch?v=dQw4w9WgXcQ")
        );
        assert_eq!(
            clean_link("https://soundcloud.com/kevin-9/sneaky?si=1#t=2").as_deref(),
            Ok("https://soundcloud.com/kevin-9/sneaky")
        );
        assert!(clean_link("https://on.soundcloud.com/AbC12").is_ok());
    }

    #[test]
    fn other_links_are_refused() {
        for link in [
            "",
            "sneaky snitch",
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "https://example.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com.example.com/watch?v=dQw4w9WgXcQ",
            "https://user@youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com:8080/watch?v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ|https://open.spotify.com/track/x",
            "https://youtu.be/dQw4w9WgXcQ \"&calc",
            "https://youtube.com/playlist?list=PL123",
            "https://youtube.com/watch?v=short",
            "https://soundcloud.com/someone",
            "https://soundcloud.com/someone/sets/mix",
        ] {
            assert!(clean_link(link).is_err(), "{link}");
        }
    }

    #[test]
    fn lengths_are_compared() {
        assert_eq!(length(75), "1:15");
        assert_eq!(length(3661), "1:01:01");
        assert_eq!(difference(100, 102), ("same length".into(), 0));
        assert_eq!(difference(100, 92), ("0:08 shorter".into(), 1));
        assert_eq!(difference(100, 200), ("1:40 longer".into(), 2));
        assert_eq!(difference(100, 0).1, 1);
    }
}
