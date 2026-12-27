//! What stands next to a date instead of among the events, such as the weather.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, SharedString, div, px, white};
use hub_client::protocol::calendar::{CalendarContent, Occurrence};
use hub_ui::{ActiveStyle, Reachable as _, StyledText, pt};
use jiff::civil::Date;

use crate::page::CalendarPage;

/// Between one mark and the next.
pub const GAP: f32 = 7.;
/// An average letter of the small text.
fn letter() -> f32 {
    pt(6.6).into()
}

/// The marks of a day that fit into `room`, each with its icon and its few words. Where the weather of several places
/// is there, each says which one it is. When the words of all of them do not fit, only the icons are there. A click
/// tells more.
pub fn marks(
    page: &CalendarPage,
    day: Date,
    size: f32,
    room: f32,
    on_photo: bool,
    cx: &mut Context<CalendarPage>,
) -> Vec<AnyElement> {
    let style = cx.style();
    let calendar = |mark: &Occurrence| page.calendars.iter().find(|calendar| calendar.id == mark.calendar);
    let source = |mark: &Occurrence| match &calendar(mark)?.details.content {
        CalendarContent::Provided { by, .. } => Some(by.clone()),
        _ => None,
    };
    let mut marks = page.marks(day);
    let sources: Vec<_> = marks.iter().filter_map(source).collect();
    let is_one_of_many = |mark: &Occurrence| {
        source(mark).is_some_and(|source| sources.iter().filter(|other| **other == source).count() > 1)
    };
    let with_place = |mark: &Occurrence| match calendar(mark).filter(|_| is_one_of_many(mark)) {
        Some(calendar) => format!("{}: {}", calendar.details.name, mark.title),
        None => mark.title.clone(),
    };
    let width = |words: &String| size + 4. + words.chars().count() as f32 * letter() + GAP;
    let fits = |words: &[String]| words.iter().map(width).sum::<f32>() <= room;
    let mut words: Vec<String> = marks.iter().map(with_place).collect();
    if !fits(&words) {
        // Nobody can tell the weather of three places apart without their names. The first place is the one that counts.
        let mut seen = Vec::new();
        marks.retain(|mark| {
            let Some(by) = source(mark) else { return true };
            let is_new = !seen.contains(&by);
            seen.push(by);
            is_new
        });
        words = marks.iter().map(|mark| mark.title.clone()).collect();
    }
    let with_words = fits(&words);
    let fit = if with_words { marks.len() } else { (room / (size + GAP)) as usize };
    let marks = marks.into_iter().zip(words).take(fit).enumerate().map(|(index, (mark, words))| {
        let words = SharedString::from(words);
        let icon = page.icon(&mark, size);
        // One without an icon has nothing else to show.
        let with_words = with_words || icon.is_none();
        let tip = words.clone();
        div()
            .id(SharedString::from(format!("mark-{day}-{index}")))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .rounded(px(4.))
            .hover(|this| this.opacity(0.75))
            .announced(words.clone())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open(&mark, window, cx);
            }))
            .children(icon)
            .when(with_words, |this| {
                let words = div().text_caption(&style).child(words);
                this.child(words.when(on_photo, |this| this.text_color(white())))
            })
            .when(!with_words, |this| this.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
            .into_any_element()
    });
    marks.collect()
}
