//! The picture area: wraps the image of the current frame, reports its own size, and turns pointer events into
//! messages. Positions are in logical pixels from the area's top left.

use std::sync::Mutex;
use std::time::Instant;

use cosmic::iced::advanced::widget::{Operation, Tree, tree};
use cosmic::iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use cosmic::iced::{Element, Event, Length, Point, Rectangle, Size, Vector};

use cosmic_ext_astrograph::editor::session::Button;

#[derive(Clone, Copy, Debug)]
pub enum Input {
    Resized(Size),
    Press(Point, Button),
    Move(Point),
    Release(Point, Button),
    Wheel(Point, f32),
}

/// When the last pointer event reached the area, until the next draw takes it: the start of one
/// event-to-redraw measurement.
static PENDING: Mutex<Option<Instant>> = Mutex::new(None);
/// Milliseconds from pointer event to the area being drawn again.
pub static REDRAW_MS: Mutex<Vec<f64>> = Mutex::new(Vec::new());

pub struct Surface<'a, Message> {
    content: Element<'a, Message, cosmic::Theme, cosmic::Renderer>,
    on_input: Box<dyn Fn(Input) -> Message + 'a>,
}

impl<'a, Message> Surface<'a, Message> {
    pub fn new(
        content: impl Into<Element<'a, Message, cosmic::Theme, cosmic::Renderer>>,
        on_input: impl Fn(Input) -> Message + 'a,
    ) -> Self {
        Surface {
            content: content.into(),
            on_input: Box::new(on_input),
        }
    }
}

#[derive(Default)]
struct State {
    size: Option<Size>,
    /// A button went down in the area and has not come up.
    held: bool,
    /// Where the last CursorMoved put the pointer: presses and releases happen there, not at wherever the
    /// pointer has got to by the time they are handled.
    at: Option<Point>,
}

fn button_of(b: mouse::Button) -> Button {
    match b {
        mouse::Button::Left => Button::Left,
        mouse::Button::Middle => Button::Middle,
        _ => Button::Other,
    }
}

impl<Message: Clone> Widget<Message, cosmic::Theme, cosmic::Renderer> for Surface<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_mut(&mut self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &cosmic::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let limits = limits.width(Length::Fill).height(Length::Fill);
        let child = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, &limits);
        layout::Node::with_children(limits.max(), vec![child])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &cosmic::Renderer,
        op: &mut dyn Operation,
    ) {
        if let Some(child) = layout.children().next() {
            self.content
                .as_widget_mut()
                .operate(&mut tree.children[0], child, renderer, op);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &cosmic::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state: &mut State = tree.state.downcast_mut();
        if state.size != Some(bounds.size()) {
            state.size = Some(bounds.size());
            shell.publish((self.on_input)(Input::Resized(bounds.size())));
        }
        let rel = |p: Point| Point::new(p.x - bounds.x, p.y - bounds.y);
        let inside = cursor.is_over(bounds);
        let send = |shell: &mut Shell<'_, Message>, input: Input| {
            if let Ok(mut pending) = PENDING.lock() {
                *pending = Some(Instant::now());
            }
            shell.publish((self.on_input)(input));
            shell.capture_event();
        };
        let Event::Mouse(m) = event else { return };
        match m {
            mouse::Event::ButtonPressed(b) if inside => {
                state.held = true;
                if let Some(p) = state.at.or(cursor.position()) {
                    send(shell, Input::Press(rel(p), button_of(*b)));
                }
            }
            mouse::Event::ButtonReleased(b) if state.held => {
                state.held = false;
                if let Some(p) = state.at.or(cursor.position()) {
                    send(shell, Input::Release(rel(p), button_of(*b)));
                }
            }
            mouse::Event::CursorMoved { position } if state.held || inside => {
                state.at = Some(*position);
                send(shell, Input::Move(rel(*position)));
            }
            mouse::Event::WheelScrolled { delta } if inside => {
                let lines = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y,
                    mouse::ScrollDelta::Pixels { y, .. } => *y / 40.0,
                };
                if let Some(p) = state.at.or(cursor.position()) {
                    send(shell, Input::Wheel(rel(p), lines));
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &cosmic::Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut cosmic::Renderer,
        theme: &cosmic::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if let Some(child) = layout.children().next() {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                child,
                cursor,
                viewport,
            );
        }
        if let Some(start) = PENDING.lock().ok().and_then(|mut p| p.take())
            && let Ok(mut v) = REDRAW_MS.lock()
        {
            v.push(start.elapsed().as_secs_f64() * 1000.0);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &cosmic::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, cosmic::Theme, cosmic::Renderer>> {
        let child = layout.children().next()?;
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            child,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: Clone + 'a> From<Surface<'a, Message>>
    for Element<'a, Message, cosmic::Theme, cosmic::Renderer>
{
    fn from(s: Surface<'a, Message>) -> Self {
        Element::new(s)
    }
}

/// Median, 95th percentile and worst of the measured event-to-redraw times, in milliseconds.
pub fn redraw_summary() -> Option<(usize, f64, f64, f64)> {
    let mut v = REDRAW_MS.lock().ok()?.clone();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() as f64 * q).ceil() as usize).clamp(1, v.len()) - 1];
    Some((v.len(), at(0.5), at(0.95), at(1.0)))
}
