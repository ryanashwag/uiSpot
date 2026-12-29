//! The one Windows notification once all downloading is over.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use windows::core::{h, IInspectable, Result, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

use crate::job::{Counts, Stop};
use crate::system;

/// What Windows knows uiSpot's notifications by. Also in installer/uispot.iss,
/// which removes what is kept under it.
const APP_ID: &str = "uiSpot.App";
const GROUP: &str = "uiSpot";

/// How things stood when the last download ended.
#[derive(Default)]
pub struct Over {
    /// Everything since the app last became busy.
    pub counts: Counts,
    /// Downloads that failed before any of their songs were listed.
    pub unlisted: usize,
    /// Why the queue now waits, if it does.
    pub paused: Option<Stop>,
    /// The disk or the folder stopped the last download, with nothing waiting.
    pub stopped: Option<Stop>,
    /// The user stopped the last download.
    pub cancelled: bool,
}

#[derive(PartialEq, Debug)]
pub struct Notice {
    pub title: &'static str,
    pub body: String,
}

/// What to say, if anything. `active`: uiSpot is the window being used.
pub fn notice(over: &Over, enabled: bool, active: bool) -> Option<Notice> {
    if !enabled || active || over.cancelled {
        return None;
    }
    if let Some(stop) = over.paused {
        return Some(Notice { title: "Downloads paused", body: stop.notice().into() });
    }
    if let Some(stop) = over.stopped {
        return Some(Notice { title: "Downloads stopped", body: stop.song().into() });
    }
    Some(Notice { title: "Downloads finished", body: body(&over.counts, over.unlisted) })
}

fn body(counts: &Counts, unlisted: usize) -> String {
    let songs = |n: usize| if n == 1 { "1 song".to_string() } else { format!("{n} songs") };
    let mut parts = Vec::new();
    if counts.saved > 0 {
        parts.push(format!("{} saved", songs(counts.saved)));
    } else if counts.skipped > 0 {
        parts.push(format!("{} already downloaded", songs(counts.skipped)));
    }
    if counts.failed > 0 {
        let failed =
            if parts.is_empty() { songs(counts.failed) } else { counts.failed.to_string() };
        parts.push(format!("{failed} failed"));
    }
    if parts.is_empty() {
        return if unlisted > 0 {
            "Nothing was saved. Open uiSpot to see why.".into()
        } else {
            "No songs were saved.".into()
        };
    }
    if unlisted > 0 {
        let links = if unlisted == 1 { "link" } else { "links" };
        parts.push(format!("{unlisted} {links} could not be downloaded"));
    }
    parts.join(", ")
}

/// Whether it is still to be shown, asked at the last moment.
pub type Wanted = Box<dyn Fn() -> bool + Send>;

/// What the one worker is asked to do, one thing at a time, in order.
enum Task {
    Show { notice: Notice, icon: PathBuf, wanted: Wanted },
    Close(Sender<()>),
}

static WORKER: OnceLock<Sender<Task>> = OnceLock::new();
static CLOSING: AtomicBool = AtomicBool::new(false);

/// Shows it from the worker's thread, as Windows can be slow to answer. A failure
/// only means there is no notification.
pub fn show(notice: Notice, icon: PathBuf, wanted: Wanted) {
    let worker = WORKER.get_or_init(|| {
        let (worker, tasks) = mpsc::channel();
        thread::spawn(move || serve(tasks, &CLOSING, make, send, remove));
        worker
    });
    let _ = worker.send(Task::Show { notice, icon, wanted });
}

/// On closing: takes it back, as a click on it could no longer do anything. Waits
/// a moment for the worker, so that one being shown just now is taken back too.
pub fn withdraw() {
    CLOSING.store(true, Ordering::SeqCst);
    let Some(worker) = WORKER.get() else { return };
    let (done, finished) = mpsc::channel();
    if worker.send(Task::Close(done)).is_ok() {
        let _ = finished.recv_timeout(Duration::from_secs(2));
    }
}

/// The worker. The Windows calls are handed in, so that it can be tested.
fn serve<T>(
    tasks: Receiver<Task>,
    closing: &AtomicBool,
    mut make: impl FnMut(&Notice, &Path) -> Option<T>,
    mut send: impl FnMut(&T) -> bool,
    mut remove: impl FnMut(),
) {
    // Kept, so that a click on it is still heard.
    let mut shown = None;
    for task in tasks {
        match task {
            Task::Show { notice, icon, wanted } => {
                // Making it is slow, so what decides is asked after that.
                let Some(made) = make(&notice, &icon) else { continue };
                if wanted() && !closing.load(Ordering::SeqCst) && send(&made) {
                    shown = Some(made);
                }
            }
            Task::Close(done) => {
                if shown.take().is_some() {
                    remove();
                }
                let _ = done.send(());
            }
        }
    }
}

fn make(notice: &Notice, icon: &Path) -> Option<ToastNotification> {
    toast(notice, icon).map_err(|e| eprintln!("Could not make the notification: {e}")).ok()
}

fn send(toast: &ToastNotification) -> bool {
    let sent = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))
        .and_then(|notifier| notifier.Show(toast));
    sent.map_err(|e| eprintln!("Could not show the notification: {e}")).is_ok()
}

fn remove() {
    let removed = ToastNotificationManager::History()
        .and_then(|history| history.RemoveGroupWithId(h!("uiSpot"), &HSTRING::from(APP_ID)));
    if let Err(e) = removed {
        eprintln!("Could not remove the notification: {e}");
    }
}

fn toast(notice: &Notice, icon: &Path) -> Result<ToastNotification> {
    // Without a package or a Start menu entry of our own making, Windows learns
    // our name and picture from the registry.
    let key = format!(r"Software\Classes\AppUserModelId\{APP_ID}");
    system::set_user_value(&key, "DisplayName", "uiSpot")?;
    if icon.is_file() {
        system::set_user_value(&key, "IconUri", &icon.display().to_string())?;
    }

    let xml = XmlDocument::new()?;
    xml.LoadXml(h!(
        "<toast><visual><binding template=\"ToastGeneric\"><text/><text/></binding></visual>\
         <audio silent=\"true\"/></toast>"
    ))?;
    // Put in as text nodes, so that nothing in them can be read as markup.
    let lines = xml.GetElementsByTagName(h!("text"))?;
    for (i, line) in [notice.title, notice.body.as_str()].into_iter().enumerate() {
        lines.Item(i as u32)?.AppendChild(&xml.CreateTextNode(&HSTRING::from(line))?)?;
    }
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    // The same tag, so that a newer one takes the older one's place.
    toast.SetTag(h!("downloads"))?;
    toast.SetGroup(&HSTRING::from(GROUP))?;
    toast.SetExpiresOnReboot(true)?;
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(|_, _| {
        system::bring_forward();
        Ok(())
    }))?;
    Ok(toast)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over(saved: usize, skipped: usize, failed: usize) -> Over {
        let counts = Counts { saved, skipped, failed, ..Default::default() };
        Over { counts, ..Default::default() }
    }

    fn said(over: &Over) -> String {
        notice(over, true, false).unwrap().body
    }

    #[test]
    fn wording() {
        let done = notice(&over(45, 2, 3), true, false).unwrap();
        assert_eq!((done.title, done.body.as_str()), ("Downloads finished", "45 songs saved, 3 failed"));
        assert_eq!(said(&over(1, 0, 0)), "1 song saved");
        assert_eq!(said(&over(0, 12, 0)), "12 songs already downloaded");
        assert_eq!(said(&over(0, 1, 2)), "1 song already downloaded, 2 failed");
        assert_eq!(said(&over(0, 0, 1)), "1 song failed");
        assert_eq!(said(&over(0, 0, 0)), "No songs were saved.");
        let broken = Over { unlisted: 1, ..Default::default() };
        assert_eq!(said(&broken), "Nothing was saved. Open uiSpot to see why.");
        let some = Over { unlisted: 2, ..over(3, 0, 0) };
        assert_eq!(said(&some), "3 songs saved, 2 links could not be downloaded");
        let why = Some(Stop::Offline);
        let paused = notice(&Over { paused: why, unlisted: 1, ..over(3, 0, 0) }, true, false);
        let paused = paused.unwrap();
        assert_eq!(paused.title, "Downloads paused");
        assert_eq!(
            paused.body,
            "Could not reach Spotify. Check your internet connection, then press Start."
        );
        let full = notice(&Over { paused: Some(Stop::Full), ..over(3, 0, 1) }, true, false).unwrap();
        assert_eq!(
            (full.title, full.body.as_str()),
            ("Downloads paused", "The disk is full. Make some room, then press Start.")
        );
        let full = notice(&Over { stopped: Some(Stop::Full), ..over(3, 0, 1) }, true, false).unwrap();
        assert_eq!(
            (full.title, full.body.as_str()),
            ("Downloads stopped", "The disk is full. Make some room, then press Retry.")
        );
    }

    #[test]
    fn one_at_a_time_and_only_if_still_wanted() {
        let (worker, tasks) = mpsc::channel();
        let closing = std::sync::Arc::new(AtomicBool::new(false));
        let show = |body: &str, wanted: Wanted| {
            let notice = Notice { title: "t", body: body.into() };
            worker.send(Task::Show { notice, icon: PathBuf::new(), wanted }).unwrap();
        };
        show("first", Box::new(|| true));
        show("no longer wanted", Box::new(|| false));
        show("second", Box::new(|| true));
        // uiSpot starts to close while this one is being made.
        let flag = closing.clone();
        show("closing", Box::new(move || {
            flag.store(true, Ordering::SeqCst);
            true
        }));
        let (done, finished) = mpsc::channel();
        worker.send(Task::Close(done)).unwrap();
        drop(worker);

        let log = std::cell::RefCell::new(Vec::new());
        serve(
            tasks,
            &closing,
            |notice, _| Some(notice.body.clone()),
            |body| {
                log.borrow_mut().push(body.clone());
                true
            },
            || log.borrow_mut().push("removed".into()),
        );
        assert_eq!(*log.borrow(), ["first", "second", "removed"]);
        assert!(finished.try_recv().is_ok());
    }

    #[test]
    fn only_when_wanted() {
        let done = over(1, 0, 0);
        assert!(notice(&done, false, false).is_none(), "switched off");
        assert!(notice(&done, true, true).is_none(), "being looked at");
        assert!(notice(&Over { cancelled: true, ..over(1, 0, 0) }, true, false).is_none());
    }
}
