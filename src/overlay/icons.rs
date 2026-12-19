//! The toolbar's symbolic icons: small SVGs drawn in one color and rasterized at the exact size needed, so they
//! are sharp at every scale.

use super::theme::Rgb;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Screen,
    Window,
    Region,
    Options,
    Check,
}

/// The icon's SVG on a 24 x 24 grid; `COLOR` stands for the stroke color.
fn svg(icon: Icon) -> &'static str {
    match icon {
        Icon::Screen => {
            r#"<rect x="3" y="4.5" width="18" height="12" rx="2"/><path d="M9 20h6M12 16.5v3.5"/>"#
        }
        Icon::Window => r#"<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M3 9.5h18"/>"#,
        Icon::Region => {
            r#"<rect x="4.5" y="5.5" width="15" height="13" rx="1" stroke-dasharray="3.2 2.6"/>"#
        }
        Icon::Options => {
            r#"<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="17" r="2"/>"#
        }
        Icon::Check => r#"<path d="M5 12.5l4.5 4.5L19 7.5"/>"#,
    }
}

fn document(icon: Icon, color: Rgb) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#{:02x}{:02x}{:02x}" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">{}</svg>"##,
        color[0],
        color[1],
        color[2],
        svg(icon)
    )
}

/// Rasterized icons, kept for the life of one selection.
#[derive(Default)]
pub struct Icons {
    cache: HashMap<(Icon, Rgb, u32), Vec<u8>>,
}

impl Icons {
    /// The icon as premultiplied RGBA, `px` x `px`.
    pub fn get(&mut self, icon: Icon, color: Rgb, px: u32) -> &[u8] {
        self.cache
            .entry((icon, color, px))
            .or_insert_with(|| render(icon, color, px))
    }
}

pub fn render(icon: Icon, color: Rgb, px: u32) -> Vec<u8> {
    let px = px.max(1);
    let tree =
        resvg::usvg::Tree::from_str(&document(icon, color), &resvg::usvg::Options::default())
            .expect("the built-in icons are valid SVG");
    let mut pixmap = resvg::tiny_skia::Pixmap::new(px, px).expect("a non-empty pixmap");
    let scale = px as f32 / 24.0;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(pic: &[u8], px: usize, x: usize, y: usize) -> u8 {
        pic[(y * px + x) * 4 + 3]
    }

    #[test]
    fn the_window_icon_has_its_title_line_and_an_empty_inside() {
        let pic = render(Icon::Window, [255, 0, 0], 24);
        // The line y = 9.5 is 1.75 thick: rows 8.6 to 10.4, so row 9 is covered fully.
        assert_eq!(alpha(&pic, 24, 12, 9), 255);
        assert_eq!(pic[(9 * 24 + 12) * 4..][..3], [255, 0, 0]);
        assert_eq!(alpha(&pic, 24, 12, 14), 0);
        assert_eq!(alpha(&pic, 24, 0, 0), 0);
    }

    #[test]
    fn a_larger_size_keeps_the_shape_where_it_was() {
        let pic = render(Icon::Window, [0, 255, 0], 48);
        assert_eq!(alpha(&pic, 48, 24, 19), 255);
        assert_eq!(alpha(&pic, 48, 24, 28), 0);
    }

    #[test]
    fn every_icon_draws_something() {
        for icon in [
            Icon::Screen,
            Icon::Window,
            Icon::Region,
            Icon::Options,
            Icon::Check,
        ] {
            let pic = render(icon, [1, 2, 3], 20);
            assert!(pic.chunks(4).any(|p| p[3] > 200), "{icon:?}");
        }
    }

    #[test]
    fn the_cache_returns_the_same_pixels_for_the_same_request() {
        let mut icons = Icons::default();
        let a = icons.get(Icon::Check, [9, 9, 9], 16).to_vec();
        assert_eq!(icons.get(Icon::Check, [9, 9, 9], 16), a.as_slice());
        assert_ne!(icons.get(Icon::Check, [10, 9, 9], 16), a.as_slice());
    }
}
