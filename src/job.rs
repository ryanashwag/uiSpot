//! The download list and what the engine's events do to it. No UI or processes here.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;

/// One line of engine output, after the "@@" prefix.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Status { text: String },
    Songs { songs: Vec<SongInfo> },
    Cover { id: String, path: PathBuf },
    Progress { id: String, percent: i64, status: String },
    Result {
        id: String,
        ok: bool,
        #[serde(default)]
        skipped: bool,
        #[serde(default)]
        error: String,
        /// Where the song's file is, when `ok`.
        #[serde(default)]
        path: Option<PathBuf>,
        /// The technical reason for `error`, for Copy details.
        #[serde(default)]
        cause: String,
    },
    Done {},
    /// Nothing could be looked up for want of a connection.
    Offline {
        #[serde(default)]
        cause: String,
    },
    /// The disk filled up: the songs not saved have been told so.
    Full {
        #[serde(default)]
        cause: String,
    },
    /// The save folder went away during the download.
    Unreachable {
        #[serde(default)]
        cause: String,
    },
    /// A short link turned out to be an artist, which is only downloaded once
    /// the user has said yes. `query` is what was asked for, `url` the artist.
    Artist { query: String, url: String },
    /// Songs that playlists and albums list but that cannot be downloaded.
    LeftOut { lists: Vec<LeftOut> },
    Error {
        text: String,
        #[serde(default)]
        cause: String,
    },
}

#[derive(Deserialize)]
pub struct SongInfo {
    pub id: String,
    pub title: String,
    pub artists: String,
    /// The link of the imported list it is from, if any.
    #[serde(default)]
    pub list: String,
}

/// How many songs of one list were left out, by why. See engine/left_out.py.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct LeftOut {
    pub name: String,
    /// Files from the computer of whoever made the list.
    pub files: usize,
    pub podcasts: usize,
    /// No longer on Spotify.
    pub gone: usize,
    /// Nobody knows why.
    pub other: usize,
    /// Albums of an artist that could not be looked up.
    pub albums: usize,
}

impl LeftOut {
    /// The line in the message bar, or None if nothing was left out.
    pub fn message(&self) -> Option<String> {
        let total = self.files + self.podcasts + self.gone + self.other;
        let albums = match self.albums {
            0 => None,
            1 => Some("1 album couldn't be looked up.".to_string()),
            n => Some(format!("{n} albums couldn't be looked up.")),
        };
        if total == 0 {
            return albums.map(|albums| format!("{}: {albums}", self.name));
        }
        let one = total == 1;
        let songs = if one { "1 song was".into() } else { format!("{total} songs were") };
        let mut message = format!("{}: {songs} left out.", self.name);
        let kinds: Vec<&str> = [
            (self.files, "a file from a computer", "files from a computer"),
            (self.podcasts, "a podcast", "podcasts"),
            (self.gone, "no longer on Spotify", "no longer on Spotify"),
        ]
        .into_iter()
        .filter(|&(count, ..)| count > 0)
        .map(|(_, single, many)| if one { single } else { many })
        .collect();
        // Reasons only if they cover every song that is missing.
        if self.other == 0 {
            if let Some((last, others)) = kinds.split_last() {
                let listed = if others.is_empty() {
                    (*last).to_string()
                } else {
                    format!("{} or {last}", others.join(", "))
                };
                let it = if one { "It is" } else { "They are" };
                message.push_str(&format!(" {it} {listed}."));
            }
        }
        if let Some(albums) = albums {
            message = format!("{message} {albums}");
        }
        Some(message)
    }
}

pub fn parse_line(line: &str) -> Option<Event> {
    serde_json::from_str(line.trim_end().strip_prefix("@@")?).ok()
}

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Waiting,
    Active { percent: u8, status: String },
    Saved,
    Skipped,
    Failed(String),
    Cancelled,
}

impl State {
    pub fn unfinished(&self) -> bool {
        matches!(self, State::Waiting | State::Active { .. })
    }

    pub fn retryable(&self) -> bool {
        matches!(self, State::Failed(_) | State::Cancelled)
    }
}

#[derive(Clone)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub artists: String,
    pub state: State,
    /// The file this song was last saved as.
    pub file: Option<PathBuf>,
    /// The save folder chosen when `file` was written.
    pub saved_in: PathBuf,
    /// The audio link the user picked, so a retry uses it again.
    pub source: Option<String>,
    /// The format this song was asked for in, so a retry uses it again.
    pub format: String,
    /// From a playlist sync: never replace files, on the first run or a retry.
    pub add_only: bool,
    /// Asked for with a yes to every song of an artist, so a retry has it too.
    pub agreed: bool,
    /// The imported list it is from, or empty. The engine takes its details from
    /// there again, so that a retry or Fix gives the same file.
    pub list: String,
    /// The technical reason it failed, for Copy details. Shared, as songs that
    /// failed together have the same one.
    pub cause: Arc<str>,
    /// The settings it was last downloaded with.
    pub ran: Ran,
}

/// The settings a download was started with that its format does not say.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Ran {
    pub quality: String,
    pub name: String,
}

impl Song {
    /// What the engine is asked for to get this song again.
    fn query(&self) -> String {
        let audio = self.source.iter();
        let from = Some(&self.list).filter(|list| !list.is_empty());
        let parts: Vec<&str> =
            from.into_iter().chain(audio).chain([&self.id]).map(String::as_str).collect();
        parts.join("|")
    }

    /// The name to show. A failed lookup only knows the link, which is long.
    pub fn label(&self) -> String {
        let name = if self.title.is_empty() { &self.id } else { &self.title };
        if name.starts_with(crate::import::PREFIX) {
            return "Imported playlist".into();
        }
        let Some(path) = name.strip_prefix("https://open.spotify.com/") else {
            return name.clone();
        };
        let mut parts = path.split(['?', '#']).next().unwrap_or_default().rsplit('/');
        match (parts.next(), parts.next()) {
            (Some(id), Some(kind)) => format!("Unknown {kind} ({id})"),
            _ => name.clone(),
        }
    }

    /// True if this is a finished Spotify track, whose audio can be changed.
    pub fn fixable(&self) -> bool {
        !self.state.unfinished()
            && !self.artists.is_empty()
            && self.id.starts_with("https://open.spotify.com/")
            && self.id.contains("/track/")
    }
}

/// One engine run.
#[derive(PartialEq, Debug)]
pub struct Batch {
    pub queries: Vec<String>,
    /// Arguments for this run only.
    pub extra: Vec<String>,
    pub format: String,
    pub add_only: bool,
    /// The user said yes to every song of an artist among the queries. Without
    /// this the engine looks no artist up.
    pub agreed: bool,
}

impl Batch {
    pub fn new(queries: Vec<String>, format: &str, add_only: bool) -> Self {
        Batch { queries, extra: Vec::new(), format: format.into(), add_only, agreed: false }
    }
}

/// What stops a download, and whatever waits behind it, until the user has seen
/// to it: everything else would only fail the same way.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stop {
    /// Nothing could even be looked up: there is no internet.
    Offline,
    /// The disk is full.
    Full,
    /// The save folder is on a drive or share that is not there.
    Unreachable,
    /// Windows does not allow writing in the save folder.
    Denied,
}

const UNREACHABLE: &str = "Your music folder can't be reached. Is the drive plugged in?";
const DENIED: &str =
    "Windows doesn't let uiSpot save in this folder. Choose another one in Settings.";

impl Stop {
    /// Said about a song or a download. Also in engine/engine.py.
    pub fn song(self) -> &'static str {
        match self {
            Stop::Offline => OFFLINE,
            Stop::Full => "The disk is full. Make some room, then press Retry.",
            Stop::Unreachable => UNREACHABLE,
            Stop::Denied => DENIED,
        }
    }

    /// Said when the queue waits because of it.
    pub fn queue(self) -> &'static str {
        match self {
            Stop::Offline => {
                "Could not reach Spotify, so the queue is paused. Check your internet \
                 connection, then press Start."
            }
            Stop::Full => {
                "The disk is full, so the queue is paused. Make some room, then press Start."
            }
            Stop::Unreachable => UNREACHABLE,
            Stop::Denied => DENIED,
        }
    }

    /// The text of the notification about the paused queue.
    pub fn notice(self) -> &'static str {
        match self {
            Stop::Offline => {
                "Could not reach Spotify. Check your internet connection, then press Start."
            }
            Stop::Full => "The disk is full. Make some room, then press Start.",
            Stop::Unreachable => UNREACHABLE,
            Stop::Denied => DENIED,
        }
    }
}

/// How the engine run ended.
pub enum Outcome {
    Completed,
    Cancelled,
    /// What to say, and the technical reason.
    Failed(String, Arc<str>),
    /// Something the user has to see to first, and the technical reason.
    Stopped(Stop, Arc<str>),
}

#[derive(Default, PartialEq, Debug)]
pub struct Counts {
    pub total: usize,
    pub saved: usize,
    pub skipped: usize,
    pub failed: usize,
    pub cancelled: usize,
}

impl Counts {
    pub fn finished(&self) -> usize {
        self.saved + self.skipped + self.failed + self.cancelled
    }

    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        for (n, what) in [
            (self.saved, "saved"),
            (self.skipped, "already downloaded"),
            (self.failed, "failed"),
            (self.cancelled, "cancelled"),
        ] {
            if n > 0 {
                parts.push(format!("{n} {what}"));
            }
        }
        if parts.is_empty() {
            return "0 saved".into();
        }
        parts.join(", ")
    }
}

#[derive(Default)]
pub struct Job {
    pub songs: Vec<Song>,
    /// The save folder of the current run.
    pub folder: PathBuf,
    index: HashMap<String, usize>,
    /// The songs the current run is responsible for.
    run: Vec<usize>,
    /// The run is about songs that came from a playlist sync.
    synced: bool,
    /// The settings chosen for the current run. `ran_for` says how they apply.
    pub ran: Ran,
    /// The songs worked on since the app last became busy.
    touched: HashSet<String>,
    /// Downloads since then that failed before any song was listed.
    unlisted: usize,
}

impl Job {
    pub fn position(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }

    /// The settings a song asked for in `format` runs with: the original is not
    /// converted, whatever the quality setting says.
    pub fn ran_for(&self, format: &str) -> Ran {
        let mut ran = self.ran.clone();
        if format == crate::ORIGINAL {
            ran.quality = "auto".into();
        }
        ran
    }

    /// Starts on something new: the songs listed stay, the counting begins again.
    pub fn begin(&mut self) {
        self.run.clear();
        self.synced = false;
    }

    /// True if this run listed songs that came from a playlist sync, even if
    /// they were now asked for in another way.
    pub fn synced(&self) -> bool {
        self.synced
    }

    /// Resets the failed or cancelled songs among `ids` for another run and
    /// returns (row, id) of each.
    pub fn start_retry(&mut self, ids: &[String]) -> Vec<(usize, String)> {
        self.begin();
        let mut picked = Vec::new();
        for id in ids {
            let Some(i) = self.position(id) else { continue };
            let song = &mut self.songs[i];
            if !song.state.retryable() {
                continue;
            }
            song.state = State::Waiting;
            song.cause = Arc::default();
            self.synced |= song.add_only;
            self.run.push(i);
            picked.push((i, id.clone()));
        }
        picked
    }

    /// Resets one finished song to be downloaded again from `link`.
    pub fn start_fix(&mut self, id: &str, link: String, format: &str) -> Option<usize> {
        let i = self.position(id)?;
        let song = &mut self.songs[i];
        if !song.fixable() {
            return None;
        }
        song.source = Some(link);
        song.format = format.into();
        song.state = State::Waiting;
        song.cause = Arc::default();
        self.synced = song.add_only;
        self.run = vec![i];
        Some(i)
    }

    /// The engine runs for these rows: songs with a picked link go one at a
    /// time, the rest together with those asked for the same way. Links that
    /// could not be looked up go last: they may list a song again that is also
    /// waiting here in another format. `folder` is the save folder they will run
    /// with.
    pub fn plan(&self, rows: &[usize], folder: &Path) -> Vec<Batch> {
        // Songs asked for in the same way: format, add only, agreed.
        type Group<'a> = ((&'a str, bool, bool), Vec<String>);
        let mut plain: Vec<Group> = Vec::new();
        let mut lookups = plain.clone();
        let mut fixes = Vec::new();
        for song in rows.iter().map(|&i| &self.songs[i]) {
            if song.source.is_none() {
                let how = (song.format.as_str(), song.add_only, song.agreed);
                let groups = if song.artists.is_empty() { &mut lookups } else { &mut plain };
                match groups.iter_mut().find(|g| g.0 == how) {
                    Some(group) => group.1.push(song.query()),
                    None => groups.push((how, vec![song.query()])),
                }
                continue;
            }
            let mut extra = vec!["--fix".to_string()];
            // A file saved to another folder stays where it is.
            if let Some(file) = song.file.as_ref().filter(|_| song.saved_in == folder) {
                extra.push(format!("--replace={}", file.display()));
            }
            fixes.push(Batch { extra, ..Batch::new(vec![song.query()], &song.format, song.add_only) });
        }
        let split = |groups: Vec<Group>| -> Vec<Batch> {
            let split = |((format, add_only, agreed), ids)| {
                let queries = batches(ids, 30_000).into_iter();
                queries.map(move |queries| Batch { agreed, ..Batch::new(queries, format, add_only) })
            };
            groups.into_iter().flat_map(split).collect()
        };
        let mut out = split(plain);
        out.append(&mut fixes);
        out.append(&mut split(lookups));
        out
    }

    pub fn retryable_ids(&self) -> Vec<String> {
        self.songs
            .iter()
            .filter(|s| s.state.retryable())
            .map(|s| s.id.clone())
            .collect()
    }

    /// Removes the rows of lookups that failed before and have worked now: the
    /// engine lists their songs under their own links instead. `queries` is what
    /// the engine was asked for. Returns the rows removed, last first.
    pub fn remove_resolved(&mut self, queries: &[String], listed: &[SongInfo]) -> Vec<usize> {
        let listed: HashSet<&str> = listed.iter().map(|s| s.id.as_str()).collect();
        let mut gone: Vec<usize> = queries
            .iter()
            .filter(|query| !listed.contains(query.as_str()))
            .filter_map(|query| self.position(query))
            // Only a failed lookup has no artists.
            .filter(|&i| self.songs[i].artists.is_empty())
            .collect();
        if gone.is_empty() {
            return gone;
        }
        gone.sort_unstable_by(|a, b| b.cmp(a));
        for &i in &gone {
            self.songs.remove(i);
            self.run.retain(|&row| row != i);
            self.run.iter_mut().filter(|row| **row > i).for_each(|row| *row -= 1);
        }
        self.index = self.songs.iter().enumerate().map(|(i, s)| (s.id.clone(), i)).collect();
        gone
    }

    /// Adds the engine's song list for `batch`, updating rows already shown.
    /// Returns the rows touched.
    pub fn add_songs(&mut self, infos: Vec<SongInfo>, batch: &Batch) -> Vec<usize> {
        let mut rows = Vec::with_capacity(infos.len());
        for info in infos {
            let i = match self.position(&info.id) {
                Some(i) => {
                    // Listed before, by a retried playlist or an earlier
                    // download: the engine reports on it again.
                    let song = &mut self.songs[i];
                    self.synced |= song.add_only;
                    let joins = !self.run.contains(&i);
                    if joins {
                        self.run.push(i);
                        song.source = None;
                    }
                    // Asked for anew, or in another format: the file saved
                    // before is not this request's. A retry would otherwise
                    // replace, and so delete, that file.
                    if joins || song.format != batch.format {
                        song.state = State::Waiting;
                        song.cause = Arc::default();
                        song.file = None;
                        song.saved_in = PathBuf::new();
                    }
                    i
                }
                None => {
                    let i = self.songs.len();
                    self.index.insert(info.id.clone(), i);
                    self.run.push(i);
                    self.songs.push(Song {
                        id: info.id.clone(),
                        title: String::new(),
                        artists: String::new(),
                        state: State::Waiting,
                        file: None,
                        saved_in: PathBuf::new(),
                        source: None,
                        format: String::new(),
                        add_only: false,
                        agreed: false,
                        list: String::new(),
                        cause: Arc::default(),
                        ran: Ran::default(),
                    });
                    i
                }
            };
            let ran = self.ran_for(&batch.format);
            let song = &mut self.songs[i];
            song.format = batch.format.clone();
            song.add_only = batch.add_only;
            song.agreed = batch.agreed;
            song.ran = ran;
            // A failed lookup only knows the link; keep the names already shown.
            if song.title.is_empty() || info.title != info.id {
                song.title = info.title;
                song.artists = info.artists;
                song.list = info.list;
            }
            rows.push(i);
        }
        rows
    }

    /// Returns the row if something visible changed.
    pub fn progress(&mut self, id: &str, percent: i64, status: String) -> Option<usize> {
        let i = self.position(id)?;
        let song = &mut self.songs[i];
        let new = State::Active { percent: percent.clamp(0, 100) as u8, status };
        if !song.state.unfinished() || song.state == new {
            return None;
        }
        song.state = new;
        Some(i)
    }

    pub fn result(
        &mut self,
        id: &str,
        ok: bool,
        skipped: bool,
        error: String,
        path: Option<PathBuf>,
    ) -> Option<usize> {
        let i = self.position(id)?;
        if let Some(path) = path.filter(|p| ok && !p.as_os_str().is_empty()) {
            self.songs[i].file = Some(path);
            self.songs[i].saved_in = self.folder.clone();
        }
        self.songs[i].state = match (ok, skipped) {
            (true, false) => State::Saved,
            (true, true) => State::Skipped,
            (false, _) if error.is_empty() => State::Failed("Unknown error".into()),
            (false, _) => State::Failed(error),
        };
        self.songs[i].cause = Arc::default();
        Some(i)
    }

    /// Ends the run: marks what is unfinished and returns the rows changed.
    pub fn finish(&mut self, outcome: &Outcome) -> Vec<usize> {
        // A download that failed before it could say what it was about.
        if self.run.is_empty() && matches!(outcome, Outcome::Failed(..) | Outcome::Stopped(..)) {
            self.unlisted += 1;
        }
        let mut rows = Vec::new();
        for &i in &self.run {
            let song = &mut self.songs[i];
            self.touched.insert(song.id.clone());
            if !song.state.unfinished() {
                continue;
            }
            song.state = match outcome {
                Outcome::Completed => State::Failed("The engine reported no result".into()),
                Outcome::Cancelled => State::Cancelled,
                Outcome::Failed(why, _) => State::Failed(why.clone()),
                Outcome::Stopped(stop, _) => State::Failed(stop.song().into()),
            };
            let format = song.format.clone();
            song.cause = match outcome {
                Outcome::Failed(_, cause) | Outcome::Stopped(_, cause) => cause.clone(),
                _ => Arc::default(),
            };
            let ran = self.ran_for(&format);
            self.songs[i].ran = ran;
            rows.push(i);
        }
        rows
    }

    /// The songs of the current run.
    pub fn counts(&self) -> Counts {
        count(self.run.iter().map(|&i| &self.songs[i]))
    }

    /// How the songs worked on since the app last became busy have ended, each
    /// counted once, and how many downloads listed none. Counting starts over.
    pub fn take_tally(&mut self) -> (Counts, usize) {
        let touched = std::mem::take(&mut self.touched);
        let counts = count(self.songs.iter().filter(|song| touched.contains(&song.id)));
        (counts, std::mem::take(&mut self.unlisted))
    }

    /// Every song on the screen.
    pub fn all_counts(&self) -> Counts {
        count(self.songs.iter())
    }

    /// 0..=1 across the current run.
    pub fn overall(&self) -> f32 {
        if self.run.is_empty() {
            return 0.0;
        }
        let sum: u32 = self
            .run
            .iter()
            .map(|&i| match self.songs[i].state {
                State::Waiting => 0,
                State::Active { percent, .. } => percent.into(),
                _ => 100,
            })
            .sum();
        sum as f32 / (self.run.len() as f32 * 100.0)
    }
}

fn count<'a>(songs: impl Iterator<Item = &'a Song>) -> Counts {
    let mut c = Counts::default();
    for song in songs {
        c.total += 1;
        match song.state {
            State::Saved => c.saved += 1,
            State::Skipped => c.skipped += 1,
            State::Failed(_) => c.failed += 1,
            State::Cancelled => c.cancelled += 1,
            State::Waiting | State::Active { .. } => {}
        }
    }
    c
}

pub const OFFLINE: &str = "Could not reach Spotify. Check your internet connection.";

/// Splits retry queries so no engine command line exceeds Windows' 32k limit.
pub fn batches(queries: Vec<String>, max_chars: usize) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut used = 0;
    for query in queries {
        // "--query=", quotes and a space.
        let cost = query.encode_utf16().count() + 11;
        if out.is_empty() || used + cost > max_chars {
            out.push(Vec::new());
            used = 0;
        }
        used += cost;
        out.last_mut().expect("pushed above").push(query);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: &str) -> SongInfo {
        SongInfo {
            id: id.into(),
            title: id.to_uppercase(),
            artists: "x".into(),
            list: String::new(),
        }
    }

    fn batch() -> Batch {
        Batch::new(Vec::new(), "mp3", false)
    }

    fn job() -> Job {
        let mut job = Job::default();
        job.add_songs(vec![info("a"), info("b"), info("c")], &batch());
        job
    }

    #[test]
    fn parses_protocol_lines() {
        assert!(parse_line("noise").is_none());
        assert!(parse_line("@@{\"type\":\"nope\"}").is_none());
        assert!(matches!(
            parse_line("@@{\"type\":\"done\",\"ok\":1,\"failed\":0}\r"),
            Some(Event::Done {})
        ));
        let line = r#"@@{"type":"result","id":"u","ok":false,"error":"e","cause":"c"}"#;
        assert!(matches!(parse_line(line), Some(Event::Result { cause, .. }) if cause == "c"));
        assert!(matches!(parse_line(r#"@@{"type":"offline"}"#), Some(Event::Offline { .. })));
        assert!(matches!(parse_line(r#"@@{"type":"full"}"#), Some(Event::Full { .. })));
        let line = r#"@@{"type":"artist","query":"q","url":"u"}"#;
        assert!(matches!(parse_line(line), Some(Event::Artist { query, url }) if query == "q" && url == "u"));
        assert!(matches!(parse_line(r#"@@{"type":"unreachable"}"#), Some(Event::Unreachable { .. })));
        let line = r#"@@{"type":"leftout","lists":[{"name":"N","files":1,"gone":2}]}"#;
        assert!(matches!(parse_line(line), Some(Event::LeftOut { lists })
            if (lists[0].files, lists[0].gone, lists[0].podcasts) == (1, 2, 0)));
        let line = r#"@@{"type":"songs","songs":[{"id":"u","title":"t","artists":"a"}]}"#;
        assert!(matches!(parse_line(line), Some(Event::Songs { songs }) if songs[0].title == "t"));
    }

    #[test]
    fn cancel_marks_only_unfinished_songs() {
        let mut job = job();
        job.result("a", true, false, String::new(), None);
        let rows = job.finish(&Outcome::Cancelled);
        assert_eq!(rows, [1, 2]);
        assert_eq!(job.songs[0].state, State::Saved);
        assert_eq!(job.songs[2].state, State::Cancelled);
    }

    #[test]
    fn retry_reruns_only_failed_and_cancelled() {
        let mut job = job();
        job.result("a", true, false, String::new(), None);
        job.result("b", false, false, "boom".into(), None);
        job.finish(&Outcome::Cancelled);
        assert_eq!(job.retryable_ids(), ["b", "c"]);

        let picked = job.start_retry(&["a".into(), "b".into()]);
        assert_eq!(picked, [(1, "b".to_string())]);
        assert_eq!(job.counts().total, 1);
        job.finish(&Outcome::Cancelled);

        job.start_retry(&["b".into()]);
        job.add_songs(vec![info("b")], &batch());
        assert_eq!(job.songs.len(), 3);
        assert_eq!(job.counts().total, 1);
    }

    #[test]
    fn overall_progress_and_counts() {
        let mut job = job();
        assert_eq!(job.overall(), 0.0);
        assert_eq!(job.progress("a", 50, "Downloading".into()), Some(0));
        assert_eq!(job.progress("a", 50, "Downloading".into()), None);
        job.result("c", true, true, String::new(), None);
        assert!((job.overall() - 0.5).abs() < 1e-6);
        // Late progress does not revive a finished song.
        assert_eq!(job.progress("c", 10, "x".into()), None);
        job.result("a", true, false, String::new(), None);
        job.result("b", false, false, "no match".into(), None);
        assert_eq!(job.counts().summary(), "1 saved, 1 already downloaded, 1 failed");
    }

    #[test]
    fn retry_queries_are_batched() {
        let queries: Vec<String> = (0..10).map(|i| format!("q{i}")).collect();
        let out = batches(queries.clone(), 40);
        assert!(out.iter().all(|b| b.len() == 3 || b.len() == 1));
        assert_eq!(out.concat(), queries);
        assert!(batches(Vec::new(), 40).is_empty());
    }

    #[test]
    fn fix_reruns_one_song_with_its_link_and_file() {
        let id = "https://open.spotify.com/track/abc";
        let mut job = Job::default();
        job.add_songs(vec![info(id), info("b")], &batch());
        job.folder = "C:/m".into();
        let folder = Path::new("C:/m");
        assert_eq!(job.start_fix(id, "L".into(), "mp3"), None, "still waiting");
        job.result(id, true, false, String::new(), Some("C:/m/a.mp3".into()));
        job.result("b", false, false, "no".into(), None);

        assert_eq!(job.start_fix(id, "L".into(), "mp3"), Some(0));
        assert_eq!(job.counts().total, 1);
        let fix = Batch {
            extra: vec!["--fix".into(), "--replace=C:/m/a.mp3".into()],
            ..Batch::new(vec![format!("L|{id}")], "mp3", false)
        };
        assert_eq!(job.plan(&[0], folder), [fix]);
        // After changing the save folder, the old file is not the one to replace.
        assert_eq!(job.plan(&[0], Path::new("D:/new"))[0].extra, ["--fix"]);

        // A failed attempt keeps the file, and a retry uses the same link.
        job.result(id, false, false, "refused".into(), Some(PathBuf::new()));
        assert!(job.songs[0].file.is_some());
        job.start_retry(&[id.into(), "b".into()]);
        let plan = job.plan(&[0, 1], folder);
        assert_eq!(plan[0], Batch::new(vec!["b".into()], "mp3", false));
        assert_eq!(plan[1].queries, [format!("L|{id}")]);
    }

    #[test]
    fn an_imported_song_is_asked_for_by_its_list_again() {
        let (id, list) = ("https://open.spotify.com/track/abc", "uispot:import:0123456789abcdef");
        let mut job = Job::default();
        let line = format!(
            r#"@@{{"type":"songs","songs":[{{"id":"{id}","title":"T","artists":"A","list":"{list}"}}]}}"#
        );
        let Some(Event::Songs { songs }) = parse_line(&line) else { panic!() };
        job.add_songs(songs, &batch());
        job.result(id, false, false, "no".into(), None);
        job.start_retry(&[id.into()]);
        let folder = Path::new("C:/m");
        assert_eq!(job.plan(&[0], folder)[0].queries, [format!("{list}|{id}")]);
        job.result(id, true, false, String::new(), Some("C:/m/a.mp3".into()));
        job.start_fix(id, "L".into(), "mp3");
        assert_eq!(job.plan(&[0], folder)[0].queries, [format!("{list}|L|{id}")]);
        // Listed anew by something else: no longer that list's.
        job.begin();
        job.add_songs(vec![info(id)], &batch());
        assert_eq!(job.plan(&[0], folder)[0].queries, [id]);
    }

    #[test]
    fn a_later_download_keeps_the_list_and_counts_only_itself() {
        let mut job = job();
        job.result("a", true, false, String::new(), Some("C:/m/a.mp3".into()));
        job.result("b", false, false, "no".into(), None);
        job.result("c", true, false, String::new(), None);

        // The next in the queue lists a song that is saved already, and a new one.
        job.begin();
        let sync = Batch::new(Vec::new(), "flac", true);
        assert_eq!(job.add_songs(vec![info("a"), info("d")], &sync), [0, 3]);
        assert_eq!(job.songs.len(), 4);
        assert_eq!(job.songs[0].state, State::Waiting);
        // Asked for anew, so the old file is not this request's.
        assert!(job.songs[0].file.is_none());
        assert_eq!((job.counts().total, job.counts().finished()), (2, 0));
        job.result("a", true, true, String::new(), None);
        assert_eq!(job.finish(&Outcome::Cancelled), [3]);
        assert_eq!(job.retryable_ids(), ["b", "d"]);
        // The last line is about everything on the screen.
        assert_eq!(
            job.all_counts().summary(),
            "1 saved, 1 already downloaded, 1 failed, 1 cancelled"
        );

        // Each song is retried in its own format, and stays add-only if it was.
        job.start_retry(&job.retryable_ids());
        let plan = job.plan(&[1, 3], Path::new("C:/m"));
        assert_eq!(
            plan,
            [
                Batch::new(vec!["b".into()], "mp3", false),
                Batch::new(vec!["d".into()], "flac", true),
            ]
        );
    }

    #[test]
    fn a_new_item_takes_nothing_over_from_an_earlier_fix() {
        let id = "https://open.spotify.com/track/abc";
        let mut job = Job::default();
        job.begin();
        job.add_songs(vec![info(id)], &batch());
        job.result(id, true, false, String::new(), Some("C:/m/a.mp3".into()));
        job.start_fix(id, "L".into(), "mp3");
        job.result(id, true, false, String::new(), Some("C:/m/a.mp3".into()));

        // Queued again as flac, and that fails.
        job.begin();
        job.add_songs(vec![info(id)], &Batch::new(Vec::new(), "flac", false));
        job.result(id, false, false, "no".into(), None);
        assert!(job.songs[0].source.is_none() && job.songs[0].file.is_none());

        // The retry is a plain download: the mp3 is not replaced.
        job.start_retry(&[id.into()]);
        assert_eq!(job.plan(&[0], Path::new("C:/m")), [Batch::new(vec![id.into()], "flac", false)]);

        // Within one item a retry keeps the picked audio.
        job.result(id, true, false, String::new(), Some("C:/m/a.flac".into()));
        job.start_fix(id, "M".into(), "flac");
        job.result(id, false, false, "no".into(), None);
        job.start_retry(&[id.into()]);
        job.add_songs(vec![info(id)], &Batch::new(Vec::new(), "flac", false));
        assert_eq!(job.songs[0].source.as_deref(), Some("M"));
        assert!(job.songs[0].file.is_some());
    }

    #[test]
    fn a_lookup_that_works_on_retry_replaces_its_row() {
        let failed = |id: &str| SongInfo {
            id: id.into(),
            title: id.into(),
            artists: String::new(),
            list: String::new(),
        };
        let mut job = Job::default();
        job.add_songs(vec![info("a"), failed("list"), info("b")], &batch());
        job.result("a", true, false, String::new(), None);
        job.result("list", false, false, "no".into(), None);
        job.result("b", false, false, "no".into(), None);

        // Still failing: the row stays.
        job.start_retry(&["list".into()]);
        assert!(job.remove_resolved(&["list".into()], &[failed("list")]).is_empty());
        job.result("list", false, false, "no".into(), None);

        // Working: its songs take its place, including one already shown.
        job.start_retry(&["list".into()]);
        let listed = vec![info("b"), info("c")];
        assert_eq!(job.remove_resolved(&["list".into()], &listed), [1]);
        assert_eq!(job.add_songs(listed, &batch()), [1, 2]);
        assert_eq!(job.position("c"), Some(2));
        assert_eq!(job.songs[1].state, State::Waiting);
        assert_eq!(job.counts().total, 2);
        assert!(job.retryable_ids().is_empty());
    }

    #[test]
    fn a_retried_playlist_does_not_take_over_other_requests() {
        let id = "https://open.spotify.com/track/abc";
        let failed = || SongInfo { id: "list".into(), title: "list".into(), artists: String::new(), list: String::new() };
        let sync = Batch::new(Vec::new(), "mp3", true);
        let mut job = Job::default();
        job.add_songs(vec![info(id)], &batch());
        job.result(id, true, false, String::new(), Some("C:/m/a.mp3".into()));
        job.start_fix(id, "L".into(), "mp3");
        assert!(!job.synced());
        job.result(id, true, false, String::new(), Some("C:/m/a.mp3".into()));

        // A sync fails, then works on a retry and lists the fixed song.
        job.begin();
        job.add_songs(vec![failed()], &sync);
        job.result("list", false, false, "no".into(), None);
        job.start_retry(&["list".into()]);
        assert!(job.synced());
        job.remove_resolved(&["list".into()], &[info(id)]);
        job.add_songs(vec![info(id)], &sync);
        job.finish(&Outcome::Cancelled);
        // Its next retry is a plain one: the fixed file is left alone.
        job.start_retry(&[id.into()]);
        assert_eq!(job.plan(&[0], Path::new("C:/m")), [Batch::new(vec![id.into()], "mp3", true)]);

        // Asked for as flac by itself and as mp3 by a list: one after the other,
        // and stopping in between leaves the list to be retried.
        let mut job = Job::default();
        job.add_songs(vec![failed()], &batch());
        job.add_songs(vec![info(id)], &Batch::new(Vec::new(), "flac", false));
        job.finish(&Outcome::Cancelled);
        job.start_retry(&job.retryable_ids());
        let plan = job.plan(&[0, 1], Path::new("C:/m"));
        assert_eq!((plan[0].format.as_str(), plan[1].format.as_str()), ("flac", "mp3"));
        job.add_songs(vec![info(id)], &plan[0]);
        job.result(id, true, false, String::new(), Some("C:/m/a.flac".into()));
        job.remove_resolved(&plan[1].queries, &[info(id)]);
        job.add_songs(vec![info(id)], &plan[1]);
        assert_eq!((&job.songs[0].state, &job.songs[0].file), (&State::Waiting, &None));
    }

    #[test]
    fn counted_once_over_all_downloads_since_idle() {
        let mut job = job();
        job.result("a", true, false, String::new(), None);
        job.result("b", false, false, "no".into(), None);
        job.finish(&Outcome::Cancelled);
        // The next in the queue lists "a" again, and one more.
        job.begin();
        job.add_songs(vec![info("a"), info("d")], &batch());
        job.result("a", true, true, String::new(), None);
        job.result("d", true, false, String::new(), None);
        job.finish(&Outcome::Completed);
        let (counts, unlisted) = job.take_tally();
        assert_eq!(counts, Counts { total: 4, saved: 1, skipped: 1, failed: 1, cancelled: 1 });
        assert_eq!(unlisted, 0);

        // Busy anew: only what is worked on from here.
        job.start_retry(&["b".into()]);
        job.result("b", true, false, String::new(), None);
        job.finish(&Outcome::Completed);
        assert_eq!(job.take_tally(), (Counts { total: 1, saved: 1, ..Default::default() }, 0));

        // A link that could not even be listed.
        job.begin();
        job.finish(&Outcome::Failed("no".into(), "".into()));
        assert_eq!(job.take_tally(), (Counts::default(), 1));
    }

    #[test]
    fn two_songs_keep_their_own_cause_and_settings() {
        let ran = Ran { quality: "96k".into(), name: "title".into() };
        let mut job = Job { ran, ..Default::default() };
        job.add_songs(vec![info("a"), info("b")], &batch());
        for (id, cause) in [("b", "second"), ("a", "first")] {
            let i = job.result(id, false, false, "no".into(), None).unwrap();
            job.songs[i].cause = cause.into();
        }
        // Another download, with other settings.
        job.ran = Ran { quality: "128k".into(), name: "artist-title".into() };
        job.begin();
        job.add_songs(vec![info("c")], &batch());
        let older = crate::report::Failure::of(&job.songs[0]).unwrap();
        assert_eq!((older.message.as_str(), &*older.cause), ("A: no", "first"));
        assert_eq!((older.ran.quality.as_str(), older.ran.name.as_str()), ("96k", "title"));
    }

    #[test]
    fn each_batch_has_its_own_settings() {
        let ran = Ran { quality: "128k".into(), name: "title".into() };
        let mut job = Job { ran, ..Default::default() };
        job.add_songs(vec![info("a")], &Batch::new(Vec::new(), "original", false));
        job.add_songs(vec![info("b")], &Batch::new(Vec::new(), "mp3", false));
        let quality = |job: &Job| [0, 1].map(|i| job.songs[i].ran.quality.clone());
        assert_eq!(quality(&job), ["auto", "128k"]);
        // Also for songs a failing engine never reported on.
        job.finish(&Outcome::Failed("engine".into(), "trace".into()));
        assert_eq!(quality(&job), ["auto", "128k"]);
        assert_eq!(job.ran_for("original").quality, "auto");
        assert_eq!(job.ran_for("flac").quality, "128k");
        // They share the one trace.
        assert!(Arc::ptr_eq(&job.songs[0].cause, &job.songs[1].cause));
    }

    #[test]
    fn a_cause_stays_with_its_song_until_it_is_tried_again() {
        let mut job = job();
        job.result("a", false, false, "no".into(), None);
        job.songs[0].cause = "why".into();
        job.finish(&Outcome::Failed("engine".into(), "trace".into()));
        assert_eq!(&*job.songs[0].cause, "why");
        assert_eq!(&*job.songs[1].cause, "trace");
        job.start_retry(&["a".into()]);
        assert!(job.songs[0].cause.is_empty());
    }

    #[test]
    fn left_out_songs_are_told_by_kind() {
        let said = |files, podcasts, gone, other| {
            let name = "Road trip".into();
            LeftOut { name, files, podcasts, gone, other, albums: 0 }.message()
        };
        let albums = |albums, files| {
            LeftOut { name: "Daft Punk".into(), albums, files, ..Default::default() }.message()
        };
        assert_eq!(albums(2, 0).unwrap(), "Daft Punk: 2 albums couldn't be looked up.");
        assert_eq!(
            albums(1, 1).unwrap(),
            "Daft Punk: 1 song was left out. It is a file from a computer. 1 album couldn't be \
             looked up."
        );
        assert_eq!(said(0, 0, 0, 0), None);
        assert_eq!(
            said(1, 1, 1, 0).unwrap(),
            "Road trip: 3 songs were left out. They are files from a computer, podcasts or no \
             longer on Spotify."
        );
        assert_eq!(
            said(1, 0, 0, 0).unwrap(),
            "Road trip: 1 song was left out. It is a file from a computer."
        );
        assert_eq!(said(0, 1, 0, 0).unwrap(), "Road trip: 1 song was left out. It is a podcast.");
        assert_eq!(
            said(0, 0, 2, 0).unwrap(),
            "Road trip: 2 songs were left out. They are no longer on Spotify."
        );
        assert_eq!(
            said(0, 2, 3, 0).unwrap(),
            "Road trip: 5 songs were left out. They are podcasts or no longer on Spotify."
        );
        // One of them for no known reason: none is claimed.
        assert_eq!(said(0, 2, 0, 1).unwrap(), "Road trip: 3 songs were left out.");
    }

    #[test]
    fn a_full_disk_fails_what_was_not_tried() {
        let mut job = job();
        job.result("a", true, false, String::new(), None);
        job.result("b", false, false, Stop::Full.song().into(), None);
        // The songs of a batch that was never started.
        assert_eq!(job.finish(&Outcome::Stopped(Stop::Full, "trace".into())), [2]);
        assert_eq!(job.songs[2].state, State::Failed(Stop::Full.song().into()));
        assert_eq!(job.retryable_ids(), ["b", "c"]);
        // Stopped before anything was listed: it still counts.
        job.begin();
        job.finish(&Outcome::Stopped(Stop::Unreachable, "".into()));
        assert_eq!(job.take_tally().1, 1);
    }

    #[test]
    fn a_retry_of_an_agreed_artist_stays_agreed() {
        let failed = |id: &str| SongInfo { id: id.into(), title: id.into(), artists: String::new(), list: String::new() };
        let mut job = Job::default();
        let agreed = Batch { agreed: true, ..batch() };
        job.add_songs(vec![failed("artist")], &agreed);
        job.add_songs(vec![failed("short")], &batch());
        job.finish(&Outcome::Cancelled);
        job.start_retry(&job.retryable_ids());
        let plan = job.plan(&[0, 1], Path::new("C:/m"));
        let found: Vec<_> = plan.iter().map(|b| (b.queries[0].as_str(), b.agreed)).collect();
        assert_eq!(found, [("artist", true), ("short", false)]);
    }

    #[test]
    fn a_link_is_not_shown_as_a_title() {
        let mut job = Job::default();
        let id = "https://open.spotify.com/track/abc";
        job.add_songs(vec![SongInfo { id: id.into(), title: id.into(), artists: String::new(), list: String::new() }], &batch());
        assert_eq!(job.songs[0].label(), "Unknown track (abc)");
        job.songs[0].title = "Sneaky".into();
        assert_eq!(job.songs[0].label(), "Sneaky");
    }

    #[test]
    fn failed_lookup_keeps_the_names_shown() {
        let mut job = job();
        job.add_songs(vec![SongInfo { id: "a".into(), title: "a".into(), artists: String::new(), list: String::new() }], &batch());
        assert_eq!((job.songs[0].title.as_str(), job.songs[0].artists.as_str()), ("A", "x"));
    }
}
