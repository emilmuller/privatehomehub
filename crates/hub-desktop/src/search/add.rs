//! What the field adds: an event or a task. If it is clear that somebody wants that, all that was understood stands first,
//! and Enter saves it. Otherwise it is one line, and whoever chooses it sees the rest before anything is saved.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, SharedString, Window, div, px};
use hub_app::{Hit, half_written, keep_half_written, shown_in};
use hub_calendar_ui::{Added, CALENDAR, ToAdd, fill_in, turn_to};
use hub_ui::{ActiveStyle, Icon, StyledText};

use super::{Finder, Group, Look, SEARCH};

/// For how long it says that something was saved, before it closes.
const SAID: Duration = Duration::from_millis(900);
/// The same in the window that stays, where nothing else says it.
const SAID_LONGER: Duration = Duration::from_secs(4);

impl Finder {
    /// What somebody has not saved yet is there again, and the next letter begins something new.
    pub(super) fn go_on_with_begun(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(begun) = half_written(SEARCH, cx) else { return };
        self.words.update(cx, |words, cx| {
            words.set_value(begun, window, cx);
            words.select_all(window, cx);
        });
        self.look(cx);
    }

    /// What somebody only looks for is not worth keeping.
    pub(super) fn keep_begun(&self, cx: &mut Context<Self>) {
        let words = if self.to_add.read(cx).is_likely() { self.words.read(cx).value() } else { "".into() };
        keep_half_written(SEARCH, words, cx);
    }

    pub(super) fn hear(&mut self, _: &Entity<ToAdd>, added: &Added, window: &mut Window, cx: &mut Context<Self>) {
        keep_half_written(SEARCH, "", cx);
        let (place, day) = match added {
            Added::Event(event) => (event.details.calendar, Some(event.details.when.start().date())),
            Added::Planned { calendar, day } => (*calendar, Some(*day)),
            Added::Tasks { list, .. } => (*list, None),
            Added::Edit(details) => {
                let details = *details.clone();
                if self.stays() {
                    self.begin_again(window, cx);
                }
                self.leave()(window, cx);
                return fill_in(details, cx);
            }
        };
        let name = self.to_add.read(cx).name_of(place).unwrap_or_default();
        self.said = Some(format!("Added to {name}").into());
        // Whoever looks at the calendar sees it there.
        let from = self.from.filter(|from| shown_in(from.window_id(), cx).is_some_and(|key| key == CALENDAR.id));
        if let Some((from, day)) = from.zip(day) {
            cx.defer(move |cx| drop(from.update(cx, |_, window, cx| turn_to(day, window, cx))));
        }
        let stays = self.stays();
        if stays {
            self.begin_again(window, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(if stays { SAID_LONGER } else { SAID }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.said = None;
                cx.notify();
                this.leave()(window, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// The line for it, or all that was understood. Says whether it goes first.
    pub(super) fn to_add(&self, cx: &App) -> Option<(Group, bool)> {
        let to_add = self.to_add.read(cx);
        let short = to_add.in_short(cx)?;
        let is_likely = to_add.is_likely();
        let title = format!("Add to {}: {}", short.place, short.title);
        let hit = Hit::new(Icon::Add, title, short.detail, |_, _| {});
        Some((Group { look: Look::Add, ..Group::new("", vec![hit]) }, is_likely))
    }

    /// Whether all of it is shown, and not only a line.
    pub(super) fn shows_all_to_add(&self, cx: &App) -> bool {
        self.opens_to_add || self.to_add.read(cx).is_likely()
    }

    /// Whether Enter saves it, and Tab goes through the places it can go to.
    pub(super) fn is_at_add(&self, cx: &App) -> bool {
        let chosen = self.marked().and_then(|marked| self.group_at(marked, cx));
        chosen.is_some_and(|(group, _)| group.look == Look::Add) && self.shows_all_to_add(cx)
    }

    pub(super) fn take_to_add(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.shows_all_to_add(cx) {
            return self.to_add.update(cx, ToAdd::add);
        }
        self.opens_to_add = true;
        self.choose(index, cx);
    }

    /// All that was understood, with the places it can go to.
    pub(super) fn card_to_add(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let is_marked = self.marked() == Some(index);
        let preview = self.to_add.update(cx, |to_add, cx| to_add.preview(cx));
        let style = cx.style();
        let c = &style.colors;
        div()
            .id(("hit", index))
            .flex_none()
            .p(px(14.))
            .rounded(style.metrics.control_radius)
            .bg(c.subtle_hover)
            .border_1()
            .border_color(if is_marked { c.accent } else { c.divider })
            .on_mouse_move(cx.listener(move |this, _, _, cx| this.point_at(index, cx)))
            .children(preview)
            .into_any_element()
    }
}

/// That it is saved, and where.
pub(super) fn saved(words: SharedString, cx: &App) -> Div {
    let style = cx.style();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .child(Icon::Check.size(px(18.)).text_color(style.colors.added_line))
        .child(div().text_body(&style).child(words))
}
