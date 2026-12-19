//! Most-recently-activated order of windows.

/// Items in the order they were last activated, newest first.
pub(super) struct Recent<T> {
    order: Vec<T>,
}

impl<T> Default for Recent<T> {
    fn default() -> Self {
        Recent { order: Vec::new() }
    }
}

impl<T: PartialEq> Recent<T> {
    /// Makes `item` the most recent.
    pub fn activated(&mut self, item: T) {
        self.order.retain(|i| *i != item);
        self.order.insert(0, item);
    }

    /// Drops an item that no longer exists.
    pub fn forget(&mut self, item: &T) {
        self.order.retain(|i| i != item);
    }

    /// 0 for the most recent. Items never activated rank after every activated one (all equal).
    pub fn rank(&self, item: &T) -> usize {
        self.order
            .iter()
            .position(|i| i == item)
            .unwrap_or(usize::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::Recent;

    #[test]
    fn the_last_activated_comes_first() {
        let mut recent = Recent::default();
        for id in [1, 2, 3] {
            recent.activated(id);
        }
        assert_eq!([1, 2, 3].map(|id| recent.rank(&id)), [2, 1, 0]);
    }

    #[test]
    fn activating_again_moves_an_item_to_the_front_without_duplicating_it() {
        let mut recent = Recent::default();
        for id in [1, 2, 3, 1] {
            recent.activated(id);
        }
        assert_eq!([1, 2, 3].map(|id| recent.rank(&id)), [0, 2, 1]);
    }

    #[test]
    fn a_forgotten_item_leaves_the_others_in_order() {
        let mut recent = Recent::default();
        for id in [1, 2, 3] {
            recent.activated(id);
        }
        recent.forget(&2);
        assert_eq!([1, 3].map(|id| recent.rank(&id)), [1, 0]);
        assert_eq!(recent.rank(&2), usize::MAX);
    }

    #[test]
    fn items_never_activated_rank_last() {
        let mut recent = Recent::default();
        recent.activated(5);
        assert_eq!(recent.rank(&9), usize::MAX);
        assert!(recent.rank(&5) < recent.rank(&9));
    }
}
