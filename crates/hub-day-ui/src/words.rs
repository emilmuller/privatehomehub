//! The day in one or two sentences, with what they are about to click on.

use std::ops::Range;

use gpui_kit::prelude::*;
use gpui_kit::{HighlightStyle, Hsla, InteractiveText, UnderlineStyle, div, px};
use hub_client::protocol::{day::Brief, notices::Thing};

use crate::open;

/// Takes the size of whatever it is put in. The colour is up to what is behind it, which can be a photo.
pub fn in_words(brief: &Brief, color: Hsla) -> impl IntoElement + use<> {
    let (mut at, mut links) = (0, Vec::<(Range<usize>, Thing)>::new());
    for piece in &brief.pieces {
        let range = at..at + piece.text.len();
        at = range.end;
        links.extend(piece.opens.clone().map(|thing| (range, thing)));
    }
    // A fine line, because a sentence with bright links in it is hard to read.
    let link = HighlightStyle {
        underline: Some(UnderlineStyle { thickness: px(1.), color: Some(color.opacity(0.5)), wavy: false }),
        ..Default::default()
    };
    let text = gpui_kit::StyledText::new(brief.text());
    let text = text.with_highlights(links.iter().map(|(range, _)| (range.clone(), link)));
    let (ranges, things): (Vec<_>, Vec<_>) = links.into_iter().unzip();
    let text = InteractiveText::new("day-in-words", text)
        .on_click(ranges, move |index, window, cx| open(&things[index], window, cx));
    div().text_color(color).child(text)
}
