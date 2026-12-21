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
    /// Asks the running service to keep `text` on the clipboard.
    fn service_hold_text(&self, text: &str) -> Result<(), String>;
    /// Serves `text` from this process until it exits or the clipboard changes.
    fn local_set_text(&self, text: &str) -> Result<(), String>;
    /// Empties the clipboard if it holds exactly a picture with one of these digests. Whether it was emptied.
    fn clear_matching(&self, digests: &[u64]) -> Result<bool, String>;
}

#[derive(Debug, PartialEq, Eq)]
pub struct Handover<'a> {
    /// The picture to keep on the clipboard; `None` when nothing was saved or copied.
    pub png: Option<&'a [u8]>,
    /// The window stays open, so serving the picture itself works when the service does not.
    pub window_stays: bool,
    /// A save replaced a file with redactions in it: the digests of every picture the clipboard may hold that
    /// shows what is now redacted (the file as it was, copies made before). Empty when nothing was redacted.
    pub replaced_unredacted: &'a [u64],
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
    /// The digest of the picture that was handed over.
    pub digest: Option<u64>,
    /// Why each way that failed did.
    pub failures: Vec<String>,
}

/// The service first, then this process when the window stays open. `None` when neither took it; each failure is
/// added to `failures`.
fn place(
    failures: &mut Vec<String>,
    window_stays: bool,
    service: impl FnOnce() -> Result<(), String>,
    local: impl FnOnce() -> Result<(), String>,
) -> Option<Placed> {
    match service() {
        Ok(()) => return Some(Placed::Service),
        Err(e) => failures.push(format!("service: {e}")),
    }
    if window_stays {
        match local() {
            Ok(()) => return Some(Placed::Local),
            Err(e) => failures.push(format!("clipboard: {e}")),
        }
    }
    None
}

pub fn hand_over(holders: &dyn Holders, what: &Handover<'_>) -> Report {
    let mut failures = Vec::new();
    let digest = what.png.map(super::io::digest);
    if let Some(png) = what.png
        && let Some(placed) = place(
            &mut failures,
            what.window_stays,
            || holders.service_hold(png),
            || holders.local_set(png),
        )
    {
        return Report {
            placed,
            digest,
            failures,
        };
    }
    let placed = if what.replaced_unredacted.is_empty() {
        Placed::Nothing
    } else {
        match holders.clear_matching(what.replaced_unredacted) {
            Ok(true) => Placed::Cleared,
            Ok(false) => Placed::Nothing,
            Err(e) => {
                failures.push(format!("clearing: {e}"));
                Placed::Unsafe
            }
        }
    };
    Report {
        placed,
        digest,
        failures,
    }
}

/// Puts recognized text on the clipboard the same way: the service, else this process while the window stays.
/// Text is never a redaction risk, so nothing is cleared when it cannot be placed.
pub fn hand_over_text(holders: &dyn Holders, text: &str, window_stays: bool) -> Report {
    let mut failures = Vec::new();
    let placed = place(
        &mut failures,
        window_stays,
        || holders.service_hold_text(text),
        || holders.local_set_text(text),
    )
    .unwrap_or(Placed::Nothing);
    Report {
        placed,
        digest: Some(super::io::digest(text.as_bytes())),
        failures,
    }
}

/// The digests the clipboard must be emptied of when a save has to be made safe by clearing: the file as it was
/// and every copy made before a redaction. Empty unless the save put a redaction into the opened file.
pub fn digests_to_clear(
    file_before: Option<u64>,
    copies: &[u64],
    redacted: bool,
    replaced_original: bool,
) -> Vec<u64> {
    if !(redacted && replaced_original) {
        return Vec::new();
    }
    file_before
        .into_iter()
        .chain(copies.iter().copied())
        .collect()
}

/// How many copies are remembered.
const COPIES_KEPT: usize = 16;

/// Remembers a copy made by the editor, if the picture had no redaction in it yet: that copy shows what a later
/// redaction hides.
pub fn remember_copy(copies: &mut Vec<u64>, digest: Option<u64>, is_copy: bool) {
    let Some(digest) = digest.filter(|_| is_copy) else {
        return;
    };
    if !copies.contains(&digest) {
        if copies.len() == COPIES_KEPT {
            copies.remove(0);
        }
        copies.push(digest);
    }
}

/// What a window that is closing does once its hand-over is over.
#[derive(Debug, PartialEq, Eq)]
pub enum Closing {
    Quit,
    /// Stay open: the unredacted picture may still be on the clipboard.
    Stay,
}

/// `risky` says the save put a redaction into a file whose old picture the clipboard may hold.
pub fn closing(result: &Result<Report, String>, risky: bool) -> Closing {
    match result {
        Ok(r) if r.placed == Placed::Unsafe => Closing::Stay,
        Err(_) if risky => Closing::Stay,
        _ => Closing::Quit,
    }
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
        fn service_hold_text(&self, text: &str) -> Result<(), String> {
            self.calls.borrow_mut().push(format!("service text {text}"));
            self.service.map_or(Ok(()), |e| Err(e.into()))
        }
        fn local_set_text(&self, text: &str) -> Result<(), String> {
            self.calls.borrow_mut().push(format!("local text {text}"));
            self.local.map_or(Ok(()), |e| Err(e.into()))
        }
        fn clear_matching(&self, digests: &[u64]) -> Result<bool, String> {
            self.calls.borrow_mut().push(format!("clear {digests:?}"));
            self.clear
                .unwrap_or(Ok(false))
                .map_err(|e: &str| e.to_string())
        }
    }

    const PNG: &[u8] = &[1, 2, 3];

    #[test]
    fn copied_text_is_remembered_by_its_digest_so_a_later_redaction_can_clear_it() {
        let s = Script::default();
        let r = hand_over_text(&s, "abc", true);
        assert_eq!(r.digest, Some(super::super::io::digest(b"abc")));
        let mut copies = Vec::new();
        remember_copy(&mut copies, r.digest, true);
        assert_eq!(
            digests_to_clear(None, &copies, true, true),
            vec![super::super::io::digest(b"abc")]
        );
    }

    #[test]
    fn text_goes_to_the_service_first() {
        let s = Script::default();
        let r = hand_over_text(&s, "abc", true);
        assert_eq!(r.placed, Placed::Service);
        assert_eq!(*s.calls.borrow(), ["service text abc"]);
    }

    #[test]
    fn text_without_the_service_is_served_by_the_open_window() {
        let s = Script {
            service: Some("not running"),
            ..Script::default()
        };
        let r = hand_over_text(&s, "abc", true);
        assert_eq!(r.placed, Placed::Local);
        assert_eq!(r.failures, ["service: not running"]);
        assert_eq!(*s.calls.borrow(), ["service text abc", "local text abc"]);
    }

    #[test]
    fn text_that_nothing_can_place_is_reported_and_clears_nothing() {
        let s = Script {
            service: Some("down"),
            local: Some("no seat"),
            ..Script::default()
        };
        let r = hand_over_text(&s, "abc", true);
        assert_eq!(r.placed, Placed::Nothing);
        assert_eq!(r.failures, ["service: down", "clipboard: no seat"]);
        assert!(!s.calls.borrow().iter().any(|c| c.starts_with("clear")));
        let closed = hand_over_text(&s, "abc", false);
        assert_eq!(closed.failures, ["service: down"]);
    }

    fn with(png: bool, stays: bool, replaced: Option<u64>) -> Handover<'static> {
        let digests: &'static [u64] = match replaced {
            Some(7) => &[7],
            Some(9) => &[9],
            Some(_) => &[1],
            None => &[],
        };
        Handover {
            png: png.then_some(PNG),
            window_stays: stays,
            replaced_unredacted: digests,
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
        assert_eq!(*s.calls.borrow(), ["service 3", "clear [7]"]);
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
        assert_eq!(*s.calls.borrow(), ["service 3", "local 3", "clear [7]"]);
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
        assert_eq!(*s.calls.borrow(), ["clear [9]"]);
    }

    #[test]
    fn every_copy_from_before_the_redaction_is_cleared_with_the_file() {
        let s = Script {
            service: Some("busy"),
            clear: Some(Ok(true)),
            ..Script::default()
        };
        let h = Handover {
            png: Some(PNG),
            window_stays: false,
            replaced_unredacted: &[5, 6, 7],
        };
        assert_eq!(hand_over(&s, &h).placed, Placed::Cleared);
        assert_eq!(*s.calls.borrow(), ["service 3", "clear [5, 6, 7]"]);
    }

    #[test]
    fn the_digests_to_clear_are_the_file_and_the_copies_only_for_a_redacting_save_of_the_original()
    {
        assert_eq!(digests_to_clear(Some(1), &[2, 3], true, true), [1, 2, 3]);
        assert_eq!(digests_to_clear(None, &[2], true, true), [2]);
        assert!(digests_to_clear(Some(1), &[2], false, true).is_empty());
        assert!(digests_to_clear(Some(1), &[2], true, false).is_empty());
    }

    #[test]
    fn only_copies_the_user_made_are_remembered_and_the_list_is_bounded() {
        let mut copies = Vec::new();
        remember_copy(&mut copies, Some(4), true);
        remember_copy(&mut copies, Some(4), true);
        remember_copy(&mut copies, Some(5), false);
        remember_copy(&mut copies, None, true);
        assert_eq!(copies, [4]);
        for d in 100..130 {
            remember_copy(&mut copies, Some(d), true);
        }
        assert_eq!(copies.len(), 16);
        assert_eq!(*copies.last().unwrap(), 129);
        assert!(!copies.contains(&4), "the oldest went first");
    }

    fn report(placed: Placed) -> Result<Report, String> {
        Ok(Report {
            placed,
            digest: None,
            failures: vec![],
        })
    }

    #[test]
    fn a_closing_window_stays_open_when_the_unredacted_picture_may_remain() {
        assert_eq!(closing(&report(Placed::Unsafe), true), Closing::Stay);
        assert_eq!(closing(&Err("too long".into()), true), Closing::Stay);
        assert_eq!(closing(&Err("too long".into()), false), Closing::Quit);
        assert_eq!(closing(&report(Placed::Service), true), Closing::Quit);
        assert_eq!(closing(&report(Placed::Cleared), true), Closing::Quit);
        assert_eq!(closing(&report(Placed::Nothing), false), Closing::Quit);
    }

    #[test]
    fn a_copy_taken_after_one_redaction_is_cleared_when_another_is_saved() {
        // Redact A, copy (digest 8), redact B, save: the copy shows A but not B.
        let mut copies = Vec::new();
        remember_copy(&mut copies, Some(8), true);
        assert_eq!(digests_to_clear(Some(1), &copies, true, true), [1, 8]);
    }
}
