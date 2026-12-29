//! The progress on uiSpot's taskbar button.

use std::sync::Mutex;

use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::WebviewWindow;

use crate::view::View;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Bar {
    #[default]
    Off,
    /// Working, with nothing to measure yet.
    Unknown,
    At(u8),
    /// Yellow: waiting for the user, for internet or room on the disk.
    Paused,
}

/// What the bar depends on, as last sent to the window.
#[derive(Default)]
pub struct Shown {
    busy: bool,
    /// The songs of the running job are known.
    listed: bool,
    progress: f32,
    /// The queue was paused for want of internet, disk space or the save folder,
    /// and nothing has started since.
    stopped: bool,
    pub paused: bool,
}

impl Shown {
    pub fn view(&mut self, view: &View) {
        self.busy = view.busy;
        self.listed = !view.summary.is_empty();
        self.progress = view.progress;
        self.stopped = view.stopped;
    }

    /// The same as the bar in the window, while that one is there.
    pub fn bar(&self) -> Bar {
        match (self.busy, self.listed) {
            (true, false) => Bar::Unknown,
            (true, true) => Bar::At((self.progress.clamp(0.0, 1.0) * 100.0) as u8),
            _ if self.stopped && self.paused => Bar::Paused,
            _ => Bar::Off,
        }
    }
}

/// What the button shows now, and whether the app is closing.
#[derive(Default)]
pub struct Taskbar(Mutex<(Bar, bool)>);

impl Taskbar {
    /// Only changes are passed on to Windows.
    pub fn show(&self, window: Option<WebviewWindow>, bar: Bar) {
        let mut state = self.0.lock().unwrap();
        if !state.1 && state.0 != bar {
            state.0 = bar;
            draw(window, bar);
        }
    }

    /// Removes it for good, so that no late change brings it back.
    pub fn close(&self, window: Option<WebviewWindow>) {
        let mut state = self.0.lock().unwrap();
        if state.0 != Bar::Off {
            draw(window, Bar::Off);
        }
        *state = (Bar::Off, true);
    }
}

fn draw(window: Option<WebviewWindow>, bar: Bar) {
    let Some(window) = window else { return };
    // A value sent with "none" would bring the bar back.
    let (status, progress) = match bar {
        Bar::Off => (ProgressBarStatus::None, None),
        Bar::Unknown => (ProgressBarStatus::Indeterminate, None),
        Bar::At(percent) => (ProgressBarStatus::Normal, Some(percent.into())),
        Bar::Paused => (ProgressBarStatus::Paused, Some(100)),
    };
    let _ = window.set_progress_bar(ProgressBarState { status: Some(status), progress });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_window() {
        let mut shown = Shown::default();
        assert_eq!(shown.bar(), Bar::Off);
        let mut view = View { busy: true, ..Default::default() };
        shown.view(&view);
        assert_eq!(shown.bar(), Bar::Unknown);
        view.summary = "1 of 4".into();
        view.progress = 0.256;
        shown.view(&view);
        assert_eq!(shown.bar(), Bar::At(25));

        // Paused without internet: yellow. Paused since the last time: nothing.
        view.busy = false;
        shown.view(&view);
        shown.paused = true;
        assert_eq!(shown.bar(), Bar::Off);
        view.stopped = true;
        shown.view(&view);
        assert_eq!(shown.bar(), Bar::Paused);
        // The queue was cleared.
        shown.paused = false;
        assert_eq!(shown.bar(), Bar::Off);
    }

    #[test]
    fn nothing_comes_back_after_closing() {
        let bar = Taskbar::default();
        bar.show(None, Bar::At(5));
        bar.close(None);
        bar.show(None, Bar::At(6));
        assert_eq!(*bar.0.lock().unwrap(), (Bar::Off, true));
    }
}
