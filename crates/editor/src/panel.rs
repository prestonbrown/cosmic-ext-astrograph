//! The editor's controls: tools along the top, style on the right (in a popover when narrow), the notice line
//! and the dialogs.

use cosmic::iced::{Alignment, Background, Border, Color as IcedColor, Length};
use cosmic::widget::{self, popover};
use cosmic::{Element, theme};

use cosmic_ext_astrograph::editor::keys::{Cmd, Tool};
use cosmic_ext_astrograph::editor::marks::{RedactStyle, Shape};
use cosmic_ext_astrograph::editor::session::Session;

use crate::app::{App, Dialog, Message};
use crate::icons;

const SWATCHES: [[u8; 3]; 8] = [
    [0xe5, 0x39, 0x35],
    [0xfb, 0x8c, 0x00],
    [0xfd, 0xd8, 0x35],
    [0x43, 0xa0, 0x47],
    [0x1e, 0x88, 0xe5],
    [0x8e, 0x24, 0xaa],
    [0xff, 0xff, 0xff],
    [0x00, 0x00, 0x00],
];

/// Which style controls matter for what is being drawn or selected.
struct Relevant {
    color: bool,
    thickness: bool,
    text_size: bool,
    redact: bool,
}

fn relevant(s: &Session) -> Relevant {
    let shape = match (s.tool, s.selected.and_then(|id| s.doc.get(id))) {
        (Tool::Select, Some(m)) => Some(m.shape.clone()),
        _ => None,
    };
    let tool = s.tool;
    let is = |t: Tool| tool == t;
    let sel = |f: fn(&Shape) -> bool| shape.as_ref().is_some_and(f);
    Relevant {
        color: !is(Tool::Crop) && !is(Tool::Grab) && !is(Tool::Select) || shape.is_some(),
        thickness: is(Tool::Arrow)
            || is(Tool::Line)
            || is(Tool::Rect)
            || is(Tool::Ellipse)
            || is(Tool::Pen)
            || is(Tool::Highlighter)
            || sel(|s| {
                matches!(
                    s,
                    Shape::Arrow { .. }
                        | Shape::Line { .. }
                        | Shape::Rect { .. }
                        | Shape::Ellipse { .. }
                        | Shape::Pen { .. }
                        | Shape::Highlight { .. }
                )
            }),
        text_size: is(Tool::Text)
            || is(Tool::Step)
            || sel(|s| matches!(s, Shape::Text { .. } | Shape::Step { .. })),
        redact: is(Tool::Redact) || sel(|s| matches!(s, Shape::Redact { .. })),
    }
}

fn swatch(rgb: [u8; 3], current: [u8; 3]) -> Element<'static, Message> {
    let color = IcedColor::from_rgb8(rgb[0], rgb[1], rgb[2]);
    let ring = if rgb == current { 3.0 } else { 1.0 };
    let chip = widget::container(
        widget::Space::new()
            .width(Length::Fixed(22.0))
            .height(Length::Fixed(22.0)),
    )
    .class(theme::Container::custom(move |t| {
        let c = t.cosmic();
        cosmic::iced::widget::container::Style {
            background: Some(Background::Color(color)),
            border: Border {
                radius: 11.0.into(),
                width: ring,
                color: if ring > 1.0 {
                    IcedColor::from(c.accent_color())
                } else {
                    IcedColor::from(c.bg_divider())
                },
            },
            ..Default::default()
        }
    }));
    widget::button::custom(chip)
        .padding(2)
        .on_press(Message::Color(rgb))
        .class(theme::Button::Transparent)
        .into()
}

/// The style controls for what the current tool draws.
fn style_controls(s: &Session) -> Element<'_, Message> {
    let rel = relevant(s);
    let mut col = widget::column::with_capacity(8)
        .spacing(12)
        .padding(12)
        .width(Length::Fixed(220.0));
    if rel.color {
        let swatches =
            SWATCHES
                .chunks(4)
                .fold(widget::column::with_capacity(8).spacing(2), |col, row| {
                    col.push(
                        row.iter()
                            .fold(widget::row::with_capacity(8).spacing(2), |r, c| {
                                r.push(swatch(*c, s.style.color))
                            }),
                    )
                });
        col = col.push(widget::text::caption("Color")).push(swatches);
    }
    if rel.thickness {
        col = col
            .push(widget::text::caption(format!(
                "Thickness  {:.0}",
                s.style.thickness
            )))
            .push(
                widget::slider(
                    1.0..=(24.0 * s.unit()).round(),
                    s.style.thickness,
                    Message::Thickness,
                )
                .step(1.0),
            );
    }
    if rel.text_size {
        col = col
            .push(widget::text::caption(format!(
                "Text size  {:.0}",
                s.style.text_size
            )))
            .push(
                widget::slider(
                    10.0..=(120.0 * s.unit()).round(),
                    s.style.text_size,
                    Message::TextSize,
                )
                .step(1.0),
            );
    }
    if rel.redact {
        let pick = |label: &'static str, r: RedactStyle| {
            let b = widget::button::text(label).on_press(Message::Redact(r));
            if s.style.redact == r {
                b.class(theme::Button::Suggested)
            } else {
                b.class(theme::Button::Standard)
            }
        };
        col = col.push(widget::text::caption("Redact")).push(
            widget::row::with_capacity(8)
                .spacing(6)
                .push(pick("Solid", RedactStyle::Solid))
                .push(pick("Blocks", RedactStyle::Blocks)),
        );
        if s.style.redact == RedactStyle::Blocks {
            col = col.push(widget::text::caption(
                "Blocks are random grays. Nothing underneath is used.",
            ));
        }
    }
    if !(rel.color || rel.thickness || rel.text_size || rel.redact) {
        col = col.push(widget::text::caption("Pick a tool, or select a mark."));
    }
    col.into()
}

fn toolbar<'a>(app: &'a App, s: &'a Session) -> Element<'a, Message> {
    let pad = if app.narrow { 3 } else { 6 };
    let mut row = widget::row::with_capacity(20)
        .spacing(if app.narrow { 0 } else { 4 })
        .align_y(Alignment::Center)
        .padding([6, if app.narrow { 4 } else { 8 }]);
    for t in Tool::ALL {
        let b = widget::button::icon(icons::tool(t))
            .on_press(Message::Tool(t))
            .padding(pad);
        let b = if s.tool == t {
            b.class(theme::Button::Suggested)
        } else {
            b
        };
        let tip = format!("{}  ({})", t.name(), t.key().to_ascii_uppercase());
        row = row.push(widget::tooltip(
            b,
            widget::text::body(tip),
            widget::tooltip::Position::Bottom,
        ));
    }
    // In a very narrow window the actions take a row of their own.
    let tools = app.two_rows.then(|| {
        std::mem::replace(
            &mut row,
            widget::row::with_capacity(8)
                .align_y(Alignment::Center)
                .padding([0, 4, 4, 4]),
        )
    });
    row = row.push(widget::Space::new().width(Length::Fill));
    if app.narrow {
        let button = widget::button::text("Style").on_press(Message::ToggleStyle);
        let base: Element<'_, Message> = button.into();
        row = row.push(if app.style_open {
            popover(base)
                .position(widget::popover::Position::Bottom)
                .popup(widget::container(style_controls(s)).class(theme::Container::Dialog(false)))
                .on_close(Message::ToggleStyle)
                .into()
        } else {
            base
        });
    }
    let named = |glyph: widget::icon::Handle, tip: &'static str, m: Option<Message>| {
        let b = widget::button::icon(glyph).padding(pad).on_press_maybe(m);
        widget::tooltip(
            b,
            widget::text::body(tip),
            widget::tooltip::Position::Bottom,
        )
    };
    row = row
        .push(named(
            widget::icon::from_name("edit-undo-symbolic")
                .symbolic(true)
                .into(),
            "Undo  (Ctrl+Z)",
            s.can_undo().then_some(Message::Undo),
        ))
        .push(named(
            widget::icon::from_name("edit-redo-symbolic")
                .symbolic(true)
                .into(),
            "Redo  (Ctrl+Shift+Z)",
            s.can_redo().then_some(Message::Redo),
        ))
        .push(named(
            widget::icon::from_name("edit-copy-symbolic")
                .symbolic(true)
                .into(),
            "Copy  (Ctrl+C)",
            Some(Message::Copy),
        ))
        .push(named(
            icons::copy_text(),
            "Copy text from the picture  (Ctrl+Shift+C)",
            Some(Message::CopyText),
        ))
        .push(named(icons::save(), "Save  (Ctrl+S)", Some(Message::Save)))
        .push(named(
            icons::save_as(),
            "Save as  (Ctrl+Shift+S)",
            Some(Message::SaveAsOpen),
        ));
    match tools {
        Some(tools) => widget::column::with_capacity(2)
            .push(tools)
            .push(row)
            .into(),
        None => row.into(),
    }
}

fn banner(app: &App) -> Option<Element<'_, Message>> {
    let b = app.banner.as_ref()?;
    let text = widget::text::body(b.text.clone()).width(Length::Fill);
    let row = widget::row::with_capacity(8)
        .spacing(8)
        .align_y(Alignment::Center)
        .push(text)
        .push(widget::button::text("Dismiss").on_press(Message::DismissBanner));
    let class = if b.error {
        theme::Container::Card
    } else {
        theme::Container::Secondary
    };
    Some(
        widget::container(row)
            .padding([6, 12])
            .width(Length::Fill)
            .class(class)
            .into(),
    )
}

pub fn content(app: &App) -> Element<'_, Message> {
    let Some(s) = &app.session else {
        let msg = app.open_error.clone().unwrap_or_default();
        let mut col = widget::column::with_capacity(8)
            .spacing(12)
            .padding(16)
            .align_x(Alignment::Center)
            .push(widget::text::title3("Cannot open this file"))
            .push(widget::text::body(msg))
            .push(
                widget::button::suggested("Open another picture...")
                    .on_press(Message::Run(Cmd::Open)),
            )
            .push(widget::button::standard("Close").on_press(Message::CloseDiscard));
        if let Some(b) = banner(app) {
            col = col.push(b);
        }
        return widget::container(col).center(Length::Fill).into();
    };
    let mut col = widget::column::with_capacity(8).push(toolbar(app, s));
    if let Some(b) = banner(app) {
        col = col.push(b);
    }
    let mut body = widget::row::with_capacity(8).push(crate::app::surface(app));
    if !app.narrow {
        body = body.push(
            widget::container(style_controls(s))
                .class(theme::Container::Secondary)
                .height(Length::Fill),
        );
    }
    col.push(body.height(Length::Fill)).into()
}

pub fn dialog(app: &App) -> Option<Element<'_, Message>> {
    match app.dialog.as_ref()? {
        Dialog::Close => Some(
            widget::dialog()
                .title("Save your changes?")
                .body(
                    "The picture has marks that are not saved yet. Saving puts them into the file.",
                )
                .primary_action(widget::button::suggested("Save").on_press(Message::CloseSave))
                .secondary_action(
                    widget::button::standard("Cancel").on_press(Message::DialogCancel),
                )
                .tertiary_action(
                    widget::button::destructive("Discard").on_press(Message::CloseDiscard),
                )
                .into(),
        ),
        Dialog::Replace(path) => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            Some(
                widget::dialog()
                    .title("Replace this file?")
                    .body(format!(
                        "{name} already exists. Replacing it cannot be undone."
                    ))
                    .primary_action(
                        widget::button::destructive("Replace").on_press(Message::ReplaceConfirm),
                    )
                    .secondary_action(
                        widget::button::standard("Cancel").on_press(Message::DialogCancel),
                    )
                    .into(),
            )
        }
        Dialog::SaveAs(path) => Some(
            widget::dialog()
                .title("Save as")
                .body("Where to save the picture. The name decides the format: .png or .jpg.")
                .control(
                    widget::text_input("File name", path.clone())
                        .on_input(Message::SaveAsText)
                        .on_submit(|_| Message::SaveAsConfirm),
                )
                .primary_action(widget::button::suggested("Save").on_press(Message::SaveAsConfirm))
                .secondary_action(
                    widget::button::standard("Cancel").on_press(Message::DialogCancel),
                )
                .into(),
        ),
    }
}
