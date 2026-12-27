//! The next thing that is on: over the calendar, on the page of a person, and on Home.

use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, Window, div, px};
use hub_app::{seen_sign, words::capital};
use hub_client::protocol::Person;
use hub_ui::{ActiveStyle, Avatar, Icon, LEAST_FACE, Picture, StyledText, Tile, plate, region, words_below};
use hub_views::calendar::ahead::{self, Found};
use jiff::ZonedDateTime;

use crate::{open_event, tint::Tint};

/// One thing that is on. A click opens it.
pub(crate) fn line(index: usize, strong: bool, found: Found, now: &ZonedDateTime, cx: &App) -> Tile {
    let style = cx.style();
    let is_covered = found.title != found.occurrence.title;
    let Found { occurrence, title, color, icon, people, audience } = found;
    let it = occurrence.clone();
    let go = move |_: &ClickEvent, window: &mut Window, cx: &mut App| open_event(it.clone(), window, cx);
    let when = capital(&ahead::when(&occurrence, now.timestamp(), now.time_zone(), region()));
    let face = |person: &Person| Avatar::new(person.name.clone()).of(person.id).size(LEAST_FACE);
    let faces: Vec<_> = people.iter().take(4).map(face).collect();
    let sign = match icon {
        Some(icon) => Picture::new(&icon).size(px(20.)).into_any_element(),
        None if is_covered => Icon::Named("lock").size(px(18.)).into_any_element(),
        // Without a picture of its own it is a leaf of the calendar.
        None => {
            let day = now.time_zone().to_datetime(occurrence.starts_at).day();
            div().text_strong(&style).child(day.to_string()).into_any_element()
        }
    };
    let sign = plate(sign, Tint::of(&color, &style).plain.opacity(0.42));
    Tile::new(("next", index), format!("{title}. {when}"), go).child(
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(sign)
            .child(words_below(title, when, strong, cx))
            .child(div().flex().flex_none().gap(px(3.)).children(faces))
            .child(div().flex_1())
            .children((!is_covered).then(|| seen_sign(("next-seen", index), audience, cx))),
    )
}

/// One thing that is on, in a single line.
pub(crate) fn short_line(index: usize, found: Found, now: &ZonedDateTime, cx: &App) -> Tile {
    let style = cx.style();
    let c = &style.colors;
    let Found { occurrence, color, icon, audience, .. } = found;
    let it = occurrence.clone();
    let go = move |_: &ClickEvent, window: &mut Window, cx: &mut App| open_event(it.clone(), window, cx);
    let when = ahead::soon(&occurrence, now, region());
    let front = match icon {
        Some(icon) => Picture::new(&icon).size(px(16.)).into_any_element(),
        None => div().size(px(8.)).rounded_full().bg(Tint::of(&color, &style).plain).into_any_element(),
    };
    Tile::new(("soon", index), format!("{}. {when}", occurrence.title), go).child(
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(div().flex().flex_none().items_center().justify_center().size(px(16.)).child(front))
            .child(div().flex_1().min_w_0().truncate().text_body(&style).child(occurrence.title.clone()))
            .child(div().flex_none().text_caption(&style).text_color(c.text_secondary).child(when))
            .child(seen_sign(("soon-seen", index), audience, cx)),
    )
}
