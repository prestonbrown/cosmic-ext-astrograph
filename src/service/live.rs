//! The real screen source: whole-screen captures and the focused window's screen, answered by the overlay's
//! thread. That thread reads the compositor's events as they arrive, so the window list is current when a request
//! comes in, and there is one connection to the compositor, not two.

use std::sync::Arc;

use crate::capture::{ActiveScreens, ActiveWindow, Error, ScreenResult};
use crate::overlay::OverlaySelector;

use super::ScreenSource;

pub struct LiveScreens {
    overlay: Arc<OverlaySelector>,
}

impl LiveScreens {
    pub fn new(overlay: Arc<OverlaySelector>) -> LiveScreens {
        LiveScreens { overlay }
    }
}

impl ScreenSource for LiveScreens {
    fn screens(&mut self, pointer: bool) -> Result<Vec<ScreenResult>, Error> {
        self.overlay.screens(pointer)
    }

    fn active_screens(&mut self) -> ActiveScreens {
        self.overlay.active_screens()
    }

    fn active_window(&mut self, pointer: bool) -> Result<Option<ActiveWindow>, Error> {
        self.overlay.active_window(pointer)
    }
}
