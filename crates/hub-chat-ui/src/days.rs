//! How chats say when something was.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, FontWeight, SharedString, div, px};
use hub_ui::{ActiveStyle, StyledText};
use jiff::{ToSpan, ZonedDateTime, civil::Date};

/// Such as `Today`, `Tuesday` or `4 March`.
pub fn day_name(day: Date, today: Date) -> String {
    if day == today {
        "Today".into()
    } else if day == today.saturating_sub(1.day()) {
        "Yesterday".into()
    } else if day < today && day > today.saturating_sub(7.days()) {
        day.strftime("%A").to_string()
    } else if day.year() == today.year() {
        day.strftime("%A %-d %B").to_string()
    } else {
        day.strftime("%-d %B %Y").to_string()
    }
}

/// When something was, as short as it can be, for lists.
pub fn short_time(at: jiff::Timestamp, now: &ZonedDateTime) -> String {
    let then = at.to_zoned_datetime(now.time_zone().clone());
    let (day, today) = (then.date(), now.date());
    if day == today {
        then.strftime("%H:%M").to_string()
    } else if day == today.saturating_sub(1.day()) {
        "Yesterday".into()
    } else if day > today.saturating_sub(7.days()) {
        day.strftime("%a").to_string()
    } else if day.year() == today.year() {
        day.strftime("%-d %b").to_string()
    } else {
        day.strftime("%-d %b %Y").to_string()
    }
}

/// Stands between two days.
pub fn between(words: SharedString, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    div()
        .w_full()
        .flex()
        .justify_center()
        .child(
            div()
                .px(px(12.))
                .py(px(4.))
                .rounded_full()
                .bg(c.subtle_hover)
                .text_caption(&style)
                .font_weight(FontWeight::MEDIUM)
                .child(words),
        )
        .into_any_element()
}
