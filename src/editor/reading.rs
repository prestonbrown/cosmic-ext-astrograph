//! The text read that is under way in an editor window: whether its result may still be copied.
//!
//! A read works on the document as it was when it started. Text read from a picture that has since been edited
//! could include words a later redaction hides, so a read is canceled by any change to the document, and its text
//! is handed over only while the document is still the one it started from.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::marks::Doc;

pub struct Reading {
    number: u32,
    started_on: Doc,
    cancel: Arc<AtomicBool>,
}

/// What to do with a finished read.
#[derive(Debug, PartialEq, Eq)]
pub enum Finish {
    /// Copy the text.
    Copy,
    /// The document changed since the read began: the text is dropped.
    Stale,
    /// Not the read the window is waiting for.
    Ignore,
}

impl Reading {
    pub fn start(number: u32, doc: &Doc) -> Reading {
        Reading {
            number,
            started_on: doc.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    /// The flag the worker polls.
    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn number(&self) -> u32 {
        self.number
    }

    /// Cancels the read when `now` is not the document it started on. Whether it was canceled.
    pub fn cancel_if_changed(&self, now: &Doc) -> bool {
        let changed = self.started_on != *now;
        if changed {
            self.cancel();
        }
        changed
    }

    /// What to do with the result of read `number`, with the document as it is `now`.
    pub fn finish(&self, number: u32, now: &Doc) -> Finish {
        if number != self.number {
            Finish::Ignore
        } else if self.started_on != *now || self.cancel.load(Ordering::SeqCst) {
            Finish::Stale
        } else {
            Finish::Copy
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::marks::{Pt, Shape, Style};

    fn redacted(doc: &Doc) -> Doc {
        let mut d = doc.clone();
        d.add(
            Shape::Redact {
                a: Pt::new(1.0, 1.0),
                b: Pt::new(9.0, 9.0),
            },
            Style::default(),
        );
        d
    }

    #[test]
    fn a_read_on_an_unchanged_document_is_copied() {
        let doc = Doc::default();
        let r = Reading::start(3, &doc);
        assert_eq!(r.finish(3, &doc), Finish::Copy);
        assert!(!r.cancel_if_changed(&doc));
    }

    #[test]
    fn a_redaction_after_the_read_began_drops_the_text_and_cancels_the_worker() {
        let doc = Doc::default();
        let r = Reading::start(1, &doc);
        let flag = r.cancel_flag();
        let now = redacted(&doc);
        assert!(r.cancel_if_changed(&now));
        assert!(flag.load(Ordering::SeqCst));
        assert_eq!(r.finish(1, &now), Finish::Stale);
    }

    #[test]
    fn a_change_that_was_undone_before_the_result_still_counts_when_the_flag_was_set() {
        let doc = Doc::default();
        let r = Reading::start(1, &doc);
        r.cancel_if_changed(&redacted(&doc));
        assert_eq!(r.finish(1, &doc), Finish::Stale);
    }

    #[test]
    fn a_change_with_no_check_in_between_is_caught_when_the_result_arrives() {
        let doc = Doc::default();
        let r = Reading::start(1, &doc);
        assert_eq!(r.finish(1, &redacted(&doc)), Finish::Stale);
    }

    #[test]
    fn the_result_of_another_read_is_ignored() {
        let doc = Doc::default();
        assert_eq!(Reading::start(2, &doc).finish(1, &doc), Finish::Ignore);
    }
}
