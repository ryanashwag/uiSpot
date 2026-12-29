//! The download list and what the engine's events do to it. No UI or processes here.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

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
    },
    Done {},
    Error { text: String },
}

#[derive(Deserialize)]
pub struct SongInfo {
    pub id: String,
    pub title: String,
    pub artists: String,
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
}

impl Song {
    /// The name to show. A failed lookup only knows the link, which is long.
    pub fn label(&self) -> String {
        let name = if self.title.is_empty() { &self.id } else { &self.title };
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
}

/// How the engine run ended.
pub enum Outcome {
    Completed,
    Cancelled,
    Failed(String),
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
        let mut parts = vec![format!("{} saved", self.saved)];
        for (n, what) in [
            (self.skipped, "already downloaded"),
            (self.failed, "failed"),
            (self.cancelled, "cancelled"),
        ] {
            if n > 0 {
                parts.push(format!("{n} {what}"));
            }
        }
        parts.join(", ")
    }
}

#[derive(Default)]
pub struct Job {
    pub songs: Vec<Song>,
    /// A playlist sync: never replace files, on the first run or any retry.
    pub add_only: bool,
    /// The save folder of the current run.
    pub folder: PathBuf,
    index: HashMap<String, usize>,
    /// The songs the current run is responsible for.
    run: Vec<usize>,
}

impl Job {
    pub fn position(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }

    /// Resets the failed or cancelled songs among `ids` for another run and
    /// returns (row, id) of each.
    pub fn start_retry(&mut self, ids: &[String]) -> Vec<(usize, String)> {
        self.run.clear();
        let mut picked = Vec::new();
        for id in ids {
            let Some(i) = self.position(id) else { continue };
            let song = &mut self.songs[i];
            if !song.state.retryable() {
                continue;
            }
            song.state = State::Waiting;
            self.run.push(i);
            picked.push((i, id.clone()));
        }
        picked
    }

    /// Resets one finished song to be downloaded again from `link`.
    pub fn start_fix(&mut self, id: &str, link: String) -> Option<usize> {
        let i = self.position(id)?;
        let song = &mut self.songs[i];
        if !song.fixable() {
            return None;
        }
        song.source = Some(link);
        song.state = State::Waiting;
        self.run = vec![i];
        Some(i)
    }

    /// The engine runs for these rows: songs with a picked link go one at a
    /// time, the rest together. `folder` is the save folder they will run with.
    pub fn plan(&self, rows: &[usize], folder: &Path) -> Vec<Batch> {
        let mut plain = Vec::new();
        let mut fixes = Vec::new();
        for song in rows.iter().map(|&i| &self.songs[i]) {
            let Some(link) = &song.source else {
                plain.push(song.id.clone());
                continue;
            };
            let mut extra = vec!["--fix".to_string()];
            // A file saved to another folder stays where it is.
            if let Some(file) = song.file.as_ref().filter(|_| song.saved_in == folder) {
                extra.push(format!("--replace={}", file.display()));
            }
            fixes.push(Batch { queries: vec![format!("{link}|{}", song.id)], extra });
        }
        let mut out: Vec<Batch> = batches(plain, 30_000)
            .into_iter()
            .map(|queries| Batch { queries, extra: Vec::new() })
            .collect();
        out.append(&mut fixes);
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

    /// Adds the engine's song list, updating rows already shown. Returns the rows touched.
    pub fn add_songs(&mut self, infos: Vec<SongInfo>) -> Vec<usize> {
        let mut rows = Vec::with_capacity(infos.len());
        for info in infos {
            let i = match self.position(&info.id) {
                Some(i) => {
                    // A retried playlist can list songs that are shown already.
                    if !self.run.contains(&i) {
                        self.run.push(i);
                        if self.songs[i].state.retryable() {
                            self.songs[i].state = State::Waiting;
                        }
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
                    });
                    i
                }
            };
            let song = &mut self.songs[i];
            // A failed lookup only knows the link; keep the names already shown.
            if song.title.is_empty() || info.title != info.id {
                song.title = info.title;
                song.artists = info.artists;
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
        Some(i)
    }

    /// Ends the run: marks what is unfinished and returns the rows changed.
    pub fn finish(&mut self, outcome: &Outcome) -> Vec<usize> {
        let mut rows = Vec::new();
        for &i in &self.run {
            let song = &mut self.songs[i];
            if !song.state.unfinished() {
                continue;
            }
            song.state = match outcome {
                Outcome::Completed => State::Failed("The engine reported no result".into()),
                Outcome::Cancelled => State::Cancelled,
                Outcome::Failed(why) => State::Failed(why.clone()),
            };
            rows.push(i);
        }
        rows
    }

    pub fn counts(&self) -> Counts {
        let mut c = Counts { total: self.run.len(), ..Default::default() };
        for &i in &self.run {
            match self.songs[i].state {
                State::Saved => c.saved += 1,
                State::Skipped => c.skipped += 1,
                State::Failed(_) => c.failed += 1,
                State::Cancelled => c.cancelled += 1,
                State::Waiting | State::Active { .. } => {}
            }
        }
        c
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
        }
    }

    fn job() -> Job {
        let mut job = Job::default();
        job.add_songs(vec![info("a"), info("b"), info("c")]);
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
        job.add_songs(vec![info("b")]);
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
        job.add_songs(vec![info(id), info("b")]);
        job.folder = "C:/m".into();
        let folder = Path::new("C:/m");
        assert_eq!(job.start_fix(id, "L".into()), None, "still waiting");
        job.result(id, true, false, String::new(), Some("C:/m/a.mp3".into()));
        job.result("b", false, false, "no".into(), None);

        assert_eq!(job.start_fix(id, "L".into()), Some(0));
        assert_eq!(job.counts().total, 1);
        let fix = Batch {
            queries: vec![format!("L|{id}")],
            extra: vec!["--fix".into(), "--replace=C:/m/a.mp3".into()],
        };
        assert_eq!(job.plan(&[0], folder), [fix]);
        // After changing the save folder, the old file is not the one to replace.
        assert_eq!(job.plan(&[0], Path::new("D:/new"))[0].extra, ["--fix"]);

        // A failed attempt keeps the file, and a retry uses the same link.
        job.result(id, false, false, "refused".into(), Some(PathBuf::new()));
        assert!(job.songs[0].file.is_some());
        job.start_retry(&[id.into(), "b".into()]);
        let plan = job.plan(&[0, 1], folder);
        assert_eq!(plan[0], Batch { queries: vec!["b".into()], extra: Vec::new() });
        assert_eq!(plan[1].queries, [format!("L|{id}")]);
    }

    #[test]
    fn a_lookup_that_works_on_retry_replaces_its_row() {
        let failed = |id: &str| SongInfo { id: id.into(), title: id.into(), artists: String::new() };
        let mut job = Job::default();
        job.add_songs(vec![info("a"), failed("list"), info("b")]);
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
        assert_eq!(job.add_songs(listed), [1, 2]);
        assert_eq!(job.position("c"), Some(2));
        assert_eq!(job.songs[1].state, State::Waiting);
        assert_eq!(job.counts().total, 2);
        assert!(job.retryable_ids().is_empty());
    }

    #[test]
    fn a_link_is_not_shown_as_a_title() {
        let mut job = Job::default();
        let id = "https://open.spotify.com/track/abc";
        job.add_songs(vec![SongInfo { id: id.into(), title: id.into(), artists: String::new() }]);
        assert_eq!(job.songs[0].label(), "Unknown track (abc)");
        job.songs[0].title = "Sneaky".into();
        assert_eq!(job.songs[0].label(), "Sneaky");
    }

    #[test]
    fn failed_lookup_keeps_the_names_shown() {
        let mut job = job();
        job.add_songs(vec![SongInfo { id: "a".into(), title: "a".into(), artists: String::new() }]);
        assert_eq!((job.songs[0].title.as_str(), job.songs[0].artists.as_str()), ("A", "x"));
    }
}
