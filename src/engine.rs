//! Runs the engine process for one job, keeping the list and the window current.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::job::{parse_line, Batch, Event, Job, Outcome, State};
use crate::view::Ui;

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Shared between the window (Cancel, close) and the running job.
#[derive(Default)]
pub struct Control {
    pub(crate) pid: Option<u32>,
    pub(crate) cancelled: bool,
}

impl Control {
    /// Stops the engine, including ffmpeg and deno. Also covers a not-yet-spawned engine.
    pub fn cancel(&mut self) {
        self.cancelled = true;
        if let Some(id) = self.pid {
            let _ = Command::new("taskkill")
                .args(["/T", "/F", "/PID", &id.to_string()])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        }
    }
}

pub struct Run {
    pub ui: Ui,
    /// Told when the job is over, with whether anything can be retried.
    pub ended: Box<dyn FnOnce(bool) + Send>,
    pub job: Arc<Mutex<Job>>,
    pub control: Arc<Mutex<Control>>,
    /// The engine is started once per batch, one after the other.
    pub batches: Vec<Batch>,
    pub folder: PathBuf,
    pub staging: PathBuf,
    /// Format and settings, as engine arguments.
    pub options: Vec<String>,
    pub engine: PathBuf,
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
        let mut outcome = Outcome::Completed;
        for batch in &self.batches {
            outcome = self.run_batch(batch);
            if !matches!(outcome, Outcome::Completed) {
                break;
            }
        }
        let ended = std::mem::replace(&mut self.ended, Box::new(|_| {}));
        ended(self.finish(outcome));
    }

    fn finish(&self, outcome: Outcome) -> bool {
        // Before the window allows another job to use the same staging folder.
        remove_staging(&self.staging);
        let changed = self.job.lock().unwrap().finish(&outcome);

        let job = self.job.lock().unwrap();
        self.show(&job, &changed);
        let counts = job.counts();
        let retryable = !job.retryable_ids().is_empty();
        drop(job);
        let (status, detail) = match outcome {
            Outcome::Completed if counts.total == 0 => ("No songs found".to_string(), None),
            Outcome::Completed if counts.failed == 0 => {
                (format!("Done: {}", counts.summary()), None)
            }
            Outcome::Completed => (format!("Finished: {}", counts.summary()), None),
            Outcome::Cancelled if counts.total == 0 => ("Cancelled".into(), None),
            Outcome::Cancelled => (format!("Cancelled: {}", counts.summary()), None),
            Outcome::Failed(why) => ("Download failed".into(), Some(why)),
        };
        self.ui.update(|view| {
            view.status = status;
            if let Some(detail) = detail {
                view.detail = detail;
            }
            view.has_retryable = retryable;
            view.cancelling = false;
            view.busy = false;
        });
        retryable
    }

    fn run_batch(&self, batch: &Batch) -> Outcome {
        let mut command = Command::new(&self.engine);
        // "=" form so a query starting with "-" is not read as an option.
        command
            .args(batch.queries.iter().map(|q| format!("--query={q}")))
            .args(&batch.extra)
            .arg(format!("--out={}", self.folder.display()))
            .arg(format!("--staging={}", self.staging.display()))
            .args(&self.options)
            .env("PYTHONUTF8", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        let mut child = {
            // Held across the spawn so Cancel cannot slip in between.
            let mut control = self.control.lock().unwrap();
            if control.cancelled {
                return Outcome::Cancelled;
            }
            match command.spawn() {
                Ok(child) => {
                    control.pid = Some(child.id());
                    child
                }
                Err(e) => {
                    return Outcome::Failed(format!("Could not start the download engine: {e}"))
                }
            }
        };

        // Drain stderr so the engine never blocks, keeping the last lines for errors.
        let stderr = child.stderr.take().expect("stderr is piped");
        let tail = thread::spawn(move || {
            let mut lines = VecDeque::new();
            for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                lines.push_back(String::from_utf8_lossy(&line).trim().to_string());
                if lines.len() > 4 {
                    lines.pop_front();
                }
            }
            Vec::from(lines).join("\n")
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
                    let changed = job.add_songs(songs);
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
                Event::Result { id, ok, skipped, error, path } => {
                    let mut job = self.job.lock().unwrap();
                    if let Some(i) = job.result(&id, ok, skipped, error, path) {
                        self.show(&job, &[i]);
                        if let State::Failed(why) = &job.songs[i].state {
                            let detail = format!("{}: {why}", job.songs[i].label());
                            self.ui.update(|view| view.detail = detail);
                        }
                    }
                }
                Event::Done {} => outcome = Some(Outcome::Completed),
                Event::Error { text } => outcome = Some(Outcome::Failed(text)),
            }
        }

        let _ = child.wait();
        let cancelled = {
            let mut control = self.control.lock().unwrap();
            control.pid = None;
            control.cancelled
        };
        let tail = tail.join().unwrap_or_default();
        outcome.unwrap_or_else(|| {
            if cancelled {
                Outcome::Cancelled
            } else {
                Outcome::Failed(format!("The download engine stopped unexpectedly.\n{tail}"))
            }
        })
    }
}
