//! The real screen source: one lazily opened connection to the compositor, opened again after it breaks.

use crate::capture::{Capturer, Error, ScreenResult};

use super::ScreenSource;

#[derive(Default)]
pub struct LiveScreens {
    capturer: Option<Capturer>,
}

impl LiveScreens {
    fn capturer(&mut self) -> Result<&mut Capturer, Error> {
        if self.capturer.is_none() {
            self.capturer = Some(Capturer::connect()?);
        }
        Ok(self.capturer.as_mut().expect("just set"))
    }

    /// Forgets a connection that broke so the next request opens a new one.
    fn drop_if_broken(&mut self, e: &Error) {
        if matches!(
            e,
            Error::Connection(_) | Error::TimedOut | Error::Connect(_)
        ) {
            self.capturer = None;
        }
    }
}

impl ScreenSource for LiveScreens {
    fn screens(&mut self, pointer: bool) -> Result<Vec<ScreenResult>, Error> {
        let result = self.capturer()?.screens(pointer);
        if let Err(e) = &result {
            self.drop_if_broken(e);
        }
        result
    }

    fn active_screen(&mut self) -> Option<String> {
        let windows = self.capturer.as_mut()?.windows().ok()?;
        windows.into_iter().find(|w| w.active).map(|w| w.screen)
    }
}
