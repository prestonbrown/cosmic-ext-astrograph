//! Tool icons: small symbolic SVGs, recolored with the theme's text color.

use cosmic::widget::icon;
use cosmic_ext_astrograph::editor::keys::Tool;

const HEAD: &str =
    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24">"#;

fn svg(body: &str) -> icon::Handle {
    let text = format!("{HEAD}{body}</svg>");
    icon::from_svg_bytes(text.into_bytes()).symbolic(true)
}

const STROKE: &str = r##"fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round""##;

pub fn tool(t: Tool) -> icon::Handle {
    let s = STROKE;
    match t {
        Tool::Select => svg(
            r##"<path fill="#000" d="M6 3 L6 19 L10.2 15.2 L13 21 L15.6 19.8 L12.9 14.2 L18.5 14 Z"/>"##,
        ),
        Tool::Arrow => svg(&format!(r#"<path {s} d="M5 19 L19 5 M9.5 5 H19 V14.5"/>"#)),
        Tool::Line => svg(&format!(r#"<path {s} d="M5 19 L19 5"/>"#)),
        Tool::Rect => svg(&format!(
            r#"<rect {s} x="4" y="6" width="16" height="12" rx="1"/>"#
        )),
        Tool::Ellipse => svg(&format!(r#"<ellipse {s} cx="12" cy="12" rx="8" ry="6"/>"#)),
        Tool::Pen => svg(&format!(
            r#"<path {s} d="M4 17 C7 6 10 6 12 12 C14 18 17 18 20 7"/>"#
        )),
        Tool::Highlighter => svg(
            r##"<path fill="#000" d="M13.5 3.5 L20.5 10.5 L11 20 H6 V15 Z M4 21 H14 V22.5 H4 Z"/>"##,
        ),
        Tool::Text => svg(&format!(
            r#"<path {s} d="M5 6 V5 H19 V6 M12 5 V19 M9 19 H15"/>"#
        )),
        Tool::Step => svg(&format!(
            r#"<circle {s} cx="12" cy="12" r="8.5"/><path {s} d="M10.2 9.8 L12.4 8.4 V15.8"/>"#
        )),
        Tool::Redact => svg(r##"<rect fill="#000" x="3" y="7.5" width="18" height="9" rx="1"/>"##),
        Tool::Crop => svg(&format!(
            r#"<path {s} d="M7 2.5 V17 H21.5 M2.5 7 H17 V21.5"/>"#
        )),
        Tool::Grab => svg(&format!(
            r#"<rect {s} stroke-dasharray="3 2.5" x="3.5" y="5.5" width="17" height="13"/><path {s} d="M10 9 H14 M12 9 V15 M10 15 H14"/>"#
        )),
    }
}

pub fn name(t: Tool) -> &'static str {
    match t {
        Tool::Select => "Select",
        Tool::Arrow => "Arrow",
        Tool::Line => "Line",
        Tool::Rect => "Rectangle",
        Tool::Ellipse => "Ellipse",
        Tool::Pen => "Pen",
        Tool::Highlighter => "Highlighter",
        Tool::Text => "Text",
        Tool::Step => "Step number",
        Tool::Redact => "Redact",
        Tool::Crop => "Crop",
        Tool::Grab => "Copy text from an area",
    }
}

/// Lines of text inside corner brackets: Copy text.
pub fn copy_text() -> icon::Handle {
    let s = STROKE;
    svg(&format!(
        r#"<path {s} d="M3 8 V3 H8 M16 3 H21 V8 M21 16 V21 H16 M8 21 H3 V16"/><path {s} d="M7.5 9 H16.5 M7.5 12 H16.5 M7.5 15 H13"/>"#
    ))
}

/// A floppy disk: Save.
pub fn save() -> icon::Handle {
    let s = STROKE;
    svg(&format!(
        r##"<path {s} d="M5 4 H16.5 L20 7.5 V19 a1 1 0 0 1 -1 1 H5 a1 1 0 0 1 -1 -1 V5 a1 1 0 0 1 1 -1 Z"/><path {s} d="M8 4 V9 H15 V4 M8 20 V14 H16 V20"/>"##
    ))
}

/// A page with a pencil crossing it: Save as, a different shape from the floppy disk.
pub fn save_as() -> icon::Handle {
    let s = STROKE;
    svg(&format!(
        r##"<path {s} d="M13 4 H6 a1 1 0 0 0 -1 1 V19 a1 1 0 0 0 1 1 H12 M13 4 L18 9 V11 M13 4 V9 H18"/><path {s} d="M20.5 13 L22 14.5 L16.5 20 L14 20.5 L14.5 18 Z"/>"##
    ))
}
