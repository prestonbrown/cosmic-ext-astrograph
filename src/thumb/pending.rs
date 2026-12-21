//! The card actions that are running on worker threads.
//!
//! A card runs one job of each kind at a time, so a second press of the same button does nothing, while a slow text
//! read does not hold up Copy or Delete on the same card. Each job has a flag that cancels it.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Pending<K> {
    running: HashMap<(String, u32, K), Arc<AtomicBool>>,
}

impl<K: Hash + Eq + Copy> Pending<K> {
    pub fn new() -> Pending<K> {
        Pending {
            running: HashMap::new(),
        }
    }

    /// Registers a job of `kind` on a card. `None` when one of that kind is already running there.
    pub fn start(&mut self, screen: &str, card: u32, kind: K) -> Option<Arc<AtomicBool>> {
        let key = (screen.to_owned(), card, kind);
        if self.running.contains_key(&key) {
            return None;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.running.insert(key, cancel.clone());
        Some(cancel)
    }

    pub fn finish(&mut self, screen: &str, card: u32, kind: K) {
        self.running.remove(&(screen.to_owned(), card, kind));
    }

    /// Asks every job on a card to stop.
    pub fn cancel_card(&self, screen: &str, card: u32) {
        for ((s, c, _), flag) in &self.running {
            if s == screen && *c == card {
                flag.store(true, Ordering::SeqCst);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.running.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    enum K {
        Text,
        Delete,
    }

    #[test]
    fn a_second_job_of_the_same_kind_on_a_card_is_turned_away() {
        let mut p = Pending::new();
        assert!(p.start("A", 1, K::Text).is_some());
        assert!(p.start("A", 1, K::Text).is_none());
        p.finish("A", 1, K::Text);
        assert!(p.start("A", 1, K::Text).is_some());
    }

    #[test]
    fn a_running_text_read_does_not_block_another_action_on_the_card() {
        let mut p = Pending::new();
        p.start("A", 1, K::Text).unwrap();
        assert!(p.start("A", 1, K::Delete).is_some());
        assert!(p.start("B", 1, K::Text).is_some(), "another screen");
        assert!(p.start("A", 2, K::Text).is_some(), "another card");
    }

    #[test]
    fn canceling_a_card_stops_its_jobs_and_no_other_card() {
        let mut p = Pending::new();
        let mine = p.start("A", 1, K::Text).unwrap();
        let other = p.start("A", 2, K::Text).unwrap();
        p.cancel_card("A", 1);
        assert!(mine.load(Ordering::SeqCst));
        assert!(!other.load(Ordering::SeqCst));
    }

    #[test]
    fn it_is_empty_only_when_every_job_has_finished() {
        let mut p = Pending::new();
        assert!(p.is_empty());
        p.start("A", 1, K::Text).unwrap();
        assert!(!p.is_empty());
        p.finish("A", 1, K::Text);
        assert!(p.is_empty());
    }
}
