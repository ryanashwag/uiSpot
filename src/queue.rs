//! The downloads that wait their turn. No UI or processes here.

use std::collections::VecDeque;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ask::Questions;
use crate::files;
use crate::import;
use crate::job::{Batch, Stop};
use crate::links;
use crate::view::{QueueRow, QueueView};

/// One link waiting to be downloaded.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Item {
    pub url: String,
    /// The format chosen when it was added.
    pub format: String,
    /// Empty until known.
    pub name: String,
    pub detail: String,
    pub cover: Option<String>,
    /// The user said yes to every song of this artist.
    pub agreed: bool,
    /// The saved list it was picked from, if any.
    pub list: String,
    /// Tells rows apart on screen.
    #[serde(skip)]
    pub id: u64,
    /// Its name has been asked for, with or without success.
    #[serde(skip)]
    pub asked: bool,
}

impl Item {
    /// Its name, or what kind of link it is until that is known.
    pub fn label(&self) -> &str {
        if self.name.is_empty() {
            links::kind(&self.url)
        } else {
            &self.name
        }
    }

    /// The engine run for it. A song from a saved list is only added, like the
    /// songs of a sync, and one from an imported list is found there again.
    pub fn batch(&self) -> Batch {
        let query = match import::is_import(&self.list) {
            true => format!("{}|{}", self.list, self.url),
            false => self.url.clone(),
        };
        let add_only = !self.list.is_empty();
        Batch { agreed: self.agreed, ..Batch::new(vec![query], &self.format, add_only) }
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Saved {
    items: Vec<Item>,
}

#[derive(Default)]
pub struct Queue {
    /// The one being downloaded. Kept in the file until its job ends.
    running: Option<Item>,
    waiting: VecDeque<Item>,
    paused: bool,
    last_id: u64,
    /// The file could not be read or set aside, so it is not written over.
    locked: bool,
}

impl Queue {
    /// Adds items in order, leaving out links that are waiting already.
    /// Returns how many were added.
    pub fn add(&mut self, items: Vec<Item>) -> usize {
        let mut added = 0;
        for item in items {
            if self.waiting.iter().any(|w| w.url == item.url) {
                continue;
            }
            self.push(item);
            added += 1;
        }
        added
    }

    fn push(&mut self, mut item: Item) {
        self.last_id += 1;
        item.id = self.last_id;
        self.waiting.push_back(item);
    }

    /// The next one to download, unless one is running or the queue is paused.
    pub fn take_next(&mut self) -> Option<Item> {
        if self.paused || self.running.is_some() {
            return None;
        }
        self.running = self.waiting.pop_front();
        self.running.clone()
    }

    /// The running job is over. `again`: the link goes back to the front, as
    /// nothing of it was listed. `pause`: the queue waits, rather than every
    /// item failing in turn.
    pub fn finished(&mut self, again: bool, pause: bool) {
        if let Some(item) = self.running.take() {
            if again {
                self.waiting.push_front(item);
            }
        }
        self.paused |= pause && !self.waiting.is_empty();
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    /// True if this link waits for its turn.
    pub fn waits(&self, url: &str) -> bool {
        self.waiting.iter().any(|item| item.url == url)
    }

    /// Takes out a waiting link nobody agreed to, such as a short link that has
    /// turned out to be an artist.
    pub fn take_unagreed(&mut self, url: &str) -> Option<Item> {
        let i = self.waiting.iter().position(|item| item.url == url && !item.agreed)?;
        let item = self.waiting.remove(i);
        self.paused &= !self.waiting.is_empty();
        item
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }

    pub fn remove(&mut self, id: u64) {
        self.waiting.retain(|item| item.id != id);
        self.paused &= !self.waiting.is_empty();
    }

    pub fn clear(&mut self) {
        self.waiting.clear();
        self.paused = false;
    }

    /// The links whose names or pictures are still to be asked for.
    pub fn unknown(&self) -> Vec<String> {
        let wanted = |item: &&Item| (item.name.is_empty() || item.cover.is_none()) && !item.asked;
        self.waiting.iter().filter(wanted).map(|item| item.url.clone()).collect()
    }

    fn with_link<'a>(&'a mut self, url: &'a str) -> impl Iterator<Item = &'a mut Item> {
        self.running.iter_mut().chain(&mut self.waiting).filter(move |item| item.url == url)
    }

    pub fn describe(&mut self, url: &str, name: &str, detail: &str, cover: Option<String>) {
        for item in self.with_link(url) {
            // One that was picked by name only lacks its picture.
            if item.name.is_empty() {
                item.name = name.into();
                item.detail = detail.into();
            }
            item.cover = item.cover.take().or_else(|| cover.clone());
        }
    }

    /// Stops showing that these are being looked up.
    pub fn asked(&mut self, urls: &[String]) {
        for url in urls {
            self.with_link(url).for_each(|item| item.asked = true);
        }
    }

    pub fn view(&self) -> QueueView {
        let row = |item: &Item| {
            let looking = item.name.is_empty() && !item.asked;
            QueueRow {
                id: item.id,
                url: item.url.clone(),
                name: item.label().into(),
                detail: if looking { "Looking up…".into() } else { item.detail.clone() },
                cover: item.cover.clone(),
            }
        };
        QueueView {
            items: self.waiting.iter().map(row).collect(),
            paused: self.paused,
            running: self.running.as_ref().map(|item| item.url.clone()),
        }
    }

    /// The one being downloaded.
    pub fn running(&self) -> Option<&Item> {
        self.running.as_ref()
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        if self.locked {
            return Err(std::io::Error::other("the old queue file could not be read"));
        }
        let items = self.running.iter().chain(&self.waiting).cloned().collect();
        files::store(file, &Saved { items })
    }

    /// What was waiting when the app closed, paused. `formats` are the ones
    /// there are; the first stands in for any other.
    pub fn load(file: &Path, formats: &[&str]) -> Queue {
        let mut queue = Queue::default();
        let (saved, safe): (Saved, bool) = files::load(file);
        queue.locked = !safe;
        let items = saved.items.into_iter().filter_map(|mut item| {
            // Only a plain link, whatever the file says.
            if links::canonical(&item.url).ok()? != item.url {
                return None;
            }
            if !formats.contains(&item.format.as_str()) {
                item.format = formats[0].into();
            }
            // An artist link from before the question was accepted then.
            item.agreed |= links::kind(&item.url) == "Artist";
            Some(item)
        });
        // Repeats too: the running link may have been asked for again.
        items.for_each(|item| queue.push(item));
        queue.paused = !queue.waiting.is_empty();
        queue
    }
}

/// What an answer about an artist comes to.
#[derive(PartialEq, Debug)]
pub enum Answered {
    /// It is not the question on the screen any more, or the app is closing.
    Late,
    No,
    /// Yes, but that artist is in the queue already.
    Waiting,
    Yes(Item),
}

/// Whose turn it is: the one job that may run, and what waits behind it. Every
/// start, end, cancel and close is decided here, behind one lock.
#[derive(Default)]
pub struct Turns {
    pub queue: Queue,
    /// Artists to be asked about before anything of theirs is downloaded.
    pub asks: Questions,
    /// Counts jobs, so that a late Cancel or ending cannot touch a newer one.
    job: u64,
    busy: bool,
    closing: bool,
}

impl Turns {
    pub fn new(queue: Queue) -> Self {
        Turns { queue, ..Default::default() }
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    pub fn closing(&self) -> bool {
        self.closing
    }

    /// Takes the turn for a job. Its number, or None if it may not start.
    pub fn claim(&mut self) -> Option<u64> {
        if self.busy || self.closing {
            return None;
        }
        self.busy = true;
        self.job += 1;
        Some(self.job)
    }

    /// Takes the turn for the next one in the queue, if it may start.
    pub fn next(&mut self) -> Option<(u64, Item)> {
        if self.busy || self.closing {
            return None;
        }
        let item = self.queue.take_next()?;
        Some((self.claim()?, item))
    }

    /// True if `job` is the one running now.
    pub fn is_current(&self, job: u64) -> bool {
        self.busy && !self.closing && job == self.job
    }

    /// Ends `job`, which was stopped by `stop` if anything, `listed` if its songs
    /// are on the screen. None if nothing is to be done: the app is closing,
    /// which leaves the running link in the queue file to come back. Otherwise
    /// true if the queue now waits because of `stop`.
    pub fn end(&mut self, job: u64, stop: Option<Stop>, listed: bool) -> Option<bool> {
        if !self.is_current(job) {
            return None;
        }
        self.busy = false;
        let queued = self.queue.running.is_some();
        // Songs that are listed stay as rows to retry. Without any, the link
        // comes back.
        let again = queued && stop.is_some() && !listed;
        // Without internet only the queue's own downloads make it wait; a disk
        // or folder that cannot be written to would fail whatever comes next.
        let pause = stop.is_some_and(|stop| stop != Stop::Offline || queued);
        self.queue.finished(again, pause);
        Some(pause && self.queue.paused())
    }

    /// True if nothing has started since `job`, which has ended, and the app
    /// is not closing.
    pub fn quiet_since(&self, job: u64) -> bool {
        !self.busy && !self.closing && job == self.job
    }

    pub fn close(&mut self) {
        self.closing = true;
    }

    /// Takes the answer to question `number` about an artist, once.
    pub fn answer(&mut self, number: u64, yes: bool, format: &str) -> Answered {
        if self.closing {
            return Answered::Late;
        }
        let Some(question) = self.asks.take(number) else { return Answered::Late };
        if !yes {
            return Answered::No;
        }
        if self.queue.waits(&question.link) {
            return Answered::Waiting;
        }
        Answered::Yes(Item {
            url: question.link,
            format: format.into(),
            name: question.name,
            detail: "Artist".into(),
            cover: question.cover,
            agreed: true,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORMATS: [&str; 2] = ["mp3", "flac"];

    fn item(id: &str) -> Item {
        let url = format!("https://open.spotify.com/track/{id}");
        Item { url, format: "flac".into(), ..Default::default() }
    }

    fn urls(queue: &Queue) -> Vec<String> {
        queue.waiting.iter().map(|i| i.url.rsplit('/').next().unwrap().to_string()).collect()
    }

    #[test]
    fn a_song_from_a_list_is_only_added() {
        let song = item("a");
        assert_eq!(song.batch(), Batch::new(vec![song.url.clone()], "flac", false));
        let linked = Item { list: "https://open.spotify.com/playlist/p".into(), ..song.clone() };
        assert_eq!(linked.batch(), Batch::new(vec![song.url.clone()], "flac", true));
        let list = "uispot:import:0123456789abcdef";
        let imported = Item { list: list.into(), ..song.clone() };
        assert_eq!(imported.batch().queries, [format!("{list}|{}", song.url)]);

        let mut queue = Queue::default();
        queue.add(vec![imported, item("b")]);
        queue.take_next();
        let view = queue.view();
        assert_eq!((view.running, view.items.len()), (Some(song.url), 1));
    }

    #[test]
    fn one_at_a_time_in_order_without_repeats() {
        let mut queue = Queue::default();
        assert_eq!(queue.add(vec![item("a"), item("b"), item("a")]), 2);
        assert_eq!(queue.add(vec![item("b"), item("c")]), 1);
        assert_eq!(queue.take_next().unwrap().url, item("a").url);
        assert!(queue.take_next().is_none(), "one is running");
        // The running one is not waiting, so it may be asked for again.
        assert_eq!(queue.add(vec![item("a")]), 1);
        queue.finished(false, false);
        assert_eq!(queue.take_next().unwrap().url, item("b").url);
        assert_eq!(urls(&queue), ["c", "a"]);
    }

    #[test]
    fn without_internet_it_goes_back_and_waits() {
        let mut queue = Queue::default();
        queue.add(vec![item("a"), item("b")]);
        queue.take_next();
        queue.finished(true, true);
        assert_eq!(urls(&queue), ["a", "b"]);
        assert!(queue.view().paused && queue.take_next().is_none());
        queue.resume();
        assert_eq!(queue.take_next().unwrap().url, item("a").url);
    }

    #[test]
    fn removing_and_clearing() {
        let mut queue = Queue::default();
        queue.add(vec![item("a"), item("b")]);
        queue.paused = true;
        queue.remove(queue.waiting[0].id);
        assert_eq!(urls(&queue), ["b"]);
        assert!(queue.paused);
        queue.remove(queue.waiting[0].id);
        assert!(queue.waiting.is_empty() && !queue.paused);
        queue.add(vec![item("c")]);
        queue.paused = true;
        queue.clear();
        assert!(queue.waiting.is_empty() && !queue.paused);
    }

    #[test]
    fn names_stand_in_until_they_are_known() {
        let mut queue = Queue::default();
        queue.add(vec![item("a"), item("b")]);
        let rows = queue.view().items;
        assert_eq!((rows[0].name.as_str(), rows[0].detail.as_str()), ("Song", "Looking up…"));
        assert_eq!(queue.unknown().len(), 2);
        queue.describe(&item("a").url, "Halo", "Someone", Some("c.jpg".into()));
        queue.asked(&[item("a").url, item("b").url]);
        assert!(queue.unknown().is_empty());
        let rows = queue.view().items;
        assert_eq!((rows[0].name.as_str(), rows[0].detail.as_str()), ("Halo", "Someone"));
        assert_eq!((rows[1].name.as_str(), rows[1].detail.as_str()), ("Song", ""));

        // Picked by name before its picture came: only that is taken over.
        queue.add(vec![Item { name: "Halo".into(), detail: "Beyoncé".into(), ..item("c") }]);
        assert_eq!(queue.unknown(), [item("c").url]);
        queue.describe(&item("c").url, "Other", "Other", Some("c.jpg".into()));
        let row = queue.view().items.pop().unwrap();
        assert_eq!((row.name.as_str(), row.detail.as_str()), ("Halo", "Beyoncé"));
        assert_eq!(row.cover.as_deref(), Some("c.jpg"));
        assert!(queue.unknown().is_empty());
    }

    #[test]
    fn an_artist_waiting_from_before_was_agreed_to() {
        let dir = std::env::temp_dir().join(format!("uispot-agreed-{}", std::process::id()));
        let file = dir.join("queue.json");
        let old = r#"{"items":[{"url":"https://open.spotify.com/artist/a"},
            {"url":"https://spotify.link/b"},{"url":"https://open.spotify.com/track/c"}]}"#;
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&file, old).unwrap();
        let mut queue = Queue::load(&file, &FORMATS);
        let agreed: Vec<bool> = queue.waiting.iter().map(|item| item.agreed).collect();
        assert_eq!(agreed, [true, false, false]);
        // It is written down, so it holds after the next restart.
        queue.save(&file).unwrap();
        assert!(Queue::load(&file, &FORMATS).waiting[0].agreed);
        // Only a link nobody agreed to is taken out again.
        assert!(queue.take_unagreed("https://open.spotify.com/artist/a").is_none());
        assert!(queue.take_unagreed("https://spotify.link/b").is_some());
        assert_eq!(queue.waiting.len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn one_job_at_a_time_and_late_calls_miss() {
        let mut turns = Turns::default();
        turns.queue.add(vec![item("a"), item("b")]);
        let (first, _) = turns.next().unwrap();
        assert!(turns.next().is_none() && turns.claim().is_none());
        assert_eq!(turns.end(first, None, true), Some(false));
        let (second, taken) = turns.next().unwrap();
        assert_eq!(taken.url, item("b").url);
        // A Cancel or ending meant for the first one.
        assert!(!turns.is_current(first) && turns.end(first, None, true).is_none());
        assert!(turns.busy() && turns.is_current(second));

        // Closing: the running link stays, and nothing starts again.
        turns.close();
        assert!(turns.end(second, None, true).is_none() && turns.claim().is_none());
        assert_eq!(turns.queue.running.as_ref().unwrap().url, item("b").url);
    }

    #[test]
    fn a_full_disk_or_lost_folder_pauses_the_queue() {
        let start = |turns: &mut Turns| {
            turns.queue.add(vec![item("a"), item("b")]);
            turns.next().unwrap().0
        };
        // Its songs are listed: they stay as rows to retry, and the rest waits.
        let mut turns = Turns::default();
        let job = start(&mut turns);
        assert_eq!(turns.end(job, Some(Stop::Full), true), Some(true));
        assert_eq!(urls(&turns.queue), ["b"]);
        assert!(turns.next().is_none(), "paused");

        // Nothing was listed, as the folder could not be reached: the link waits too.
        for stop in [Stop::Unreachable, Stop::Denied, Stop::Full] {
            let mut turns = Turns::default();
            let job = start(&mut turns);
            assert_eq!(turns.end(job, Some(stop), false), Some(true));
            assert_eq!(urls(&turns.queue), ["a", "b"]);
        }

        // A retry, which is not from the queue, also makes what waits stop.
        let mut turns = Turns::default();
        let job = turns.claim().unwrap();
        turns.queue.add(vec![item("a")]);
        assert_eq!(turns.end(job, Some(Stop::Full), true), Some(true));
        // But without internet it does not, as before.
        let mut turns = Turns::default();
        let job = turns.claim().unwrap();
        turns.queue.add(vec![item("a")]);
        assert_eq!(turns.end(job, Some(Stop::Offline), true), Some(false));
        assert!(turns.next().is_some());

        // Without internet nothing of a queued link is listed: it comes back.
        let mut turns = Turns::default();
        let job = start(&mut turns);
        assert_eq!(turns.end(job, Some(Stop::Offline), false), Some(true));
        assert_eq!(urls(&turns.queue), ["a", "b"]);

        // Nothing waits, so nothing is paused.
        let mut turns = Turns::default();
        turns.queue.add(vec![item("a")]);
        let job = turns.next().unwrap().0;
        assert_eq!(turns.end(job, Some(Stop::Full), true), Some(false));
        assert!(!turns.queue.paused());
    }

    #[test]
    fn an_answer_about_an_artist_counts_once() {
        let mut turns = Turns::default();
        let number = |turns: &Turns| turns.asks.current().unwrap().number;
        turns.asks.ask("a", "Bee", None);
        turns.asks.ask("b", "", None);
        let first = number(&turns);
        // While something downloads it waits its turn like any link.
        turns.queue.add(vec![item("x")]);
        turns.next().unwrap();
        let Answered::Yes(item) = turns.answer(first, true, "opus") else { panic!() };
        assert_eq!((item.url.as_str(), item.name.as_str(), item.format.as_str()), ("a", "Bee", "opus"));
        assert!(item.agreed);
        turns.queue.add(vec![item]);
        assert!(turns.next().is_none() && turns.queue.waits("a"));
        // The same button again says nothing about the artist after it.
        assert_eq!(turns.answer(first, true, "mp3"), Answered::Late);
        assert_eq!(number(&turns), first + 1);
        assert_eq!(turns.answer(first + 1, false, "mp3"), Answered::No);
        assert!(!turns.queue.waits("b"));

        turns.asks.ask("a", "", None);
        assert_eq!(turns.answer(number(&turns), true, "mp3"), Answered::Waiting);
        turns.asks.ask("c", "", None);
        turns.close();
        assert_eq!(turns.answer(number(&turns), true, "mp3"), Answered::Late);
    }

    #[test]
    fn something_added_as_the_last_job_ends() {
        // Just before: it starts at once, so the app never became idle.
        let mut turns = Turns::default();
        turns.queue.add(vec![item("a")]);
        let (first, _) = turns.next().unwrap();
        turns.queue.add(vec![item("b")]);
        assert!(turns.end(first, None, true).is_some());
        assert!(turns.next().is_some() && !turns.quiet_since(first));

        // Just after: the end was summed up, but is no longer worth telling.
        let mut turns = Turns::default();
        turns.queue.add(vec![item("a")]);
        let (first, _) = turns.next().unwrap();
        assert!(turns.end(first, None, true).is_some() && turns.next().is_none());
        assert!(turns.quiet_since(first));
        turns.queue.add(vec![item("b")]);
        turns.next().unwrap();
        assert!(!turns.quiet_since(first));

        turns.close();
        assert!(!turns.quiet_since(2));
    }

    #[test]
    fn ending_cancel_and_close_arriving_together() {
        use std::sync::{Barrier, Mutex};
        for round in 0..200 {
            let turns = Mutex::new(Turns::default());
            turns.lock().unwrap().queue.add(vec![item("a"), item("b")]);
            let (first, _) = turns.lock().unwrap().next().unwrap();
            let barrier = Barrier::new(3);
            let started = std::thread::scope(|scope| {
                // The job ends and the next one starts, in one step.
                let end = scope.spawn(|| {
                    barrier.wait();
                    let mut turns = turns.lock().unwrap();
                    turns.end(first, None, true).and_then(|_| turns.next()).map(|(n, _)| n)
                });
                let cancel = scope.spawn(|| {
                    barrier.wait();
                    turns.lock().unwrap().is_current(first)
                });
                scope.spawn(|| {
                    barrier.wait();
                    if round % 2 == 0 {
                        std::thread::yield_now();
                    }
                    turns.lock().unwrap().close();
                });
                cancel.join().unwrap();
                end.join().unwrap()
            });
            let turns = turns.lock().unwrap();
            // Either the next one had started before closing, or the first
            // link is still there to come back.
            match started {
                Some(second) => assert!(second != first && !turns.is_current(first)),
                None => assert_eq!(turns.queue.running.as_ref().unwrap().url, item("a").url),
            }
        }
    }

    #[test]
    fn a_late_name_does_not_bring_an_item_back() {
        let mut queue = Queue::default();
        queue.add(vec![item("a"), item("b")]);
        queue.remove(queue.waiting[0].id);
        queue.describe(&item("a").url, "Halo", "Someone", None);
        queue.asked(&[item("a").url]);
        assert_eq!(urls(&queue), ["b"]);
        queue.clear();
        queue.describe(&item("b").url, "Bee", "Someone", None);
        assert!(queue.waiting.is_empty());
    }

    #[test]
    fn survives_a_restart_and_damage() {
        let dir = std::env::temp_dir().join(format!("uispot-queue-{}", std::process::id()));
        let file = dir.join("queue.json");
        assert!(Queue::load(&file, &FORMATS).waiting.is_empty());

        let mut queue = Queue::default();
        queue.add(vec![item("a"), item("b"), item("c")]);
        queue.describe(&item("b").url, "Bee", "Someone", None);
        queue.take_next();
        queue.save(&file).unwrap();
        queue.save(&file).unwrap();

        // The one that was running comes back first, and nothing starts.
        let mut back = Queue::load(&file, &FORMATS);
        assert_eq!(urls(&back), ["a", "b", "c"]);
        assert!(back.view().paused && back.take_next().is_none());
        assert_eq!(back.waiting[1].name, "Bee");
        assert_eq!(back.waiting[0].format, "flac");

        // Asked for again while it runs, perhaps in another format: both come back.
        queue.add(vec![Item { format: "mp3".into(), ..item("a") }]);
        queue.save(&file).unwrap();
        let back = Queue::load(&file, &FORMATS);
        assert_eq!(urls(&back), ["a", "b", "c", "a"]);
        assert_eq!(back.waiting[3].format, "mp3");
        queue.remove(queue.waiting[2].id);

        // A finished one is gone from the file.
        queue.finished(false, false);
        queue.save(&file).unwrap();
        assert_eq!(urls(&Queue::load(&file, &FORMATS)), ["b", "c"]);

        // Only plain links and known formats are taken from the file.
        let edited = r#"{"items":[{"url":"some song"},{"url":"https://youtu.be/x"},
            {"url":"https://open.spotify.com/track/d","format":"exe"}]}"#;
        std::fs::write(&file, edited).unwrap();
        let back = Queue::load(&file, &FORMATS);
        assert_eq!((urls(&back), back.waiting[0].format.as_str()), (vec!["d".to_string()], "mp3"));

        std::fs::write(&file, "{not json").unwrap();
        assert!(Queue::load(&file, &FORMATS).waiting.is_empty());
        assert!(dir.join("queue.damaged.json").exists() && !file.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
