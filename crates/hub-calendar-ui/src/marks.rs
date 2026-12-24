//! What stands next to a date instead of among the events, such as the weather.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, SharedString, div, px};
use hub_client::protocol::calendar::{CalendarContent, Occurrence};
use hub_ui::{ActiveStyle, StyledText};
use jiff::civil::Date;

use crate::page::CalendarPage;

/// Between one mark and the next.
pub const GAP: f32 = 7.;
/// An average letter of the small text.
const LETTER: f32 = 6.6;

/// The marks of a day that fit into `room`, each with its icon and its few words. When the words of all of them do not
/// fit, only the icons are there. A click tells more.
pub fn marks(page: &CalendarPage, day: Date, size: f32, room: f32, cx: &mut Context<CalendarPage>) -> Vec<AnyElement> {
    let style = cx.style();
    let mut marks = page.marks(day);
    let width = |mark: &Occurrence| size + 4. + mark.title.chars().count() as f32 * LETTER + GAP;
    let fits = |marks: &[Occurrence]| marks.iter().map(width).sum::<f32>() <= room;
    if !fits(&marks) {
        // Nobody can tell the weather of three places apart by three small icons. The first place is the one that counts.
        let mut seen = Vec::new();
        marks.retain(|mark| {
            let calendar = page.calendars.iter().find(|calendar| calendar.id == mark.calendar);
            let Some(CalendarContent::Provided { by, .. }) = calendar.map(|calendar| &calendar.details.content) else {
                return true;
            };
            let is_new = !seen.contains(by);
            seen.push(by.clone());
            is_new
        });
    }
    let with_words = fits(&marks);
    let fit = if with_words { marks.len() } else { (room / (size + GAP)) as usize };
    let marks = marks.into_iter().take(fit).enumerate().map(|(index, mark)| {
        let words = SharedString::from(mark.title.clone());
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
            .cursor_pointer()
            .hover(|this| this.opacity(0.75))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open(&mark, window, cx);
            }))
            .children(icon)
            .when(with_words, |this| this.child(div().text_caption(&style).child(words)))
            .when(!with_words, |this| this.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
            .into_any_element()
    });
    marks.collect()
}
