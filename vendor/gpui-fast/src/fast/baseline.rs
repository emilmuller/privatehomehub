//! Lets `items_baseline` line up texts of different sizes by the line that their letters stand on.
//!
//! Taffy asks a leaf only for its size, and takes the bottom of what says nothing about a baseline. Smaller text beside
//! larger text was too low that way, because it has less room below its letters. Text says here where its first line
//! stands each time it's measured, and `fast/taffy.rs` hands that on with the size. Taffy keeps both together.

use std::cell::Cell;

use crate::{Pixels, WrappedLine};

thread_local! {
    /// From the top of the text that was just measured down to its baseline.
    static OF_TEXT: Cell<Option<Pixels>> = const { Cell::new(None) };
}

/// Text was measured, and this is how it is painted.
pub(crate) fn note(lines: &[WrappedLine], line_height: Pixels) {
    OF_TEXT.set(lines.first().map(|line| {
        let above = (line_height - line.ascent() - line.descent()) / 2.;
        above + line.ascent()
    }));
}

/// Forgets what came from a leaf that nobody asked about.
pub(crate) fn begin() {
    OF_TEXT.set(None);
}

/// Adds what the leaf has said since [`begin`], in device pixels. Both a box and the letters in it are painted on whole
/// pixels, so only a whole number of them between two boxes brings their letters onto the same line at every scale.
pub(crate) fn add_to(output: &mut taffy::LayoutOutput, scale_factor: f32) {
    if let Some(baseline) = OF_TEXT.take() {
        let baseline = crate::fast::glyphs::line_of_pixels(baseline.0 * scale_factor);
        output.baselines = taffy::Baselines::from_first(Some(baseline));
    }
}
