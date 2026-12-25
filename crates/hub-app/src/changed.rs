//! What is different about things, for people: what each one said before, and what it says now.

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, HighlightStyle, StrikethroughStyle, StyledText as Marked, div, px};
use hub_client::protocol::changes::{ChangedThing, Field, How, Said};
use hub_ui::{ActiveStyle, Colors, Region, StyledText, region};

use crate::{icon_of_kind, words::capital};

/// Wide enough for the names that most fields have, so that what they say begins at the same place.
const NAMES: f32 = 76.;
/// How much is taken from the color of what is no longer true.
const FADED: f32 = 0.4;

/// Every thing with all that is different about it. `more` is how many there are besides those.
pub fn changed_things(things: &[ChangedThing], more: usize, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let things = things.iter().map(|thing| {
        let how = match thing.how {
            How::Added => "Added",
            How::Changed => "Changed",
            How::Deleted => "Deleted",
        };
        let name = if thing.name.is_empty() { capital(&thing.kind) } else { thing.name.clone() };
        let fields = thing.fields.iter().map(|field| {
            div()
                .flex()
                .gap(px(10.))
                .text_caption(&style)
                .child(div().flex_none().min_w(px(NAMES)).text_color(c.text_tertiary).child(field.name.clone()))
                .child(div().flex_1().min_w_0().text_color(c.text).child(marked(field, region(), c)))
        });
        div()
            .flex()
            .gap(px(10.))
            .child(icon_of_kind(&thing.kind).size(px(16.)).mt(px(2.)).text_color(c.text_secondary))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(8.))
                            .child(div().min_w_0().text_body(&style).child(name))
                            .child(div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(how)),
                    )
                    .children(fields),
            )
    });
    let more = (more > 0)
        .then(|| div().pl(px(26.)).text_caption(&style).text_color(c.text_secondary).child(format!("And {more} more")));
    div().flex().flex_col().gap(px(10.)).children(things.collect::<Vec<_>>()).children(more)
}

/// All of it in one line, such as `Start: 6 January at 14:15 → 7 January at 10:00`.
pub fn told(field: &Field) -> String {
    let said = |said: &Said| said_in(said, region());
    let name = &field.name;
    match (&field.was, &field.became) {
        (Some(was), Some(became)) => format!("{name}: {} → {}", said(was), said(became)),
        (None, Some(became)) => format!("{name}: {}", said(became)),
        (Some(was), None) => format!("{name}: {} (removed)", said(was)),
        (None, None) => format!("{name} changed"),
    }
}

/// What it said before is crossed out.
fn marked(field: &Field, region: &Region, c: &Colors) -> Marked {
    let was = field.was.as_ref().map(|said| said_in(said, region)).unwrap_or_default();
    let became = field.became.as_ref().map(|said| said_in(said, region)).unwrap_or_default();
    let text = match (was.is_empty(), became.is_empty()) {
        (false, false) => format!("{was} → {became}"),
        (true, true) => "Changed".into(),
        _ => format!("{was}{became}"),
    };
    // Faded instead of in another color, because colors that let something through would be mixed.
    let old = |line| HighlightStyle { fade_out: Some(FADED), strikethrough: line, ..HighlightStyle::default() };
    let line = StrikethroughStyle { thickness: px(1.), color: Some(c.text_tertiary) };
    let mut looks = Vec::new();
    if !was.is_empty() {
        looks.push((0..was.len(), old(Some(line))));
        looks.push((was.len()..text.len() - became.len(), old(None)));
    }
    Marked::new(text).with_highlights(looks)
}

fn said_in(said: &Said, region: &Region) -> String {
    match said {
        Said::Text(text) => text.split_whitespace().collect::<Vec<_>>().join(" "),
        Said::Day(day) => day.strftime("%-d %B %Y").to_string(),
        Said::Time(at) => format!("{} at {}", at.strftime("%-d %B"), region.time(at.time())),
    }
}
