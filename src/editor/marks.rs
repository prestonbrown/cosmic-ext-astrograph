//! The mark list: every mark the user has drawn, in drawing order, plus the crop.

use super::keys::Tool;

/// A point in picture pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

impl Pt {
    pub fn new(x: f32, y: f32) -> Pt {
        Pt { x, y }
    }

    pub fn dist(self, o: Pt) -> f32 {
        (self.x - o.x).hypot(self.y - o.y)
    }
}

/// A rectangle with `x0 <= x1` and `y0 <= y1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    /// The rectangle with corners `a` and `b`, in either order.
    pub fn from_corners(a: Pt, b: Pt) -> Rect {
        Rect {
            x0: a.x.min(b.x),
            y0: a.y.min(b.y),
            x1: a.x.max(b.x),
            y1: a.y.max(b.y),
        }
    }

    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    pub fn center(&self) -> Pt {
        Pt::new((self.x0 + self.x1) / 2.0, (self.y0 + self.y1) / 2.0)
    }

    pub fn contains(&self, p: Pt) -> bool {
        p.x >= self.x0 && p.x <= self.x1 && p.y >= self.y0 && p.y <= self.y1
    }

    pub fn grow(&self, d: f32) -> Rect {
        Rect {
            x0: self.x0 - d,
            y0: self.y0 - d,
            x1: self.x1 + d,
            y1: self.y1 + d,
        }
    }

    pub fn union(&self, o: &Rect) -> Rect {
        Rect {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }

    /// The part inside a `w` x `h` picture, or `None` when nothing is inside.
    pub fn clamp_to(&self, w: f32, h: f32) -> Option<Rect> {
        let r = Rect {
            x0: self.x0.clamp(0.0, w),
            y0: self.y0.clamp(0.0, h),
            x1: self.x1.clamp(0.0, w),
            y1: self.y1.clamp(0.0, h),
        };
        (r.width() > 0.0 && r.height() > 0.0).then_some(r)
    }

    /// Whole pixels covering the rectangle: left and top round down, right and bottom round up.
    pub fn pixels_covering(&self) -> (i32, i32, i32, i32) {
        (
            self.x0.floor() as i32,
            self.y0.floor() as i32,
            self.x1.ceil() as i32,
            self.y1.ceil() as i32,
        )
    }
}

pub type Color = [u8; 3];

/// What a mark looks like. Which fields apply depends on the shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub color: Color,
    /// Line width in picture pixels (arrow, line, rectangle, ellipse, pen; the highlighter is wider).
    pub thickness: f32,
    /// Text height, and step circle size, in picture pixels.
    pub text_size: f32,
    /// What a redaction draws.
    pub redact: RedactStyle,
}

/// The picture's long side, in pixels, at which line width 4 and text size 28 look right.
const REFERENCE_SIDE: f32 = 1200.0;

pub const RED: Color = [0xe5, 0x39, 0x35];
pub const YELLOW: Color = [0xff, 0xe0, 0x00];
pub const BLACK: Color = [0, 0, 0];

impl Style {
    /// How many picture pixels one "looks right on a 1200 px picture" pixel is.
    pub fn unit(width: u32, height: u32) -> f32 {
        width.max(height) as f32 / REFERENCE_SIDE
    }

    /// The style a tool starts with on a picture of this size: sizes follow the picture so marks look the
    /// same on a small crop and on a large screen; redaction starts black and the highlighter yellow.
    pub fn starting(tool: Tool, width: u32, height: u32) -> Style {
        let u = Style::unit(width, height);
        let base = Style::default();
        Style {
            color: match tool {
                Tool::Redact => BLACK,
                Tool::Highlighter => YELLOW,
                _ => RED,
            },
            thickness: (base.thickness * u).round().max(1.0),
            text_size: (base.text_size * u).round().max(10.0),
            ..base
        }
    }
}

impl Default for Style {
    fn default() -> Style {
        Style {
            color: RED,
            thickness: 4.0,
            text_size: 28.0,
            redact: RedactStyle::Solid,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedactStyle {
    /// One opaque color.
    Solid,
    /// A mosaic of random grays that uses nothing from the picture.
    Blocks,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Arrow {
        from: Pt,
        to: Pt,
    },
    Line {
        from: Pt,
        to: Pt,
    },
    Rect {
        a: Pt,
        b: Pt,
    },
    Ellipse {
        a: Pt,
        b: Pt,
    },
    Pen {
        pts: Vec<Pt>,
    },
    Highlight {
        pts: Vec<Pt>,
    },
    /// `at` is the top left corner of the text.
    Text {
        at: Pt,
        text: String,
    },
    /// `at` is the center of the circle; the number comes from the order of steps in the list.
    Step {
        at: Pt,
    },
    Redact {
        a: Pt,
        b: Pt,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub id: u32,
    pub shape: Shape,
    pub style: Style,
}

/// The highlighter's stroke is this many times the style's thickness.
pub const HIGHLIGHT_FACTOR: f32 = 4.0;
/// A step circle's radius is this fraction of the style's text size.
pub const STEP_RADIUS_FACTOR: f32 = 0.75;
/// A line of text is this many times the text size tall.
pub const LINE_HEIGHT_FACTOR: f32 = 1.25;

/// Measures text. The renderer's font implements it; tests use a fixed width.
pub trait Measure {
    /// Width of one line of text at `size` pixels per em.
    fn width(&self, line: &str, size: f32) -> f32;
}

impl Mark {
    /// The width the mark's outline is drawn with.
    pub fn stroke_width(&self) -> f32 {
        match self.shape {
            Shape::Highlight { .. } => self.style.thickness * HIGHLIGHT_FACTOR,
            _ => self.style.thickness,
        }
    }

    pub fn step_radius(&self) -> f32 {
        self.style.text_size * STEP_RADIUS_FACTOR
    }

    /// The box around the mark's geometry, without the stroke width.
    pub fn bounds(&self, m: &dyn Measure) -> Rect {
        match &self.shape {
            Shape::Arrow { from, to } | Shape::Line { from, to } => Rect::from_corners(*from, *to),
            Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Redact { a, b } => {
                Rect::from_corners(*a, *b)
            }
            Shape::Pen { pts } | Shape::Highlight { pts } => points_bounds(pts),
            Shape::Text { at, text } => {
                let size = self.style.text_size;
                let lines = text.split('\n');
                let w = lines.clone().map(|l| m.width(l, size)).fold(0.0, f32::max);
                let h = lines.count() as f32 * size * LINE_HEIGHT_FACTOR;
                Rect {
                    x0: at.x,
                    y0: at.y,
                    x1: at.x + w.max(size * 0.5),
                    y1: at.y + h,
                }
            }
            Shape::Step { at } => {
                let r = self.step_radius();
                Rect {
                    x0: at.x - r,
                    y0: at.y - r,
                    x1: at.x + r,
                    y1: at.y + r,
                }
            }
        }
    }

    /// Moves the whole mark.
    pub fn translate(&mut self, dx: f32, dy: f32) {
        let mv = |p: &mut Pt| {
            p.x += dx;
            p.y += dy;
        };
        match &mut self.shape {
            Shape::Arrow { from, to } | Shape::Line { from, to } => {
                mv(from);
                mv(to);
            }
            Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Redact { a, b } => {
                mv(a);
                mv(b);
            }
            Shape::Pen { pts } | Shape::Highlight { pts } => pts.iter_mut().for_each(mv),
            Shape::Text { at, .. } | Shape::Step { at } => mv(at),
        }
    }
}

fn points_bounds(pts: &[Pt]) -> Rect {
    let first = pts.first().copied().unwrap_or_default();
    pts.iter().fold(Rect::from_corners(first, first), |r, p| {
        r.union(&Rect::from_corners(*p, *p))
    })
}

/// Everything that is saved: the marks, back to front, and the crop.
#[derive(Clone, Debug, Default)]
pub struct Doc {
    pub marks: Vec<Mark>,
    /// The part of the picture to keep. `None` keeps all of it.
    pub crop: Option<Rect>,
    next_id: u32,
}

/// Two documents are equal when they would save the same picture; the id counter is not compared.
impl PartialEq for Doc {
    fn eq(&self, other: &Doc) -> bool {
        self.marks == other.marks && self.crop == other.crop
    }
}

impl Doc {
    /// Adds a mark on top and returns its id.
    pub fn add(&mut self, shape: Shape, style: Style) -> u32 {
        self.next_id += 1;
        let id = self.next_id;
        self.marks.push(Mark { id, shape, style });
        id
    }

    pub fn get(&self, id: u32) -> Option<&Mark> {
        self.marks.iter().find(|m| m.id == id)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Mark> {
        self.marks.iter_mut().find(|m| m.id == id)
    }

    pub fn remove(&mut self, id: u32) -> bool {
        let before = self.marks.len();
        self.marks.retain(|m| m.id != id);
        self.marks.len() != before
    }

    /// The number a step shows: one more than the steps below it in the list. Deleting a step renumbers the rest.
    pub fn step_number(&self, id: u32) -> Option<u32> {
        let mut n = 0;
        for m in &self.marks {
            if matches!(m.shape, Shape::Step { .. }) {
                n += 1;
            }
            if m.id == id {
                return matches!(m.shape, Shape::Step { .. }).then_some(n);
            }
        }
        None
    }

    /// True when nothing would change in the saved picture.
    pub fn is_empty(&self) -> bool {
        self.marks.is_empty() && self.crop.is_none()
    }
}

/// Fixed 10 pixels per character, for tests.
#[cfg(test)]
pub struct Fixed;
#[cfg(test)]
impl Measure for Fixed {
    fn width(&self, line: &str, _size: f32) -> f32 {
        line.chars().count() as f32 * 10.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(doc: &mut Doc, x: f32) -> u32 {
        doc.add(
            Shape::Step {
                at: Pt::new(x, 0.0),
            },
            Style::default(),
        )
    }

    #[test]
    fn steps_number_themselves_in_list_order() {
        let mut d = Doc::default();
        let (a, b, c) = (step(&mut d, 0.0), step(&mut d, 5.0), step(&mut d, 9.0));
        assert_eq!(
            [d.step_number(a), d.step_number(b), d.step_number(c)],
            [Some(1), Some(2), Some(3)]
        );
    }

    #[test]
    fn deleting_a_step_renumbers_the_ones_after_it() {
        let mut d = Doc::default();
        let (a, b, c) = (step(&mut d, 0.0), step(&mut d, 5.0), step(&mut d, 9.0));
        assert!(d.remove(b));
        assert_eq!(
            [d.step_number(a), d.step_number(b), d.step_number(c)],
            [Some(1), None, Some(2)]
        );
    }

    #[test]
    fn other_marks_do_not_count_as_steps() {
        let mut d = Doc::default();
        d.add(
            Shape::Line {
                from: Pt::default(),
                to: Pt::new(1.0, 1.0),
            },
            Style::default(),
        );
        let s = step(&mut d, 3.0);
        assert_eq!(d.step_number(s), Some(1));
        assert_eq!(d.step_number(d.marks[0].id), None);
    }

    #[test]
    fn ids_are_not_reused_after_a_delete() {
        let mut d = Doc::default();
        let a = step(&mut d, 0.0);
        d.remove(a);
        assert_ne!(step(&mut d, 0.0), a);
    }

    #[test]
    fn text_bounds_follow_lines_and_size() {
        let mark = Mark {
            id: 1,
            shape: Shape::Text {
                at: Pt::new(5.0, 7.0),
                text: "abc\nde".into(),
            },
            style: Style {
                text_size: 20.0,
                ..Style::default()
            },
        };
        let b = mark.bounds(&Fixed);
        assert_eq!((b.x0, b.y0, b.x1, b.y1), (5.0, 7.0, 35.0, 57.0));
    }

    #[test]
    fn translating_moves_every_point() {
        let mut m = Mark {
            id: 1,
            shape: Shape::Pen {
                pts: vec![Pt::new(1.0, 2.0), Pt::new(3.0, 4.0)],
            },
            style: Style::default(),
        };
        m.translate(10.0, -1.0);
        assert_eq!(
            m.shape,
            Shape::Pen {
                pts: vec![Pt::new(11.0, 1.0), Pt::new(13.0, 3.0)]
            }
        );
    }

    #[test]
    fn pixels_covering_rounds_outward() {
        let r = Rect {
            x0: 1.2,
            y0: 2.9,
            x1: 4.0,
            y1: 5.01,
        };
        assert_eq!(r.pixels_covering(), (1, 2, 4, 6));
    }
}
