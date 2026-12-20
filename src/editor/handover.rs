//! Where a picture goes when the editor copies or saves it, so it stays on the clipboard after the window closes and
//! never leaves the unredacted original there.
//!
//! The resident service keeps pictures on the clipboard for the user. Without it the editor's own copy lasts only
//! while its window is open. When a save with a redaction cannot place the saved picture anywhere, whatever the
//! clipboard still holds of the file as it was before the save is emptied.

/// The places a picture can go. Real ones are in the editor program; tests script them.
pub trait Holders {
    /// Asks the running service to keep `png` on the clipboard.
    fn service_hold(&self, png: &[u8]) -> Result<(), String>;
    /// Serves `png` from this process until it exits or the clipboard changes.
    fn local_set(&self, png: &[u8]) -> Result<(), String>;
    /// Empties the clipboard if it holds exactly the picture with this digest. Whether it was emptied.
    fn clear_matching(&self, digest: u64) -> Result<bool, String>;
}

#[derive(Debug, PartialEq, Eq)]
pub struct Handover<'a> {
    /// The picture to keep on the clipboard; `None` when nothing was saved or copied.
    pub png: Option<&'a [u8]>,
    /// The window stays open, so serving the picture itself works when the service does not.
    pub window_stays: bool,
    /// A save replaced a file with redactions in it: the digest of the file as it was before.
    pub replaced_unredacted: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placed {
    /// The service holds the picture.
    Service,
    /// This process serves the picture.
    Local,
    /// The picture is nowhere, and the clipboard no longer holds the unredacted one.
    Cleared,
    /// Nothing needed to be done: no picture, or the clipboard never held the unredacted one.
    Nothing,
    /// The unredacted picture may still be on the clipboard.
    Unsafe,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub placed: Placed,
    /// Why each way that failed did.
    pub failures: Vec<String>,
}

pub fn hand_over(holders: &dyn Holders, what: &Handover<'_>) -> Report {
    let mut failures = Vec::new();
    if let Some(png) = what.png {
        match holders.service_hold(png) {
            Ok(()) => {
                return Report {
                    placed: Placed::Service,
                    failures,
                };
            }
            Err(e) => failures.push(format!("service: {e}")),
        }
        if what.window_stays {
            match holders.local_set(png) {
                Ok(()) => {
                    return Report {
                        placed: Placed::Local,
                        failures,
                    };
                }
                Err(e) => failures.push(format!("clipboard: {e}")),
            }
        }
    }
    let placed = match what.replaced_unredacted {
        None => Placed::Nothing,
        Some(digest) => match holders.clear_matching(digest) {
            Ok(true) => Placed::Cleared,
            Ok(false) => Placed::Nothing,
            Err(e) => {
                failures.push(format!("clearing: {e}"));
                Placed::Unsafe
            }
        },
    };
    Report { placed, failures }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Script {
        service: Option<&'static str>,
        local: Option<&'static str>,
        clear: Option<Result<bool, &'static str>>,
        calls: RefCell<Vec<String>>,
    }

    impl Holders for Script {
        fn service_hold(&self, png: &[u8]) -> Result<(), String> {
            self.calls
                .borrow_mut()
                .push(format!("service {}", png.len()));
            self.service.map_or(Ok(()), |e| Err(e.into()))
        }
        fn local_set(&self, png: &[u8]) -> Result<(), String> {
            self.calls.borrow_mut().push(format!("local {}", png.len()));
            self.local.map_or(Ok(()), |e| Err(e.into()))
        }
        fn clear_matching(&self, digest: u64) -> Result<bool, String> {
            self.calls.borrow_mut().push(format!("clear {digest}"));
            self.clear
                .unwrap_or(Ok(false))
                .map_err(|e: &str| e.to_string())
        }
    }

    const PNG: &[u8] = &[1, 2, 3];

    fn with(png: bool, stays: bool, replaced: Option<u64>) -> Handover<'static> {
        Handover {
            png: png.then_some(PNG),
            window_stays: stays,
            replaced_unredacted: replaced,
        }
    }

    #[test]
    fn the_service_takes_the_picture_and_nothing_else_is_touched() {
        let s = Script::default();
        let r = hand_over(&s, &with(true, true, Some(7)));
        assert_eq!(r.placed, Placed::Service);
        assert_eq!(*s.calls.borrow(), ["service 3"]);
    }

    #[test]
    fn without_the_service_an_open_window_serves_the_picture_itself() {
        let s = Script {
            service: Some("not running"),
            ..Script::default()
        };
        let r = hand_over(&s, &with(true, true, Some(7)));
        assert_eq!(r.placed, Placed::Local);
        assert_eq!(r.failures, ["service: not running"]);
        assert_eq!(*s.calls.borrow(), ["service 3", "local 3"]);
    }

    #[test]
    fn a_closing_window_never_serves_a_picture_it_cannot_keep() {
        let s = Script {
            service: Some("refused"),
            clear: Some(Ok(true)),
            ..Script::default()
        };
        let r = hand_over(&s, &with(true, false, Some(7)));
        assert_eq!(r.placed, Placed::Cleared);
        assert_eq!(*s.calls.borrow(), ["service 3", "clear 7"]);
    }

    #[test]
    fn a_redaction_whose_picture_went_nowhere_clears_the_unredacted_one() {
        let s = Script {
            service: Some("refused"),
            local: Some("no compositor"),
            clear: Some(Ok(true)),
            ..Script::default()
        };
        let r = hand_over(&s, &with(true, true, Some(7)));
        assert_eq!(r.placed, Placed::Cleared);
        assert_eq!(*s.calls.borrow(), ["service 3", "local 3", "clear 7"]);
    }

    #[test]
    fn a_clipboard_that_cannot_be_cleared_is_reported_as_unsafe() {
        let s = Script {
            service: Some("refused"),
            clear: Some(Err("no compositor")),
            ..Script::default()
        };
        let r = hand_over(&s, &with(true, false, Some(7)));
        assert_eq!(r.placed, Placed::Unsafe);
        assert_eq!(r.failures.len(), 2);
    }

    #[test]
    fn a_clipboard_without_the_unredacted_picture_is_left_alone() {
        let s = Script {
            service: Some("refused"),
            clear: Some(Ok(false)),
            ..Script::default()
        };
        assert_eq!(
            hand_over(&s, &with(true, false, Some(7))).placed,
            Placed::Nothing
        );
    }

    #[test]
    fn without_a_redaction_nothing_is_ever_cleared() {
        let s = Script {
            service: Some("refused"),
            local: Some("failed"),
            ..Script::default()
        };
        let r = hand_over(&s, &with(true, true, None));
        assert_eq!(r.placed, Placed::Nothing);
        assert!(!s.calls.borrow().iter().any(|c| c.starts_with("clear")));
    }

    #[test]
    fn with_no_picture_only_the_clipboard_is_checked() {
        let s = Script {
            clear: Some(Ok(true)),
            ..Script::default()
        };
        let r = hand_over(&s, &with(false, false, Some(9)));
        assert_eq!(r.placed, Placed::Cleared);
        assert_eq!(*s.calls.borrow(), ["clear 9"]);
    }
}
