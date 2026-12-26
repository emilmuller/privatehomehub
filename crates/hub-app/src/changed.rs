//! What is different about things, for people: what each one said before, and what it says now.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, HighlightStyle, Pixels, SharedString, StrikethroughStyle, StyledText as Marked,
    Window, div, px,
};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        changes::{Change, ChangedThing, Field, How, Said},
        search::Named,
    },
};
use hub_ui::{ActiveStyle, Button, Colors, Icon, Kind, Region, StyledText, pt, region};
use uuid::Uuid;

use crate::{AccessChip, Account, icon_of_kind, words::capital};

/// Wide enough for the names that most fields have, so that what they say begins at the same place.
fn names_wide() -> Pixels {
    pt(76.)
}

/// How much is taken from the color of what is no longer true.
const FADED: f32 = 0.4;

/// Every thing with all that is different about it. `more` is how many there are besides those. `audience` is
/// who can see them with the change, unless somebody has chosen others since.
pub fn changed_things(things: &[ChangedThing], more: usize, audience: Option<Audience>, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let things = things.iter().map(|thing| {
        let how = match thing.how {
            How::Added => "Added",
            How::Changed => "Changed",
            How::Deleted => "Deleted",
        };
        let name = if thing.name.is_empty() { capital(&thing.kind) } else { thing.name.clone() };
        let access = audience.zip(thing.id).filter(|_| thing.how != How::Deleted).map(|(audience, id)| {
            let sign = SharedString::from(format!("changed-access-{id}"));
            div().flex_none().self_center().child(AccessChip::new(sign, Named::thing(id), audience).plain())
        });
        let fields = thing.fields.iter().map(|field| {
            div()
                .flex()
                .gap(px(10.))
                .text_caption(&style)
                .child(div().flex_none().min_w(names_wide()).text_color(c.text_tertiary).child(field.name.clone()))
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
                            .child(div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(how))
                            .children(access),
                    )
                    .children(fields),
            )
    });
    let more = (more > 0)
        .then(|| div().pl(px(26.)).text_caption(&style).text_color(c.text_secondary).child(format!("And {more} more")));
    div().flex().flex_col().gap(px(10.)).children(things.collect::<Vec<_>>()).children(more)
}

/// All that is different after a change, with the way back for whoever may go it. `turn` undoes it, or does it again.
pub fn change_details(
    change: &Change,
    is_busy: bool,
    turn: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let (words, icon) = if change.undone.is_some() { ("Redo", Icon::Refresh) } else { ("Undo", Icon::Undo) };
    let button = change.can_undo.then(|| {
        let id = SharedString::from(format!("turn-{}", change.id));
        Button::new(id, words).icon(icon).kind(Kind::Subtle).busy(is_busy).on_click(turn)
    });
    let undone = change.undone.as_ref().map(|undone| {
        let words = match &undone.by {
            Some(by) if by.id != cx.global::<Account>().me.person.id => format!("Undone by {}", by.name),
            _ => "Undone".into(),
        };
        div().pl(px(26.)).text_caption(&style).text_color(style.colors.text_secondary).child(words)
    });
    let things = changed_things(&change.things, change.more, Some(change.audience), cx);
    div()
        .id(change.id)
        .flex()
        .items_start()
        .gap(px(12.))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).child(things).children(undone))
        .children(button)
        .into_any_element()
}

/// Undoes a change, or does it again if it is undone. Comes back with what to say if not all of it went back.
pub async fn turn_back(session: Session, change: Uuid, is_undone: bool) -> Result<Option<SharedString>, Error> {
    let reverted = match is_undone {
        true => session.redo_change(change).await?,
        false => session.undo_change(change).await?,
    };
    Ok((reverted.stayed > 0).then(|| "Parts of it stayed, because someone has changed them since.".into()))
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
