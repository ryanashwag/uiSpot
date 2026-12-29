//! Finds the names and pictures of links waiting in the queue, apart from any
//! download. A link is asked about once; failing is harmless.

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use tauri::{AppHandle, Manager};

use crate::engine::{ask, Control};
use crate::links;
use crate::view::Ui;
use crate::{engine_exe, App};

/// Per run, plus a little for each link.
const TIME_LIMIT: Duration = Duration::from_secs(90);

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Event {
    Described {
        url: String,
        name: String,
        detail: String,
        #[serde(default)]
        cover: String,
        #[serde(default)]
        kind: String,
        /// The plain link, which differs from `url` for a short one.
        #[serde(default)]
        address: String,
    },
}

/// Locked before the queue's lock, never after it.
#[derive(Default)]
struct State {
    /// A thread is working through the names, so no other is started.
    running: bool,
    control: Arc<Mutex<Control>>,
    closing: bool,
}

#[derive(Default)]
pub struct Describer(Mutex<State>);

impl Describer {
    /// Stops the engine: what it was asked about is gone.
    pub fn cancel(&self) {
        self.0.lock().unwrap().control.lock().unwrap().cancel();
    }

    pub fn shut_down(&self) {
        let mut state = self.0.lock().unwrap();
        state.closing = true;
        state.control.lock().unwrap().cancel();
    }

    /// Asks about links that have no name or picture yet, unless that is already going on.
    pub fn kick(&self, handle: &AppHandle) {
        let mut state = self.0.lock().unwrap();
        if state.running || state.closing {
            return;
        }
        state.running = true;
        let handle = handle.clone();
        thread::spawn(move || work(&handle));
    }
}

fn work(handle: &AppHandle) {
    let (app, ui) = (handle.state::<App>(), handle.state::<Ui>());
    loop {
        let (urls, control) = {
            let mut state = app.describer.0.lock().unwrap();
            let urls = app.turns.lock().unwrap().queue.unknown();
            if urls.is_empty() || state.closing {
                state.running = false;
                return;
            }
            state.control = Arc::default();
            (urls, state.control.clone())
        };
        let late = run(engine_exe(), &urls, &control, |event| {
            let Event::Described { url, name, detail, cover, kind, address } = event;
            let asked = {
                let mut turns = app.turns.lock().unwrap();
                turns.queue.describe(&url, &name, &detail, (!cover.is_empty()).then_some(cover));
                // A short link that leads to an artist leaves the queue and is
                // asked about, unless the user agreed to it already.
                let artist = kind == "artist" && links::kind(&url) != "Artist";
                let item = artist.then(|| turns.queue.take_unagreed(&url)).flatten();
                if let Some(item) = &item {
                    let link = if address.is_empty() { &item.url } else { &address };
                    app.ask_about(&ui, &mut turns, link, Some(item));
                }
                app.publish(&ui, &turns);
                item.is_some()
            };
            if asked {
                app.asker.kick(handle, false);
            }
        });
        // A stopped run has not answered for links added since. One that took too
        // long has, or it would be tried again for ever.
        if late || !control.lock().unwrap().cancelled() {
            let mut turns = app.turns.lock().unwrap();
            turns.queue.asked(&urls);
            app.publish(&ui, &turns);
        }
    }
}

/// True if it was stopped for taking too long.
fn run(
    engine: PathBuf,
    urls: &[String],
    control: &Mutex<Control>,
    mut found: impl FnMut(Event),
) -> bool {
    let mut command = Command::new(engine);
    command.arg("--describe").args(urls.iter().map(|url| format!("--query={url}")));
    let limit = TIME_LIMIT + Duration::from_secs(3) * urls.len() as u32;
    let ran = ask(&mut command, control, limit, |json| {
        if let Ok(event) = serde_json::from_str(json) {
            found(event);
        }
    });
    ran.unwrap_or_else(|e| {
        eprintln!("Could not look up names: {e}");
        false
    })
}
