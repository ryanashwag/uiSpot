//! "Interface size": draws everything larger than Windows' own scaling would.

use tauri::{LogicalSize, PhysicalPosition, PhysicalSize, WebviewWindow};

/// Percentages offered in Settings.
pub const SCALES: [u32; 5] = [100, 125, 150, 175, 200];
/// The smallest the window may be, in the app's own pixels. As in tauri.conf.json.
const MIN: (f64, f64) = (760.0, 540.0);
/// Room left for the taskbar, title bar and borders, in Windows' own pixels.
const CHROME: (f64, f64) = (16.0, 88.0);

/// The percentage, or 100 if it is not one that is offered.
pub fn valid(percent: u32) -> u32 {
    if SCALES.contains(&percent) {
        percent
    } else {
        100
    }
}

/// A length that fits the screen: `wanted`, or less if the screen is too small.
fn fit(wanted: f64, screen: f64) -> f64 {
    wanted.min(screen).max(0.0)
}

/// Redraws at `percent`, growing or shrinking the window from `old` percent as
/// far as the screen allows.
pub fn set(window: &WebviewWindow, old: u32, percent: u32) {
    let new = f64::from(percent) / 100.0;
    let _ = window.set_zoom(new);
    let Ok(system) = window.scale_factor() else { return };
    let Ok(Some(screen)) = window.current_monitor() else { return };
    let room = (
        f64::from(screen.size().width) - CHROME.0 * system,
        f64::from(screen.size().height) - CHROME.1 * system,
    );
    let min = (fit(MIN.0 * new, room.0 / system), fit(MIN.1 * new, room.1 / system));
    let _ = window.set_min_size(Some(LogicalSize::new(min.0, min.1)));

    // A maximized or minimized window keeps its size.
    if window.is_maximized().unwrap_or(false) || window.is_minimized().unwrap_or(false) {
        return;
    }
    let Ok(before) = window.inner_size() else { return };
    let grow = new / (f64::from(old) / 100.0);
    let size = (
        fit(f64::from(before.width) * grow, room.0).max(min.0 * system),
        fit(f64::from(before.height) * grow, room.1).max(min.1 * system),
    );
    let _ = window.set_size(PhysicalSize::new(size.0 as u32, size.1 as u32));
    // Stay on the screen it was on.
    if let Ok(at) = window.outer_position() {
        let keep = |at: i32, start: i32, screen: u32, length: f64| {
            at.min(start + screen as i32 - length as i32).max(start)
        };
        let x = keep(at.x, screen.position().x, screen.size().width, size.0 + CHROME.0 * system);
        let y = keep(at.y, screen.position().y, screen.size().height, size.1 + CHROME.1 * system);
        if (x, y) != (at.x, at.y) {
            let _ = window.set_position(PhysicalPosition::new(x, y));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_offered_sizes() {
        assert_eq!(valid(150), 150);
        assert_eq!(valid(130), 100);
    }

    #[test]
    fn never_larger_than_the_screen() {
        assert_eq!(fit(540.0, 496.0), 496.0);
        assert_eq!(fit(540.0, 900.0), 540.0);
    }
}
