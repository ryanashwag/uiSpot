//! Runs the engine process for one job, keeping the list and the window current.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use slint::{Image, Model, Rgba8Pixel, SharedPixelBuffer, VecModel};

use crate::job::{parse_line, Batch, Event, Job, Outcome, Song, State};
use crate::system::ProcessTree;
use crate::{AppWindow, SongRow};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Twice the size a cover is drawn at, for high-DPI screens.
const THUMB: u32 = 104;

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

pub struct Run {
    pub ui: slint::Weak<AppWindow>,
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

/// The cover is left empty; `update_row` keeps the one already shown.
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
        id: song.id.as_str().into(),
        title: song.label().into(),
        artists: song.artists.as_str().into(),
        status: status.into(),
        error: match &song.state {
            State::Failed(why) => why.as_str().into(),
            _ => Default::default(),
        },
        progress,
        active: matches!(song.state, State::Active { .. }),
        can_retry: song.state.retryable(),
        can_fix: song.fixable(),
        ..Default::default()
    }
}

fn model(ui: &AppWindow, f: impl FnOnce(&VecModel<SongRow>)) {
    if let Some(model) = ui.get_songs().as_any().downcast_ref::<VecModel<SongRow>>() {
        f(model);
    }
}

/// Writes songs into the list, appending new ones.
pub fn update_rows(ui: &AppWindow, songs: Vec<(usize, Song)>) {
    model(ui, |model| {
        let mut new = Vec::new();
        for (i, song) in songs {
            let mut row = row(&song);
            match model.row_data(i) {
                Some(old) => {
                    row.cover = old.cover;
                    row.has_cover = old.has_cover;
                    model.set_row_data(i, row);
                }
                None => new.push(row),
            }
        }
        if !new.is_empty() {
            model.extend(new);
        }
    });
}

fn thumbnail(path: &Path) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let picture = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let small = picture.thumbnail(THUMB, THUMB).into_rgba8();
    Some(SharedPixelBuffer::clone_from_slice(small.as_raw(), small.width(), small.height()))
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
    fn post(&self, f: impl FnOnce(AppWindow) + Send + 'static) {
        let _ = self.ui.upgrade_in_event_loop(f);
    }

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
        self.post(move |ui| {
            update_rows(&ui, songs);
            ui.set_progress(overall);
            ui.set_summary(summary.into());
        });
    }

    pub fn start(self) {
        let mut covers = HashMap::new();
        let mut outcome = Outcome::Completed;
        for batch in &self.batches {
            outcome = self.run_batch(batch, &mut covers);
            if !matches!(outcome, Outcome::Completed) {
                break;
            }
        }
        self.finish(outcome);
    }

    fn finish(&self, outcome: Outcome) {
        // Before the window allows another job to use the same staging folder.
        remove_staging(&self.staging);
        let changed = self.job.lock().unwrap().finish(&outcome);

        let job = self.job.lock().unwrap();
        self.show(&job, &changed);
        let counts = job.counts();
        let retryable = !job.retryable_ids().is_empty();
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
        self.post(move |ui| {
            ui.set_status(status.into());
            if let Some(detail) = detail {
                ui.set_detail(detail.into());
            }
            ui.set_has_retryable(retryable);
            ui.set_cancelling(false);
            ui.set_busy(false);
        });
    }

    fn run_batch(
        &self,
        batch: &Batch,
        covers: &mut HashMap<PathBuf, SharedPixelBuffer<Rgba8Pixel>>,
    ) -> Outcome {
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
            if control.cancelled() {
                return Outcome::Cancelled;
            }
            match control.spawn(&mut command) {
                Ok(child) => child,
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
                Event::Status { text } => self.post(move |ui| {
                    if !ui.get_cancelling() {
                        ui.set_status(text.into());
                    }
                }),
                Event::Songs { songs } => {
                    let mut job = self.job.lock().unwrap();
                    let gone = job.remove_resolved(&batch.queries, &songs);
                    if !gone.is_empty() {
                        self.post(move |ui| {
                            model(&ui, |model| {
                                for i in gone {
                                    model.remove(i);
                                }
                            })
                        });
                    }
                    let changed = job.add_songs(songs);
                    self.show(&job, &changed);
                }
                Event::Cover { id, path } => {
                    let Some(i) = self.job.lock().unwrap().position(&id) else { continue };
                    // Songs from one album share a cover.
                    let pixels = match covers.get(&path) {
                        Some(pixels) => pixels.clone(),
                        None => {
                            let Some(pixels) = thumbnail(&path) else { continue };
                            covers.insert(path, pixels.clone());
                            pixels
                        }
                    };
                    self.post(move |ui| {
                        model(&ui, |model| {
                            if let Some(mut row) = model.row_data(i) {
                                row.cover = Image::from_rgba8(pixels);
                                row.has_cover = true;
                                model.set_row_data(i, row);
                            }
                        })
                    });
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
                            self.post(move |ui| ui.set_detail(detail.into()));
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
            control.ended();
            control.cancelled()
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
