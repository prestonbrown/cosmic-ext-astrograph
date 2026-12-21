//! Reading the text in the picture and putting it on the clipboard.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use cosmic_ext_astrograph::editor::marks::Rect;
use cosmic_ext_astrograph::editor::session::RenderJob;
use cosmic_ext_astrograph::ocr;

/// Reads the text in the result of `job`, or in `area` of it. Blocks until done or canceled, so call it from a
/// blocking context. The pixels read are the flattened result: a redaction is already drawn in, so what it hides is
/// not read. `Err` is a sentence for the user. The text is copied by the window, and only if the picture has not
/// changed since.
pub fn read(
    job: &RenderJob,
    area: Option<Rect>,
    cancel: &Arc<AtomicBool>,
) -> Result<String, String> {
    let pic = job
        .text_picture(area)
        .ok_or_else(|| "The area is outside the picture.".to_string())?;
    ocr::recognize(&pic, cancel).map_err(|e| {
        eprintln!("{} text: {e:?}", crate::app::stamp());
        e.to_string()
    })
}
