//! The windows the selection offers: ids that stay the same while the window list is refreshed.

use crate::capture::WindowInfo;
use crate::select::Window;

/// Every window seen while one selection is open. A window's id for the selection is its index here, so the id
/// still means the same window after the list is refreshed.
#[derive(Default)]
pub struct Seen {
    all: Vec<WindowInfo>,
}

impl Seen {
    /// The selection's window list for the windows now open, most recently used first. `screens` names the
    /// screens that are shown; a window on another screen is left out.
    pub fn list(&mut self, now: &[WindowInfo], screens: &[impl AsRef<str>]) -> Vec<Window> {
        let mut out = Vec::with_capacity(now.len());
        for window in now {
            let id = match self.all.iter().position(|w| w.id == window.id) {
                Some(i) => {
                    self.all[i] = window.clone();
                    i
                }
                None => {
                    self.all.push(window.clone());
                    self.all.len() - 1
                }
            };
            if let Some(screen) = screens.iter().position(|s| s.as_ref() == window.screen) {
                out.push(Window {
                    id: id as u64,
                    screen,
                    rect: window.rect,
                });
            }
        }
        out
    }

    /// The window an id from `list` stands for.
    pub fn get(&self, id: u64) -> Option<&WindowInfo> {
        self.all.get(id as usize)
    }

    pub fn into_all(self) -> Vec<WindowInfo> {
        self.all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::WindowId;
    use crate::geometry::Rect;

    fn win(name: &str, screen: &str, x: f64) -> WindowInfo {
        WindowInfo {
            id: WindowId(name.into()),
            screen: screen.into(),
            rect: Rect::new(x, 0.0, 10.0, 10.0),
            active: false,
        }
    }

    #[test]
    fn a_window_keeps_its_id_when_the_list_changes_around_it() {
        let mut seen = Seen::default();
        let first = seen.list(&[win("a", "S1", 0.0), win("b", "S1", 5.0)], &["S1"]);
        assert_eq!(first.iter().map(|w| w.id).collect::<Vec<_>>(), [0, 1]);
        // "c" opens in front, "a" closes, "b" moves.
        let second = seen.list(&[win("c", "S1", 1.0), win("b", "S1", 7.0)], &["S1"]);
        assert_eq!(second.iter().map(|w| w.id).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(second[1].rect, Rect::new(7.0, 0.0, 10.0, 10.0));
        assert_eq!(seen.get(1).unwrap().rect.x, 7.0);
        assert_eq!(seen.get(2).unwrap().id, WindowId("c".into()));
    }

    #[test]
    fn a_window_is_listed_on_its_screens_index_and_left_out_when_that_screen_is_not_shown() {
        let mut seen = Seen::default();
        let list = seen.list(
            &[win("a", "S2", 0.0), win("b", "S9", 0.0)],
            &["S1", "S2"],
        );
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].id, list[0].screen), (0, 1));
        // Left out of the list, still known by id.
        assert_eq!(seen.get(1).unwrap().screen, "S9");
    }
}
