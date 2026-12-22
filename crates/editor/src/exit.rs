//! When the window may end the process.

/// Counts the clipboard hand-overs still running, so the process ends only after the last one has answered.
#[derive(Debug, Default)]
pub struct ExitGate {
    handing: u32,
    asked: bool,
}

impl ExitGate {
    pub fn hand_started(&mut self) {
        self.handing += 1;
    }

    /// The window wants to close. True when it can end now.
    pub fn ask(&mut self) -> bool {
        self.asked = true;
        self.handing == 0
    }

    /// A hand-over answered.
    pub fn hand_done(&mut self) {
        self.handing = self.handing.saturating_sub(1);
    }

    /// True when a close is waiting and nothing holds it back any more.
    pub fn ready(&self) -> bool {
        self.asked && self.handing == 0
    }

    pub fn asked(&self) -> bool {
        self.asked
    }

    /// The window stays open after all.
    pub fn call_off(&mut self) {
        self.asked = false;
    }
}

/// Ends the process. Closing the toolkit's event loop instead frees the Wayland connection while the toolkit's own
/// Wayland thread may still be destroying its popups and cursors on it, which crashes.
pub fn leave() -> ! {
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_nothing_running_the_window_ends_at_once() {
        assert!(ExitGate::default().ask());
    }

    #[test]
    fn a_close_waits_for_every_running_hand_over() {
        let mut c = ExitGate::default();
        c.hand_started();
        c.hand_started();
        assert!(!c.ask());
        c.hand_done();
        assert!(!c.ready());
        c.hand_done();
        assert!(c.ready());
    }

    #[test]
    fn a_finished_hand_over_alone_does_not_close() {
        let mut c = ExitGate::default();
        c.hand_started();
        c.hand_done();
        assert!(!c.ready());
    }

    #[test]
    fn a_called_off_close_stays_off() {
        let mut c = ExitGate::default();
        c.hand_started();
        assert!(!c.ask());
        c.call_off();
        c.hand_done();
        assert!(!c.ready());
    }
}
