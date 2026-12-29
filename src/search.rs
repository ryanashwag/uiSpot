//! Searching by name: the list of songs under the box.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::Deserialize;

use crate::engine::{ask, Control};
use crate::fix::length;
use crate::view::{self, Hit, Ui};

/// A search that takes longer than this is stuck.
const TIME_LIMIT: Duration = Duration::from_secs(90);

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Event {
    Results { items: Vec<Item> },
    Cover { id: String, path: PathBuf },
    Error { text: String },
}

#[derive(Deserialize)]
struct Item {
    url: String,
    title: String,
    artists: String,
    album: String,
    seconds: u32,
}

/// Takes one answer of the engine into the list.
fn apply(search: &mut view::Search, event: Event) {
    match event {
        Event::Results { items } => {
            search.status = if items.is_empty() { "Nothing found.".into() } else { String::new() };
            let hit = |item: Item| Hit {
                url: item.url,
                title: item.title,
                artists: item.artists,
                album: item.album,
                length: if item.seconds == 0 { String::new() } else { length(item.seconds) },
                cover: None,
            };
            search.results = items.into_iter().map(hit).collect();
        }
        Event::Cover { id, path } => {
            for hit in search.results.iter_mut().filter(|hit| hit.url == id) {
                hit.cover = Some(path.display().to_string());
            }
        }
        Event::Error { text } => search.status = text,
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
    /// Stops the engine, leaving the screen alone.
    pub fn stop(&self) {
        self.latest.fetch_add(1, Ordering::SeqCst);
        self.control.lock().unwrap().lock().unwrap().cancel();
    }

    pub fn close(&self, ui: &Ui) {
        self.stop();
        ui.update(|view| view.search = Default::default());
    }

    pub fn start(&self, ui: &Ui, engine: PathBuf, query: String) {
        self.stop();
        let control = Arc::<Mutex<Control>>::default();
        *self.control.lock().unwrap() = control.clone();
        ui.update(|view| {
            view.search =
                view::Search { open: true, status: "Searching…".into(), results: Vec::new() };
        });

        let (ui, latest) = (ui.clone(), self.latest.clone());
        let this = latest.load(Ordering::SeqCst);
        // Checked with the screen locked, so a stopped search cannot slip in after.
        let post = move |event: Event| {
            ui.update(|view| {
                if latest.load(Ordering::SeqCst) == this {
                    apply(&mut view.search, event);
                }
            });
        };
        thread::spawn(move || {
            let mut answered = false;
            let mut command = Command::new(engine);
            command.arg("--search").arg(format!("--query={query}"));
            let ran = ask(&mut command, &control, TIME_LIMIT, |json| {
                if let Ok(event) = serde_json::from_str::<Event>(json) {
                    answered |= !matches!(event, Event::Cover { .. });
                    post(event);
                }
            });
            if !answered {
                let text = match ran {
                    Ok(true) => "The search took too long. Press Download to try again.".into(),
                    Ok(false) => "The search stopped unexpectedly.".into(),
                    Err(e) => format!("Could not start the search: {e}"),
                };
                post(Event::Error { text });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_fill_the_list() {
        let mut search = view::Search::default();
        let answer = r#"{"type":"results","items":[{"url":"u","title":"Halo","artists":"A",
            "album":"B","seconds":261}]}"#;
        apply(&mut search, serde_json::from_str(answer).unwrap());
        apply(&mut search, serde_json::from_str(r#"{"type":"cover","id":"u","path":"c"}"#).unwrap());
        let hit = &search.results[0];
        assert_eq!((hit.length.as_str(), hit.cover.as_deref()), ("4:21", Some("c")));
        assert!(search.status.is_empty());
        apply(&mut search, serde_json::from_str(r#"{"type":"results","items":[]}"#).unwrap());
        assert_eq!(search.status, "Nothing found.");
    }
}
