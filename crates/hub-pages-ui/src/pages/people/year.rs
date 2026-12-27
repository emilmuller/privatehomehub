//! The year at home: everybody's birthday in the month where it is.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, FontWeight, Role, SharedString, Window, div, px, relative};
use hub_app::{HomePeople, words::capital};
use hub_client::Birthday;
use hub_ui::{ActiveStyle, Avatar, CARD_EDGE, Card, Reachable, StyledText, heading};
use jiff::civil::{Date, date};
use uuid::Uuid;

use super::first_name;

/// When it is, seen from today, such as `Emma turns 15 in 16 days`.
pub fn soon(birthday: &Birthday, today: Date, cx: &App) -> Option<String> {
    let name = first_name(HomePeople::name(birthday.person, cx)?);
    let words = &birthday.words;
    Some(match (birthday.day - today).get_days() {
        ..=0 => format!("{name} {words} today!"),
        1 => format!("{name} {words} tomorrow"),
        days @ 2..=60 => format!("{name} {words} in {days} days"),
        _ => format!("{name} {words} on {}", birthday.day.strftime("%-d %B")),
    })
}

/// `open` goes to the page of somebody.
pub fn draw<Open: Fn(Uuid, &mut App) + Clone + 'static>(
    birthdays: &[Birthday],
    today: Date,
    open: Open,
    cx: &App,
) -> impl IntoElement + use<Open> {
    let style = cx.style();
    let c = &style.colors;
    let next = birthdays.iter().min_by_key(|birthday| birthday.day);
    let months = (1..=12).map(|month| {
        let is_now = month == today.month();
        let mut here: Vec<_> = birthdays.iter().filter(|birthday| birthday.day.month() == month).collect();
        here.sort_by_key(|birthday| birthday.day.day());
        let faces = here.into_iter().filter_map(|birthday| {
            let id = birthday.person;
            let name: SharedString = HomePeople::name(id, cx)?.to_owned().into();
            let words = format!("{} {} on {}", first_name(&name), birthday.words, birthday.day.strftime("%A %-d %B"));
            let words = SharedString::from(words);
            let is_next = next.is_some_and(|next| next.person == id);
            let open = open.clone();
            let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| open(id, cx);
            Some(
                div()
                    .id(gpui_kit::ElementId::Uuid(id))
                    .role(Role::Link)
                    .aria_label(words.clone())
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(3.))
                    .hover(|this| this.opacity(0.85))
                    .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
                    .reachable(cx)
                    .on_click(open)
                    .child(
                        div()
                            .p(px(2.))
                            .rounded_full()
                            .border_2()
                            .border_color(if is_next { c.accent } else { gpui_kit::transparent_black() })
                            .child(Avatar::new(name).of(id).size(px(34.))),
                    )
                    .child(
                        div()
                            .text_caption(&style)
                            .text_color(if is_next { c.accent_text } else { c.text_secondary })
                            .child(birthday.day.day().to_string()),
                    ),
            )
        });
        let name = date(2000, month, 1).strftime("%b").to_string();
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .text_caption(&style)
                    .map(|this| match is_now {
                        true => this.text_color(c.accent_text).font_weight(FontWeight::SEMIBOLD),
                        false => this.text_color(c.text_tertiary),
                    })
                    .child(name),
            )
            // Where the line goes.
            .child(div().h(px(9.)))
            .children(faces)
    });
    // How much of the year is over.
    let gone = f32::from(today.day_of_year() - 1) / f32::from(today.days_in_year());
    let line = div()
        .absolute()
        .top(px(24.))
        .left_0()
        .right_0()
        .h(px(9.))
        .child(div().absolute().top(px(4.)).left_0().right_0().h(px(1.)).bg(c.edge))
        .child(
            div().absolute().top(px(3.)).left_0().w(relative(gone)).h(px(3.)).rounded_full().bg(c.accent.opacity(0.35)),
        )
        .child(div().absolute().top_0().left(relative(gone)).ml(px(-4.)).size(px(9.)).rounded_full().bg(c.accent));
    let coming = next.and_then(|next| soon(next, today, cx)).map(|words| {
        let words = div().min_w_0().pr(CARD_EDGE).truncate().child(capital(&words));
        words.text_caption(&style).text_color(c.text_secondary)
    });
    let head = div().flex().items_baseline().justify_between().gap(px(12.)).child(heading("Birthdays", "", cx));
    let year = div().relative().flex().w_full().min_h(px(96.)).child(line).children(months);
    div().flex().flex_col().gap(px(10.)).child(head.children(coming)).child(Card::new().child(year))
}
