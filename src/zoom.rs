//! "Interface size": draws everything larger than Windows' own scaling would.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use slint::platform::WindowEvent;
use slint::winit_030::winit::dpi::{PhysicalPosition, PhysicalSize};
use slint::winit_030::winit::event::WindowEvent as WinitEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::ComponentHandle;

use crate::AppWindow;

/// Percentages, in the order of the list in ui/settings.slint.
pub const SCALES: [u32; 5] = [100, 125, 150, 175, 200];
/// The smallest the window may be, in the app's own pixels. As in ui/app.slint.
const MIN: (f32, f32) = (760.0, 540.0);
/// Room left for the taskbar, title bar and borders, in Windows' own pixels.
const CHROME: (f32, f32) = (16.0, 88.0);

/// Where a percentage is in the list; 100% if it is not one of them.
pub fn index_of(percent: u32) -> usize {
    SCALES.iter().position(|s| *s == percent).unwrap_or(0)
}

pub fn percent(index: i32) -> u32 {
    SCALES.get(index.max(0) as usize).copied().unwrap_or(100)
}

/// A length that fits the screen: `wanted`, or less if the screen is too small.
fn fit(wanted: f32, screen: f32) -> f32 {
    wanted.min(screen).max(0.0)
}

#[derive(Clone)]
pub struct Zoom(Rc<Cell<f32>>);

impl Zoom {
    /// Keeps the chosen size when Windows changes its own scale, and applies it
    /// once the window exists.
    pub fn start(ui: &AppWindow, percent: u32) -> Self {
        let zoom = Zoom(Rc::new(Cell::new(1.0)));
        ui.window().on_winit_window_event({
            let (weak, zoom) = (ui.as_weak(), zoom.clone());
            move |window, event| match event {
                // Moved to a screen with another scale.
                WinitEvent::ScaleFactorChanged { scale_factor, .. } => {
                    let total = *scale_factor as f32 * zoom.0.get();
                    let _ = window.dispatch_event_with_result(WindowEvent::ScaleFactorChanged {
                        scale_factor: total,
                    });
                    // The smallest size is kept in screen pixels, which have just
                    // changed. Set again once Windows has finished the move.
                    let weak = weak.clone();
                    slint::Timer::single_shot(Duration::ZERO, move || {
                        let Some(ui) = weak.upgrade() else { return };
                        ui.window().with_winit_window(|winit| {
                            let total = ui.window().scale_factor();
                            winit.set_min_inner_size(Some(PhysicalSize::new(
                                ui.get_fit_width() * total,
                                ui.get_fit_height() * total,
                            )));
                        });
                    });
                    EventResult::PreventDefault
                }
                _ => EventResult::Propagate,
            }
        });
        let (weak, later) = (ui.as_weak(), zoom.clone());
        let _ = slint::spawn_local(async move {
            let Some(ui) = weak.upgrade() else { return };
            if ui.window().winit_window().await.is_ok() {
                // After Slint has given the new window its own first size.
                let weak = ui.as_weak();
                slint::Timer::single_shot(Duration::from_millis(30), move || {
                    if let Some(ui) = weak.upgrade() {
                        later.set(&ui, percent);
                    }
                });
            }
        });
        zoom
    }

    /// Redraws at `percent`, growing or shrinking the window with it as far as
    /// the screen allows.
    pub fn set(&self, ui: &AppWindow, percent: u32) {
        let old = self.0.replace(percent as f32 / 100.0);
        let new = self.0.get();
        let window = ui.window();
        window.with_winit_window(|winit| {
            let system = winit.scale_factor() as f32;
            let total = system * new;
            let screen = winit.current_monitor().map(|m| (m.position(), m.size()));
            let room = screen.map_or((f32::MAX, f32::MAX), |(_, size)| {
                (
                    size.width as f32 - CHROME.0 * system,
                    size.height as f32 - CHROME.1 * system,
                )
            });
            let before = winit.inner_size();
            // The smallest window has to fit every screen it may be dragged to.
            let least = winit.available_monitors().map(|m| m.size()).fold(room, |least, size| {
                (
                    least.0.min(size.width as f32 - CHROME.0 * system),
                    least.1.min(size.height as f32 - CHROME.1 * system),
                )
            });

            let _ = window
                .dispatch_event_with_result(WindowEvent::ScaleFactorChanged { scale_factor: total });

            let min = (fit(MIN.0, least.0 / total), fit(MIN.1, least.1 / total));
            ui.set_fit_width(min.0);
            ui.set_fit_height(min.1);
            winit.set_min_inner_size(Some(PhysicalSize::new(min.0 * total, min.1 * total)));

            // A maximized or minimized window keeps its size.
            let mut size = before;
            if !winit.is_maximized() && !window.is_minimized() {
                let grow = new / old;
                size = PhysicalSize::new(
                    fit(before.width as f32 * grow, room.0).max(min.0 * total) as u32,
                    fit(before.height as f32 * grow, room.1).max(min.1 * total) as u32,
                );
                let _ = winit.request_inner_size(size);
                // Stay on the screen it was on.
                if let (Some((corner, screen)), Ok(at)) = (screen, winit.outer_position()) {
                    let keep = |at: i32, start: i32, screen: u32, length: f32| {
                        at.min(start + screen as i32 - length as i32).max(start)
                    };
                    let x = keep(at.x, corner.x, screen.width, size.width as f32 + CHROME.0 * system);
                    let y = keep(at.y, corner.y, screen.height, size.height as f32 + CHROME.1 * system);
                    if (x, y) != (at.x, at.y) {
                        winit.set_outer_position(PhysicalPosition::new(x, y));
                    }
                }
            }
            if size.width > 0 && size.height > 0 {
                let _ = window.dispatch_event_with_result(WindowEvent::Resized {
                    size: slint::PhysicalSize::new(size.width, size.height).to_logical(total),
                });
            }
            window.request_redraw();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_match() {
        assert_eq!(percent(index_of(150) as i32), 150);
        assert_eq!(percent(index_of(130) as i32), 100);
        assert_eq!(percent(99), 100);
    }

    #[test]
    fn never_larger_than_the_screen() {
        assert_eq!(fit(540.0, 496.0), 496.0);
        assert_eq!(fit(540.0, 900.0), 540.0);
    }
}
