//! The download list and what the engine's events do to it. No UI or processes here.

use std::collections::HashMap;
use std::path::PathBuf;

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

    pub fn retryable_ids(&self) -> Vec<String> {
        self.songs
            .iter()
            .filter(|s| s.state.retryable())
            .map(|s| s.id.clone())
            .collect()
    }

    /// Adds the engine's song list, updating rows already shown. Returns the rows touched.
    pub fn add_songs(&mut self, infos: Vec<SongInfo>) -> Vec<usize> {
        let mut rows = Vec::with_capacity(infos.len());
        for info in infos {
            let i = match self.position(&info.id) {
                Some(i) => i,
                None => {
                    let i = self.songs.len();
                    self.index.insert(info.id.clone(), i);
                    self.run.push(i);
                    self.songs.push(Song {
                        id: info.id,
                        title: String::new(),
                        artists: String::new(),
                        state: State::Waiting,
                    });
                    i
                }
            };
            let song = &mut self.songs[i];
            song.title = info.title;
            song.artists = info.artists;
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

    pub fn result(&mut self, id: &str, ok: bool, skipped: bool, error: String) -> Option<usize> {
        let i = self.position(id)?;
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
        job.result("a", true, false, String::new());
        let rows = job.finish(&Outcome::Cancelled);
        assert_eq!(rows, [1, 2]);
        assert_eq!(job.songs[0].state, State::Saved);
        assert_eq!(job.songs[2].state, State::Cancelled);
    }

    #[test]
    fn retry_reruns_only_failed_and_cancelled() {
        let mut job = job();
        job.result("a", true, false, String::new());
        job.result("b", false, false, "boom".into());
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
        job.result("c", true, true, String::new());
        assert!((job.overall() - 0.5).abs() < 1e-6);
        // Late progress does not revive a finished song.
        assert_eq!(job.progress("c", 10, "x".into()), None);
        job.result("a", true, false, String::new());
        job.result("b", false, false, "no match".into());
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
}
