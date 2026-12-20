//! Undo and redo as whole-document snapshots. A document is a list of small marks, so a snapshot is cheap.

use super::marks::Doc;

#[derive(Default)]
pub struct History {
    undo: Vec<Doc>,
    redo: Vec<Doc>,
}

impl History {
    /// Remembers `before` as the state a change started from. Redo is forgotten.
    pub fn record(&mut self, before: Doc) {
        self.undo.push(before);
        self.redo.clear();
    }

    /// Steps `doc` back one change. Returns false when there is none.
    pub fn undo(&mut self, doc: &mut Doc) -> bool {
        match self.undo.pop() {
            Some(prev) => {
                self.redo.push(std::mem::replace(doc, prev));
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self, doc: &mut Doc) -> bool {
        match self.redo.pop() {
            Some(next) => {
                self.undo.push(std::mem::replace(doc, next));
                true
            }
            None => false,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::marks::{Pt, Shape, Style};

    fn add(doc: &mut Doc, h: &mut History, x: f32) {
        h.record(doc.clone());
        doc.add(
            Shape::Step {
                at: Pt::new(x, 0.0),
            },
            Style::default(),
        );
    }

    #[test]
    fn undo_and_redo_walk_the_changes_in_order() {
        let (mut doc, mut h) = (Doc::default(), History::default());
        add(&mut doc, &mut h, 1.0);
        add(&mut doc, &mut h, 2.0);
        assert!(h.undo(&mut doc));
        assert_eq!(doc.marks.len(), 1);
        assert!(h.undo(&mut doc));
        assert_eq!(doc.marks.len(), 0);
        assert!(!h.undo(&mut doc));
        assert!(h.redo(&mut doc));
        assert!(h.redo(&mut doc));
        assert_eq!(doc.marks.len(), 2);
        assert!(!h.redo(&mut doc));
    }

    #[test]
    fn a_new_change_after_undo_drops_redo() {
        let (mut doc, mut h) = (Doc::default(), History::default());
        add(&mut doc, &mut h, 1.0);
        h.undo(&mut doc);
        assert!(h.can_redo());
        add(&mut doc, &mut h, 2.0);
        assert!(!h.can_redo());
        assert!(!h.redo(&mut doc));
    }

    #[test]
    fn undo_restores_a_deleted_mark_with_its_id() {
        let (mut doc, mut h) = (Doc::default(), History::default());
        add(&mut doc, &mut h, 1.0);
        let id = doc.marks[0].id;
        h.record(doc.clone());
        doc.remove(id);
        h.undo(&mut doc);
        assert_eq!(doc.marks[0].id, id);
    }
}
