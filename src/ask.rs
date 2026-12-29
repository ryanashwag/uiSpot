//! The question before an artist is downloaded: an artist link means every song
//! of that artist. Questions wait in line behind the queue's lock, and a thread
//! of its own counts what the one on screen is about.

use std::collections::VecDeque;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::engine::{ask, Control};
use crate::job::OFFLINE;
use crate::view::Ui;
use crate::{engine_exe, App};

/// A large catalogue takes many small requests.
const TIME_LIMIT: Duration = Duration::from_secs(180);

#[derive(Clone, Default)]
pub struct Question {
    /// Tells its answers and late lookups from those of another question.
    pub number: u64,
    /// The artist's link, or a short one that leads there.
    pub link: String,
    /// Empty until known.
    pub name: String,
    pub cover: Option<String>,
    /// Releases and songs, once counted.
    pub count: Option<(usize, usize)>,
    pub counting: bool,
    pub offline: bool,
}

#[derive(Default)]
pub struct Questions {
    waiting: VecDeque<Question>,
    last: u64,
}

/// The card on the screen.
#[derive(Serialize, Clone, PartialEq, Debug, Default)]
pub struct Card {
    pub number: u64,
    pub name: String,
    pub cover: Option<String>,
    /// Under the question: what is being asked for, if known.
    pub line: String,
    /// There is no connection: only Cancel and Try again are offered.
    pub offline: bool,
    /// "2 more artists after this", or empty.
    pub more: String,
}

/// 12345 as "12,345".
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

impl Questions {
    /// Puts an artist in line. False if that one is being asked about already.
    pub fn ask(&mut self, link: &str, name: &str, cover: Option<String>) -> bool {
        if self.waiting.iter().any(|q| q.link == link) {
            return false;
        }
        self.last += 1;
        self.waiting.push_back(Question {
            number: self.last,
            link: link.into(),
            name: name.into(),
            cover,
            counting: true,
            ..Default::default()
        });
        true
    }

    /// The one on the screen.
    pub fn current(&self) -> Option<&Question> {
        self.waiting.front()
    }

    /// Takes away question `number` with its answer. None if it is not the one
    /// on the screen, as after a second click.
    pub fn take(&mut self, number: u64) -> Option<Question> {
        if self.current()?.number != number {
            return None;
        }
        self.waiting.pop_front()
    }

    /// Changes question `number`, if it is still there.
    pub fn update(&mut self, number: u64, change: impl FnOnce(&mut Question)) {
        if let Some(question) = self.waiting.iter_mut().find(|q| q.number == number) {
            change(question);
        }
    }

    pub fn card(&self) -> Option<Card> {
        let q = self.current()?;
        let line = if q.offline {
            OFFLINE.into()
        } else if let Some((releases, songs)) = q.count {
            let kinds = if releases == 1 { "album or single" } else { "albums and singles" };
            let these = if songs == 1 { "song" } else { "songs" };
            format!(
                "That's {} {kinds}, up to {} {these}. Songs that appear twice are downloaded once.",
                grouped(releases),
                grouped(songs)
            )
        } else if q.counting {
            "Counting the songs…".into()
        } else {
            String::new()
        };
        let more = match self.waiting.len() - 1 {
            0 => String::new(),
            1 => "1 more artist after this".into(),
            n => format!("{n} more artists after this"),
        };
        Some(Card {
            number: q.number,
            name: q.name.clone(),
            cover: q.cover.clone(),
            line,
            offline: q.offline,
            more,
        })
    }
}

/// What the engine answers to --count, see engine/engine.py.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Event {
    Described {
        name: String,
        #[serde(default)]
        cover: String,
    },
    Count {
        releases: usize,
        songs: usize,
    },
    /// The count could not be had; the question stands without it.
    Uncounted {},
    Offline {},
}

impl Question {
    fn heard(&mut self, event: Event) {
        match event {
            Event::Described { name, cover } => {
                self.name = name;
                if !cover.is_empty() {
                    self.cover = Some(cover);
                }
            }
            Event::Count { releases, songs } => self.count = Some((releases, songs)),
            Event::Uncounted {} => self.counting = false,
            Event::Offline {} => self.offline = true,
        }
    }
}

/// Locked before the queue's lock, never after it.
#[derive(Default)]
struct State {
    /// The question whose count was started.
    number: u64,
    control: Arc<Mutex<Control>>,
    closing: bool,
}

#[derive(Default)]
pub struct Asker(Mutex<State>);

impl Asker {
    pub fn shut_down(&self) {
        let mut state = self.0.lock().unwrap();
        state.closing = true;
        state.control.lock().unwrap().cancel();
    }

    /// Call after the questions have changed, with nothing locked: stops
    /// counting for one that is gone, and counts for the one now on screen.
    /// `again`: once more for the same one.
    pub fn kick(&self, handle: &AppHandle, again: bool) {
        let app = handle.state::<App>();
        let mut state = self.0.lock().unwrap();
        let wanted = app.turns.lock().unwrap().asks.current().cloned();
        let number = wanted.as_ref().map_or(0, |q| q.number);
        if state.closing || (number == state.number && !again) {
            return;
        }
        state.control.lock().unwrap().cancel();
        state.control = Arc::default();
        state.number = number;
        let Some(question) = wanted else { return };
        let (handle, control) = (handle.clone(), state.control.clone());
        thread::spawn(move || count(&handle, &question, &control));
    }
}

fn count(handle: &AppHandle, question: &Question, control: &Mutex<Control>) {
    let (app, ui) = (handle.state::<App>(), handle.state::<Ui>());
    let number = question.number;
    let tell = |change: &mut dyn FnMut(&mut Question)| {
        let mut turns = app.turns.lock().unwrap();
        turns.asks.update(number, |q| change(q));
        app.publish(&ui, &turns);
    };
    let mut command = Command::new(engine_exe());
    command.arg("--count").arg(format!("--query={}", question.link));
    let ran = ask(&mut command, control, TIME_LIMIT, |json| {
        if let Ok(event) = serde_json::from_str::<Event>(json) {
            let mut event = Some(event);
            tell(&mut |q| event.take().into_iter().for_each(|event| q.heard(event)));
        }
    });
    if let Err(e) = ran {
        eprintln!("Could not count an artist's songs: {e}");
    }
    // Over, with or without a number.
    tell(&mut |q| q.counting = false);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(questions: &mut Questions, number: u64, line: &str) {
        let event: Event = serde_json::from_str(line).unwrap();
        questions.update(number, |q| q.heard(event));
    }

    #[test]
    fn one_at_a_time_and_each_artist_once() {
        let mut questions = Questions::default();
        assert!(questions.card().is_none());
        assert!(questions.ask("a", "", None) && questions.ask("b", "Bee", None));
        assert!(!questions.ask("a", "", None), "asked about already");
        assert!(questions.ask("c", "", None));
        let card = questions.card().unwrap();
        assert_eq!((card.line.as_str(), card.more.as_str()), ("Counting the songs…", "2 more artists after this"));

        // Only the one on screen can be answered, and only once.
        assert!(questions.take(card.number + 1).is_none());
        assert_eq!(questions.take(card.number).unwrap().link, "a");
        assert!(questions.take(card.number).is_none(), "a second Yes");
        assert_eq!(questions.card().unwrap().more, "1 more artist after this");

        // Cancelled and pasted again: the count of before is not for this one.
        let second = questions.card().unwrap().number;
        questions.take(second);
        questions.ask("b", "", None);
        heard(&mut questions, second, r#"{"type":"count","releases":9,"songs":90}"#);
        let last = questions.waiting.back().unwrap();
        assert!(last.count.is_none() && last.number != second);
    }

    #[test]
    fn what_the_card_says() {
        let mut questions = Questions::default();
        questions.ask("a", "", None);
        let n = questions.card().unwrap().number;
        heard(&mut questions, n, r#"{"type":"described","url":"a","name":"Daft Punk","detail":"Artist","cover":"c.jpg"}"#);
        let card = questions.card().unwrap();
        assert_eq!((card.name.as_str(), card.cover.as_deref()), ("Daft Punk", Some("c.jpg")));
        assert_eq!(card.line, "Counting the songs…");
        heard(&mut questions, n, r#"{"type":"count","releases":1826,"songs":12345}"#);
        assert_eq!(
            questions.card().unwrap().line,
            "That's 1,826 albums and singles, up to 12,345 songs. Songs that appear twice are \
             downloaded once."
        );
        heard(&mut questions, n, r#"{"type":"count","releases":1,"songs":1}"#);
        assert!(questions.card().unwrap().line.starts_with("That's 1 album or single, up to 1 song."));
        questions.update(n, |q| q.count = None);
        heard(&mut questions, n, r#"{"type":"uncounted"}"#);
        assert_eq!(questions.card().unwrap().line, "");
        heard(&mut questions, n, r#"{"type":"offline"}"#);
        let card = questions.card().unwrap();
        assert!(card.offline && card.line == OFFLINE);
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(1000000), "1,000,000");
    }
}
