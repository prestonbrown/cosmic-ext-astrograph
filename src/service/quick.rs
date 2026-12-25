//! Captures that happen at once, with no selection: every screen in one picture, and the focused window.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::capture::{self, Image, to_rgb};
use crate::compose::{self, Part};
use crate::geometry::PixelRect;

use super::protocol::{Reply, Request};
use super::{OnScreen, Worker, default_screen};

/// A request this soon after the previous one is the same key press: a key held down or pressed twice quickly.
const SAME_PRESS: Duration = Duration::from_millis(600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum What {
    Desktop,
    ActiveWindow,
}

/// Notes that a request arrived. True for a desktop or window request that follows another such request
/// within [`SAME_PRESS`]; the time of every one counts, so a held key makes one picture, not one per repeat.
pub(super) fn arrived(last: &Mutex<Option<Instant>>, request: &Request) -> bool {
    if !matches!(
        request,
        Request::Desktop { .. } | Request::ActiveWindow { .. }
    ) {
        return false;
    }
    let now = Instant::now();
    let mut last = last.lock().unwrap();
    let soon = last.is_some_and(|t| now.duration_since(t) < SAME_PRESS);
    *last = Some(now);
    soon
}

/// Upright RGB for every screen, converted side by side.
fn all_rgb(screens: &[capture::Screen]) -> Result<Vec<Image>, capture::Error> {
    std::thread::scope(|scope| {
        let jobs: Vec<_> = screens
            .iter()
            .map(|s| scope.spawn(|| to_rgb(&s.picture)))
            .collect();
        jobs.into_iter()
            .map(|j| j.join().expect("converting does not panic"))
            .collect()
    })
}

impl Worker {
    pub(super) fn quick(&mut self, what: What, copy: bool) -> Reply {
        let reply = match what {
            What::Desktop => self.desktop(copy),
            What::ActiveWindow => self.active_window(copy),
        };
        // Pressed again while this was running counts as the same press.
        *self.shared.last_quick.lock().unwrap() = Some(Instant::now());
        reply
    }

    fn desktop(&mut self, copy: bool) -> Reply {
        let begun = Instant::now();
        let settings = self.settings();
        let results = match self.deps.screens.screens(settings.show_pointer) {
            Ok(r) => r,
            Err(e) => return self.capture_failed(&e),
        };
        let captured = begun.elapsed();
        let active = self.deps.screens.active_screens();
        let marks: Vec<(&str, bool)> = results
            .iter()
            .map(|(n, r)| (n.as_str(), r.is_ok()))
            .collect();
        let chosen = default_screen(&marks, None, &active).map(|(i, _)| i);
        let mut screens = Vec::new();
        for (name, result) in results {
            match result {
                Ok(s) => screens.push(s),
                Err(e) => {
                    // A picture with a screen missing would pass for the whole desktop.
                    crate::log!("desktop: screen {name} failed: {}", super::capture_code(&e));
                    return self.capture_failed(&e);
                }
            }
        }
        let Some(chosen) = chosen else {
            return self.not_delivered("there is no screen to capture");
        };
        self.taken(&settings);
        let images = match all_rgb(&screens) {
            Ok(i) => i,
            Err(e) => return self.capture_failed(&e),
        };
        let composed = if images.len() == 1 {
            None
        } else {
            let parts: Vec<Part> = images
                .iter()
                .zip(&screens)
                .map(|(image, s)| Part {
                    image,
                    logical: s.logical,
                    scale: s.scale,
                })
                .collect();
            compose::compose(&parts)
        };
        let image = match (composed, images.first()) {
            (Some(c), _) => c,
            (None, Some(only)) if images.len() == 1 => only.clone(),
            _ => return self.not_delivered("the screens could not be put together"),
        };
        let composed_at = begun.elapsed();
        let rect = PixelRect::new(0, 0, image.width, image.height);
        let on = OnScreen::from(&screens[chosen]);
        let reply = self.finish((&image).into(), rect, copy, &settings, Some(on));
        crate::log!(
            "desktop {}x{} of {} screens: captured in {} ms, composed in {} ms, done in {} ms",
            image.width,
            image.height,
            screens.len(),
            captured.as_millis(),
            composed_at.as_millis(),
            begun.elapsed().as_millis()
        );
        reply
    }

    fn active_window(&mut self, copy: bool) -> Reply {
        let begun = Instant::now();
        let settings = self.settings();
        if super::deliver::plan(&settings, &self.deps.dirs, copy).copy {
            self.deps.clipboard.prepare();
        }
        let found = match self.deps.screens.active_window(settings.show_pointer) {
            Ok(f) => f,
            Err(e) => return self.capture_failed(&e),
        };
        let Some(window) = found else {
            crate::log!("active window: no window has the focus");
            self.deps.notifier.failure(
                "Nothing to capture",
                "No window has the focus. Click a window, then press the key again.",
            );
            return Reply::Error("no window has the focus".into());
        };
        self.taken(&settings);
        let on = OnScreen {
            name: window.info.screen.clone(),
            scale: window.screen_scale,
            picture_scale: window.scale,
            logical: (
                window.screen.w.round() as i32,
                window.screen.h.round() as i32,
            ),
        };
        let reply = self.window(&window.picture, copy, &settings, Some(on));
        crate::log!("active window: done in {} ms", begun.elapsed().as_millis());
        reply
    }
}
