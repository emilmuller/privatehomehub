//! Going through the messages of a chat with the keyboard, which is also how a screen reader reads them one by one.

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::prelude::*;
use gpui_kit::{
    Action, AnyElement, App, BorderStyle, Bounds, DispatchPhase, Div, Entity, FocusHandle, HitboxBehavior,
    KeyDownEvent, MouseDownEvent, Pixels, Role, SharedString, Stateful, Window, actions, canvas, div, outline, point,
    px, size,
};

use crate::{ActiveStyle, chat::in_front_of, choose::is_for_menu, focus::scroll_by, in_view::way_to};

actions!(
    messages,
    [
        /// The arrow up in the empty field for the next message leads to the messages. The page with both sees to it.
        ToMessages
    ]
);

/// Escape leads back to the field, and so does typing, as everybody expects it who came to the messages by mistake. What
/// was typed belongs into the field.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = messages, no_json)]
pub struct ToField(pub SharedString);

/// How many messages the page keys go up or down.
const PAGE: usize = 8;

/// All messages of a chat are one stop for the Tab key. The arrow keys go from one to the next, Home and End to the first
/// and the last. The Tab key goes on to what is in the message, such as a link or a photo, and passes over what is in the
/// others. Escape leads from there back to the message.
///
/// Put [`Self::around`] around the messages, and [`Self::row`] around each one. What a message says to a screen reader is
/// all the text in it, so whoever wrote it has to stand there as well, see [`only_said`].
#[derive(Clone)]
pub struct MessageKeys {
    focus: FocusHandle,
    here: Rc<Cell<Option<Here>>>,
    /// How many more frames may pass until the message that the keyboard went to is in view.
    looks: Rc<Cell<u8>>,
    spot: Rc<Cell<Bounds<Pixels>>>,
}

/// Where the arrow keys go: a place in the list, and the number of the row there.
type Stop = (usize, u64);

/// The message that the keyboard is at.
#[derive(Clone, Copy)]
struct Here {
    row: u64,
    /// Where it was, for when it is gone.
    place: usize,
    /// The list goes to its end for it, and stays there when more comes.
    is_newest: bool,
}

impl Here {
    fn at(stop: usize, stops: &[Stop]) -> Self {
        let (place, row) = stops[stop];
        Self { row, place, is_newest: stop + 1 == stops.len() }
    }

    /// Which of the `stops` that there are now it is. Two can say the same, such as the day. If it is gone, another one
    /// is in its place.
    fn among(self, stops: &[Stop]) -> Option<usize> {
        let same = stops.iter().enumerate().filter(|(_, (_, row))| *row == self.row);
        let same = same.min_by_key(|(_, (place, _))| place.abs_diff(self.place)).map(|(stop, _)| stop);
        same.or_else(|| {
            let after = stops.iter().position(|(place, _)| *place >= self.place);
            after.or(stops.len().checked_sub(1))
        })
    }
}

impl MessageKeys {
    pub fn new(cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true).tab_index(0),
            here: Rc::default(),
            looks: Rc::default(),
            spot: Rc::default(),
        }
    }

    /// The keyboard comes to the messages and begins with the newest, or with what somebody has scrolled to.
    pub fn begin(&self, window: &mut Window, cx: &mut App) {
        self.here.set(None);
        self.focus(window, cx);
    }

    /// It comes back to where it was.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    /// `messages` show the `rows`, each of which has a number that stays the same wherever it moves, or none if there is
    /// nothing to read in it. `on_open` is for Enter and the menu key, and gets the row and where it is. It says whether
    /// there is something to do with it.
    pub fn around(
        &self,
        rows: impl IntoIterator<Item = Option<u64>>,
        scroller: &Entity<MessageScrollerState>,
        messages: impl IntoElement,
        on_open: impl Fn(u64, Bounds<Pixels>, &mut Window, &mut App) -> bool + 'static,
        window: &Window,
        cx: &App,
    ) -> Stateful<Div> {
        let stops: Vec<Stop> = rows.into_iter().enumerate().filter_map(|(place, row)| Some((place, row?))).collect();
        let stop = self.here.get().and_then(|here| here.among(&stops));
        let stop = stop.or_else(|| {
            // Somebody comes to them for the first time, and begins with the newest, or with what they see.
            let last = stops.len().checked_sub(1).filter(|_| self.focus.is_focused(window))?;
            let scroller = scroller.read(cx);
            let top = scroller.logical_scroll_top();
            let first = top.item_ix + usize::from(top.offset_in_item > px(0.));
            let seen = stops.iter().position(|(place, _)| *place >= first).filter(|_| scroller.is_scrolled_up());
            Some(seen.unwrap_or(last))
        });
        let here = stop.map(|stop| Here::at(stop, &stops));
        self.here.set(here);
        let (keys, view, moved) = (self.clone(), window.current_view(), scroller.clone());
        let on_key = move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            let with = event.keystroke.modifiers;
            let key = event.keystroke.key.as_str();
            if with.control || with.alt || with.platform {
                return;
            }
            // A button in a message has the keys for itself.
            if !keys.focus.is_focused(window) {
                if key == "escape" && keys.here.get().is_some() {
                    keys.focus(window, cx);
                    cx.stop_propagation();
                }
                return;
            }
            let Some(here) = keys.here.get() else { return };
            let stop = here.among(&stops);
            if let Some(stop) = stop.and_then(|stop| goes_to(key, stop, stops.len())) {
                let here = Here::at(stop, &stops);
                keys.here.set(Some(here));
                keys.looks.set(3);
                if here.is_newest {
                    moved.update(cx, |scroller, cx| scroller.scroll_to_end(cx));
                }
                cx.notify(view);
                return cx.stop_propagation();
            }
            let letters = event.keystroke.key_char.as_deref().filter(|typed| is_for_field(typed));
            let typed = if key == "escape" { Some("") } else { letters };
            if let Some(to_field) = typed.map(|typed| ToField(typed.to_owned().into()))
                && window.is_action_available(&to_field, cx)
            {
                window.dispatch_action(Box::new(to_field), cx);
                return cx.stop_propagation();
            }
            let opens = key == "enter" && !event.is_held || is_for_menu(&event.keystroke);
            if opens && on_open(here.row, keys.spot.get(), window, cx) {
                cx.stop_propagation();
            }
        };
        div()
            .id("messages-by-key")
            .role(Role::List)
            .aria_label("Messages")
            .size_full()
            .track_focus(&self.focus)
            .aria_stays_at_row(here.is_some())
            .on_key_down(on_key)
            .child(leaves_keys())
            .child(messages)
            .child(self.leads_to(here, scroller))
    }

    /// One of the messages, or something else that stands between them, such as the day.
    pub fn row(&self, row: u64, content: impl IntoElement) -> Stateful<Div> {
        self.row_to_answer(row, content).passes_tab(!self.is_at(row))
    }

    fn is_at(&self, row: u64) -> bool {
        self.here.get().is_some_and(|here| here.row == row)
    }

    /// One that the Tab key leads to wherever the arrow keys are, because it waits for an answer.
    pub fn row_to_answer(&self, row: u64, content: impl IntoElement) -> Stateful<Div> {
        let is_here = self.is_at(row);
        let whole = div().id(("message", row)).role(Role::ListItem).relative().w_full();
        // The mark comes first, because the Tab key goes on from there.
        whole.when(is_here, |this| this.aria_active_descendant_of(&self.focus).child(self.mark())).child(content)
    }

    /// Around the message that the keyboard is at. It keeps it in view.
    fn mark(&self) -> impl IntoElement + use<> {
        let (looks, spot, focus) = (self.looks.clone(), self.spot.clone(), self.focus.clone());
        let is_newest = self.here.get().is_some_and(|here| here.is_newest);
        canvas(
            move |bounds, window, cx| {
                spot.set(bounds);
                if looks.take() == 0 || is_newest {
                    return;
                }
                let (above, below) = in_front_of(window);
                let all = window.content_mask().bounds;
                let seen = size(all.size.width, all.size.height - above - below);
                let by = way_to(bounds, Bounds::new(all.origin + point(px(0.), above), seen));
                if by != px(0.) {
                    scroll_by(-by, all.center(), window, cx);
                }
            },
            move |bounds, (), window, cx| {
                window.insert_tab_stop(&focus);
                if focus.is_focused(window) && window.last_input_was_keyboard() {
                    let style = cx.style();
                    let around = bounds.dilate(px(4.));
                    let ring = outline(around, style.colors.focus_outer.opacity(0.6), BorderStyle::Solid);
                    window.paint_quad(ring.corner_radii(style.metrics.card_radius).border_widths(px(2.)));
                }
            },
        )
        .absolute()
        .inset_0()
    }

    /// Only the messages in view are drawn. If the one that the keyboard went to isn't, the others move until it is.
    fn leads_to(&self, here: Option<Here>, scroller: &Entity<MessageScrollerState>) -> AnyElement {
        let (looks, scroller) = (self.looks.clone(), scroller.clone());
        let look = move |_, window: &mut Window, cx: &mut App| {
            let (Some(here), Some(left)) = (here, looks.get().checked_sub(1)) else { return };
            looks.set(left);
            if here.is_newest {
                return;
            }
            window.defer(cx, move |_, cx| {
                scroller.update(cx, |scroller, cx| scroller.scroll_to_item(here.place.saturating_sub(1), cx));
            });
        };
        canvas(look, |_, (), _, _| {}).absolute().into_any_element()
    }
}

/// A click between the messages leaves the keyboard where it is, which is mostly the field for the next one. It comes
/// before them, so that what is in a message gets the click first.
fn leaves_keys() -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        |_, hitbox, window, _| {
            window.on_mouse_event(move |_: &MouseDownEvent, phase, window, _| {
                if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                    window.prevent_default();
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

fn is_for_field(typed: &str) -> bool {
    !typed.is_empty() && !typed.contains(|letter: char| letter.is_whitespace() || letter.is_control())
}

fn goes_to(key: &str, at: usize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match key {
        "up" => at.saturating_sub(1),
        "down" => (at + 1).min(last),
        "pageup" => at.saturating_sub(PAGE),
        "pagedown" => (at + PAGE).min(last),
        "home" => 0,
        "end" => last,
        _ => return None,
    })
}

/// Words that only a screen reader says, where people see the same in another way: who wrote a message, by the side that
/// it is on.
pub fn only_said(words: impl Into<SharedString>) -> impl IntoElement {
    let words = words.into();
    canvas(move |bounds, window, _| window.say(words, bounds), |_, (), _, _| {}).absolute().inset_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_stay_in_the_messages() {
        assert_eq!(goes_to("up", 0, 3), Some(0));
        assert_eq!(goes_to("up", 2, 3), Some(1));
        assert_eq!(goes_to("down", 2, 3), Some(2));
        assert_eq!(goes_to("pageup", 20, 30), Some(12));
        assert_eq!(goes_to("end", 0, 3), Some(2));
        assert_eq!(goes_to("down", 0, 0), None);
        assert_eq!(goes_to("a", 0, 3), None);
    }

    #[test]
    fn letters_are_for_the_field() {
        assert!(is_for_field("H") && is_for_field("é") && is_for_field("?"));
        assert!(!is_for_field("\n") && !is_for_field(" ") && !is_for_field(""));
    }

    #[test]
    fn the_keyboard_stays_at_its_message() {
        let among = |row, place, rows: &[Option<u64>]| {
            let stops = rows.iter().enumerate().filter_map(|(place, row)| Some((place, (*row)?)));
            let stops: Vec<Stop> = stops.collect();
            Here { row, place, is_newest: false }.among(&stops).map(|stop| stops[stop])
        };
        // Older ones came in above it.
        assert_eq!(among(7, 1, &[4, 5, 6, 7, 8].map(Some)), Some((3, 7)));
        // Of two that say the same it is the nearest one.
        assert_eq!(among(7, 4, &[7, 5, 6, 7, 8].map(Some)), Some((3, 7)));
        // It is gone, so another one takes its place.
        assert_eq!(among(9, 1, &[4, 5, 6].map(Some)), Some((1, 5)));
        assert_eq!(among(9, 8, &[4, 5, 6].map(Some)), Some((2, 6)));
        // There is nothing to read in the last one.
        assert_eq!(among(9, 2, &[Some(4), Some(5), None]), Some((1, 5)));
        assert_eq!(among(9, 8, &[]), None);
    }
}
