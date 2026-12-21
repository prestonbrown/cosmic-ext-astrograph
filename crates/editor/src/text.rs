//! Reading the text in the picture and putting it on the clipboard.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use cosmic_ext_astrograph::editor::handover::Placed;
use cosmic_ext_astrograph::editor::marks::Rect;
use cosmic_ext_astrograph::editor::session::RenderJob;
use cosmic_ext_astrograph::ocr;

use crate::holders::hand_over_text_within_limit;

/// Reads the text in the result of `job`, or in `area` of it, and copies it. Blocks until done or canceled, so
/// call it from a blocking context. The pixels read are the flattened result: a redaction is already drawn in, so
/// what it hides is not read. `Err` is a sentence for the user.
pub fn read_and_copy(
    job: &RenderJob,
    area: Option<Rect>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    let pic = job
        .text_picture(area)
        .ok_or_else(|| "The area is outside the picture.".to_string())?;
    let text = ocr::recognize(&pic, cancel).map_err(|e| {
        eprintln!("{} text: {e:?}", crate::app::stamp());
        e.to_string()
    })?;
    let failed = || "The text could not be copied to the clipboard.".to_string();
    match hand_over_text_within_limit(text, true) {
        Ok(report) => {
            for f in &report.failures {
                eprintln!("{} clipboard: {f}", crate::app::stamp());
            }
            if matches!(report.placed, Placed::Service | Placed::Local) {
                Ok(())
            } else {
                Err(failed())
            }
        }
        Err(e) => {
            eprintln!("{} clipboard hand-over failed: {e}", crate::app::stamp());
            Err(failed())
        }
    }
}
