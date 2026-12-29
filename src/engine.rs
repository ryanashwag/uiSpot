//! Runs the engine process for one job, keeping the list and the window current.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::import;
use crate::job::{parse_line, Batch, Event, Job, Outcome, Stop};
use crate::report::Failure;
use crate::system::{Awake, ProcessTree};
use crate::view::Ui;

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The one engine that may be running for a task, shared with whatever can stop
/// it: Cancel, closing the window, a time limit.
#[derive(Default)]
pub struct Control {
    tree: Option<ProcessTree>,
    cancelled: bool,
}

impl Control {
    /// Starts the engine so that it can be stopped along with ffmpeg and deno.
    pub fn spawn(&mut self, command: &mut Command) -> std::io::Result<Child> {
        let tree = ProcessTree::new()?;
        let mut child = command.spawn()?;
        // The engine takes seconds to start anything of its own, so none of its
        // children can be missed by adding it only now.
        if let Err(e) = tree.add(&child) {
            // An engine that has already ended has nothing left to stop.
            if child.try_wait()?.is_none() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        }
        self.tree = Some(tree);
        Ok(child)
    }

    /// Stops the engine, without refusing a later start.
    pub fn kill(&self) {
        if let Some(tree) = &self.tree {
            tree.kill();
        }
    }

    /// Stops the engine. Also covers a not-yet-spawned one.
    pub fn cancel(&mut self) {
        self.cancelled = true;
        self.kill();
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled
    }

    /// The engine has ended: anything it left running goes with it.
    pub fn ended(&mut self) {
        self.tree = None;
    }
}

/// Asks the engine a short question, handing over what follows each "@@". True
/// if it was stopped for taking longer than `limit`.
pub fn ask(
    command: &mut Command,
    control: &Mutex<Control>,
    limit: Duration,
    mut answer: impl FnMut(&str),
) -> std::io::Result<bool> {
    command
        .env("PYTHONUTF8", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let mut child = {
        let mut control = control.lock().unwrap();
        if control.cancelled() {
            return Ok(false);
        }
        control.spawn(command)?
    };
    let (done, waiting) = mpsc::channel::<()>();
    let stdout = child.stdout.take().expect("stdout is piped");
    let late = thread::scope(|scope| {
        let watchdog = scope.spawn(move || {
            let late = waiting.recv_timeout(limit) == Err(mpsc::RecvTimeoutError::Timeout);
            if late {
                control.lock().unwrap().cancel();
            }
            late
        });
        for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
            if let Some(json) = String::from_utf8_lossy(&line).trim_end().strip_prefix("@@") {
                answer(json);
            }
        }
        drop(done);
        watchdog.join().unwrap_or(false)
    });
    let _ = child.wait();
    control.lock().unwrap().ended();
    Ok(late)
}

/// What the app needs to know once a job is over.
pub struct Ended {
    /// What stopped it that the user has to see to first.
    pub stop: Option<Stop>,
    /// The songs of the job are on the screen.
    pub listed: bool,
    /// Short links that turned out to be artists, to be asked about.
    pub artists: Vec<String>,
    /// Why the whole job failed.
    pub why: Option<String>,
    /// The technical reason behind `why` or `stop`.
    pub cause: Arc<str>,
    /// How it went, in a line.
    pub status: String,
    /// Songs from a playlist sync can still be retried.
    pub sync_waiting: bool,
    /// The job was about songs from a playlist sync.
    pub synced: bool,
}

pub struct Run {
    pub ui: Ui,
    /// Told when the job is over. The window stays busy until it says otherwise.
    pub ended: Box<dyn FnOnce(Ended) + Send>,
    pub job: Arc<Mutex<Job>>,
    pub control: Arc<Mutex<Control>>,
    /// The engine is started once per batch, one after the other.
    pub batches: Vec<Batch>,
    pub folder: PathBuf,
    pub staging: PathBuf,
    pub engine: PathBuf,
}

/// Why nothing can be saved, if Windows says so. Making the folder for the
/// unfinished songs is the test, so that one message is shown rather than one
/// for every song.
fn make_staging(staging: &Path) -> Result<(), (Stop, String)> {
    let Err(e) = std::fs::create_dir_all(staging) else { return Ok(()) };
    let root = staging.ancestors().last();
    match stop_for(e.raw_os_error(), root.is_some_and(Path::is_dir)) {
        Some(stop) => Err((stop, format!("{e:?}"))),
        // The engine will try and say what it finds, as before.
        None => Ok(()),
    }
}

/// What a Windows error number means for the save folder. `drive_there`: the
/// drive or share of the folder can be read.
fn stop_for(error: Option<i32>, drive_there: bool) -> Option<Stop> {
    match error? {
        // Disk full.
        39 | 112 => Some(Stop::Full),
        // Access denied, write protected.
        5 | 19 => Some(Stop::Denied),
        // Controlled folder access answers "file not found".
        2 if drive_there => Some(Stop::Denied),
        // Not found, no such drive, not ready, or a network path that is gone.
        2 | 3 | 15 | 21 | 53 | 55 | 59 | 64 | 67 | 1117 | 1167 | 1231 | 1232 => {
            Some(Stop::Unreachable)
        }
        _ => None,
    }
}

/// A new, uniquely named folder for one job's unfinished songs, so cleanup can
/// never delete something that was already there.
pub fn new_staging(folder: &Path) -> PathBuf {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_nanos());
    // No leading dot: it would look like a hidden folder to other tools.
    folder.join(format!("uiSpot-unfinished-{}-{stamp}", std::process::id()))
}

/// Removes half-built songs. A file can stay locked for a moment after its process is killed.
pub fn remove_staging(staging: &Path) {
    for _ in 0..20 {
        match std::fs::remove_dir_all(staging) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                thread::sleep(Duration::from_millis(100));
            }
            _ => break,
        }
    }
}

impl Run {
    /// Sends the given rows and the overall progress to the window.
    fn show(&self, job: &Job, changed: &[usize]) {
        let songs: Vec<_> = changed.iter().map(|&i| (i, job.songs[i].clone())).collect();
        let overall = job.overall();
        let counts = job.counts();
        let summary = if counts.total == 0 {
            String::new()
        } else {
            format!("{} of {}", counts.finished(), counts.total)
        };
        self.ui.update_songs(songs);
        self.ui.update(|view| {
            view.progress = overall;
            view.summary = summary;
        });
    }

    pub fn start(mut self) {
        // The PC stays awake as long as this thread works on the download.
        let _awake = Awake::new();
        let (mut outcome, mut failed) = (Outcome::Completed, None);
        let mut artists = Vec::new();
        match make_staging(&self.staging) {
            Err((stop, cause)) => {
                outcome = Outcome::Stopped(stop, cause.into());
                failed = self.batches.first();
            }
            Ok(()) => {
                // Later batches do not start once one has ended the job.
                for batch in &self.batches {
                    outcome = self.run_batch(batch, &mut artists);
                    if !matches!(outcome, Outcome::Completed) {
                        failed = Some(batch);
                        break;
                    }
                }
            }
        }
        let ended = std::mem::replace(&mut self.ended, Box::new(|_| {}));
        ended(self.finish(outcome, failed, artists));
    }

    /// `failed` is the batch that ended the job early, if one did.
    fn finish(&self, outcome: Outcome, failed: Option<&Batch>, artists: Vec<String>) -> Ended {
        // Before the window allows another job to use the same staging folder.
        remove_staging(&self.staging);
        let changed = self.job.lock().unwrap().finish(&outcome);

        let job = self.job.lock().unwrap();
        self.show(&job, &changed);
        // What is said at the end is about the whole list, as earlier songs stay in it.
        let (listed, counts) = (job.counts().total > 0, job.all_counts());
        let retryable = !job.retryable_ids().is_empty();
        let sync_waiting = job.songs.iter().any(|s| s.add_only && s.state.retryable());
        let synced = job.synced() || self.batches.iter().any(|b| b.add_only);
        drop(job);
        let stop = match &outcome {
            Outcome::Stopped(stop, _) => Some(*stop),
            _ => None,
        };
        let why = match &outcome {
            Outcome::Failed(why, _) => Some(why.clone()),
            _ => None,
        };
        let cause = match &outcome {
            Outcome::Failed(_, cause) | Outcome::Stopped(_, cause) => cause.clone(),
            _ => Arc::default(),
        };
        // What went wrong is told with the link and settings of where it did.
        let about = failed.or(self.batches.first());
        let link = match about.map(|batch| batch.queries.as_slice()) {
            Some([only]) => only.as_str(),
            _ => "",
        };
        let format = about.map_or("", |batch| batch.format.as_str());
        let ran = self.job.lock().unwrap().ran_for(format);
        let (status, detail) = match outcome {
            // Only an artist, which is now asked about.
            Outcome::Completed if !listed && !artists.is_empty() => ("Ready".to_string(), None),
            Outcome::Completed if !listed => ("No songs found".into(), None),
            Outcome::Completed if counts.failed == 0 => {
                (format!("Done: {}", counts.summary()), None)
            }
            Outcome::Completed => (format!("Finished: {}", counts.summary()), None),
            Outcome::Cancelled if !listed => ("Cancelled".into(), None),
            Outcome::Cancelled => (format!("Cancelled: {}", counts.summary()), None),
            Outcome::Failed(why, _) => ("Download failed".into(), Some(why)),
            Outcome::Stopped(stop, _) => {
                let status = match stop {
                    Stop::Offline => "Download failed",
                    Stop::Full => "Disk full",
                    Stop::Unreachable => "Folder can't be reached",
                    Stop::Denied => "Can't save in this folder",
                };
                (status.into(), Some(stop.song().into()))
            }
        };
        self.ui.update(|view| {
            view.status = status.clone();
            if let Some(detail) = detail {
                view.show_failure(Failure::job(&detail, link, format, ran, &cause));
            }
            view.has_retryable = retryable;
            view.cancelling = false;
        });
        Ended { stop, listed, artists, why, cause, status, sync_waiting, synced }
    }

    fn run_batch(&self, batch: &Batch, artists: &mut Vec<String>) -> Outcome {
        let mut command = Command::new(&self.engine);
        // "=" form so a query starting with "-" is not read as an option.
        if let Some(folder) = import::folder() {
            command.arg(format!("--imports={}", folder.display()));
        }
        command
            .args(batch.queries.iter().map(|q| format!("--query={q}")))
            .args(&batch.extra)
            .args(batch.agreed.then_some("--agreed-artist"))
            .arg(format!("--out={}", self.folder.display()))
            .arg(format!("--staging={}", self.staging.display()))
            .env("PYTHONUTF8", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        let mut child = {
            // Held across the spawn so Cancel cannot slip in between.
            let mut control = self.control.lock().unwrap();
            if control.cancelled() {
                return Outcome::Cancelled;
            }
            match control.spawn(&mut command) {
                Ok(child) => child,
                Err(e) => {
                    let why = format!("Could not start the download engine: {e}");
                    return Outcome::Failed(why, format!("{e:?}").into());
                }
            }
        };

        // Drain stderr so the engine never blocks, keeping the last lines for errors.
        let stderr = child.stderr.take().expect("stderr is piped");
        let tail = thread::spawn(move || {
            let mut lines = VecDeque::new();
            for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                keep_line(&mut lines, String::from_utf8_lossy(&line).trim_end().to_string());
            }
            Vec::from(lines)
        });

        let mut outcome = None;
        let stdout = child.stdout.take().expect("stdout is piped");
        // Lossy, so one odd byte cannot end the reading early.
        for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
            let Some(event) = parse_line(&String::from_utf8_lossy(&line)) else { continue };
            match event {
                Event::Status { text } => self.ui.update(|view| {
                    if !view.cancelling {
                        view.status = text;
                    }
                }),
                Event::Songs { songs } => {
                    let mut job = self.job.lock().unwrap();
                    let gone = job.remove_resolved(&batch.queries, &songs);
                    self.ui.remove_songs(&gone);
                    let changed = job.add_songs(songs, batch);
                    self.show(&job, &changed);
                }
                Event::Cover { id, path } => {
                    let Some(i) = self.job.lock().unwrap().position(&id) else { continue };
                    self.ui.set_cover(i, &path);
                }
                Event::Progress { id, percent, status } => {
                    let mut job = self.job.lock().unwrap();
                    if let Some(i) = job.progress(&id, percent, status) {
                        self.show(&job, &[i]);
                    }
                }
                Event::Result { id, ok, skipped, error, path, cause } => {
                    let mut job = self.job.lock().unwrap();
                    if let Some(i) = job.result(&id, ok, skipped, error, path) {
                        job.songs[i].cause = cause.into();
                        self.show(&job, &[i]);
                        if let Some(failure) = Failure::of(&job.songs[i]) {
                            self.ui.update(|view| view.show_failure(failure));
                        }
                    }
                }
                Event::Done {} => outcome = Some(Outcome::Completed),
                Event::Error { text, cause } => outcome = Some(Outcome::Failed(text, cause.into())),
                Event::Offline { cause } => {
                    outcome = Some(Outcome::Stopped(Stop::Offline, cause.into()));
                }
                Event::Full { cause } => outcome = Some(Outcome::Stopped(Stop::Full, cause.into())),
                Event::Unreachable { cause } => {
                    outcome = Some(Outcome::Stopped(Stop::Unreachable, cause.into()));
                }
                Event::Artist { query, url } => {
                    // Its row, if a retry found this out, is not a failed song.
                    let mut job = self.job.lock().unwrap();
                    let gone = job.remove_resolved(&[query], &[]);
                    self.ui.remove_songs(&gone);
                    artists.push(url);
                }
                Event::LeftOut { lists } => {
                    for line in lists.iter().filter_map(|list| list.message()) {
                        self.ui.update(|view| view.add_note(&line));
                    }
                }
            }
        }

        let _ = child.wait();
        let cancelled = {
            let mut control = self.control.lock().unwrap();
            control.ended();
            control.cancelled()
        };
        let tail = tail.join().unwrap_or_default();
        outcome.unwrap_or_else(|| {
            if cancelled {
                Outcome::Cancelled
            } else {
                // The last lines are shown; Copy details gets more of them.
                let shown: Vec<&str> =
                    tail[tail.len().saturating_sub(4)..].iter().map(|line| line.trim()).collect();
                let why = format!("The download engine stopped unexpectedly.\n{}", shown.join("\n"));
                Outcome::Failed(why, tail.join("\n").into())
            }
        })
    }
}

/// The most of the engine's last words that is kept.
const TAIL_BYTES: usize = 16_000;

/// Keeps the last lines: enough for a whole traceback, which Copy details may
/// want. A line is kept whole or not at all, as half of a secret could not be
/// told for what it is.
fn keep_line(tail: &mut VecDeque<String>, line: String) {
    let fits = line.len() <= TAIL_BYTES;
    tail.push_back(if fits { line } else { "(a line too long to keep)".into() });
    while tail.len() > 40 || tail.iter().map(String::len).sum::<usize>() > TAIL_BYTES {
        tail.pop_front();
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::time::Instant;

    use super::*;

    /// cmd starts ping, which shares its output: reading ends only when both do.
    fn start(control: &mut Control) -> Child {
        let mut command = Command::new("cmd");
        command
            .args(["/c", "ping -n 60 127.0.0.1"])
            .stdout(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        let child = control.spawn(&mut command).unwrap();
        thread::sleep(Duration::from_millis(500));
        child
    }

    fn ends_soon(mut child: Child) {
        let started = Instant::now();
        child.stdout.take().unwrap().read_to_end(&mut Vec::new()).unwrap();
        child.wait().unwrap();
        assert!(started.elapsed() < Duration::from_secs(20), "something was left running");
    }

    #[test]
    fn the_engines_last_words_are_bounded_by_whole_lines() {
        let mut tail = VecDeque::new();
        for n in 0..100 {
            keep_line(&mut tail, format!("line {n}"));
        }
        assert_eq!((tail.len(), tail[0].as_str()), (40, "line 60"));
        for letter in ["a", "b", "c"] {
            keep_line(&mut tail, letter.repeat(TAIL_BYTES / 2));
        }
        assert_eq!(tail.len(), 2);
        assert!(tail[0].starts_with('b') && tail[0].len() == TAIL_BYTES / 2);
        keep_line(&mut tail, "x".repeat(TAIL_BYTES + 1));
        assert_eq!(tail.back().unwrap(), "(a line too long to keep)");
    }

    #[test]
    fn why_nothing_can_be_saved() {
        assert_eq!(stop_for(Some(112), true), Some(Stop::Full));
        assert_eq!(stop_for(Some(39), true), Some(Stop::Full));
        assert_eq!(stop_for(Some(5), true), Some(Stop::Denied));
        assert_eq!(stop_for(Some(2), true), Some(Stop::Denied));
        for gone in [2, 3, 21, 53, 67] {
            assert_eq!(stop_for(Some(gone), false), Some(Stop::Unreachable), "{gone}");
        }
        assert_eq!(stop_for(Some(183), true), None);
        assert_eq!(stop_for(None, true), None);

        // A drive letter that does not exist, as with a drive that is not plugged in.
        let letter = ('D'..='Z').rev().find(|l| !Path::new(&format!("{l}:\\")).exists()).unwrap();
        let staging = new_staging(Path::new(&format!("{letter}:\\Music")));
        assert_eq!(make_staging(&staging).unwrap_err().0, Stop::Unreachable);
        let staging = new_staging(&std::env::temp_dir());
        assert!(make_staging(&staging).is_ok() && staging.is_dir());
        remove_staging(&staging);
        assert!(!staging.exists());
    }

    #[test]
    fn cancel_ends_the_whole_tree() {
        let mut control = Control::default();
        let child = start(&mut control);
        control.cancel();
        assert!(control.cancelled());
        ends_soon(child);
    }

    #[test]
    fn dropping_the_control_ends_the_whole_tree() {
        let mut control = Control::default();
        let child = start(&mut control);
        drop(control);
        ends_soon(child);
    }
}
