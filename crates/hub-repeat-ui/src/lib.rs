//! Choosing how something repeats, the same way for an event and for a task.
//!
//! - [`RepeatChoice`] is the field. It says how something repeats, and opens `panel` to change that.
//! - `panel` is all there is to choose, in one place: the days themselves, or a line to write it in.
//! - [`special`] lists the feasts, moon phases and other days that move around.

mod panel;
pub mod special;

use std::rc::Rc;

use gpui_kit::component::Selectable;
use gpui_kit::component::date_picker::{DatePickerEvent, DatePickerState};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, Context, Entity, EventEmitter, Focusable, SharedString, Window, div, px};
use hub_app::Loaded;
use hub_client::protocol::calendar::{Repeat, SpecialDay, TaskRepeat, When};
use hub_ui::{
    Icon, Shown, Style, StyledText, date_state, flyout, form_block, form_row, form_words, place, region,
    scroll_to_opened, smooth,
};
use hub_views::calendar::repeats::Repeats;
use jiff::{ZonedDateTime, civil::Date, tz::TimeZone};

use panel::View;

/// What has changed, for the form it is part of.
pub enum RepeatEvent {
    Changed,
    /// It cannot begin on a day that it does not happen on, so this is its day now. Without one it does not repeat any more,
    /// and nobody has asked for a day.
    StartsOn(Option<Date>),
    /// Somebody chose this day from the catalogue.
    Special(Box<SpecialDay>),
}

/// The field for how something repeats, or that it does not.
pub struct RepeatChoice {
    repeats: Repeats,
    is_slim: bool,
    is_open: bool,
    view: View,
    /// How somebody writes it.
    text: Entity<InputState>,
    is_understood: bool,
    end: Entity<DatePickerState>,
    /// The catalogue, as soon as somebody wants to see it, and what they look for in it.
    special: Loaded<Vec<SpecialDay>>,
    search: Entity<InputState>,
}

impl EventEmitter<RepeatEvent> for RepeatChoice {}

impl RepeatChoice {
    /// For an event.
    pub fn new(repeat: Option<Repeat>, when: When, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::make(Repeats::of_event(repeat, when, TimeZone::system()), window, cx)
    }

    /// For a task, which can also be due again some time after it was done, and may have no day yet.
    pub fn for_task(
        repeat: Option<TaskRepeat>,
        due: Option<Date>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::make(Repeats::of_task(repeat, due, TimeZone::system()), window, cx)
    }

    fn make(repeats: Repeats, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let end = date_state(false, window, cx);
        if let Some(day) = repeats.ends() {
            end.update(cx, |end, cx| end.set_date(day, window, cx));
        }
        cx.subscribe(&end, |this, end, _: &DatePickerEvent, cx| {
            let day = end.read(cx).date_time().start().map(|at| at.date());
            if day != this.repeats.ends() {
                this.change(|repeats| repeats.end(day), cx);
            }
        })
        .detach();
        let text = cx.new(|cx| InputState::new(window, cx).placeholder("Type it, such as “every other Friday”"));
        cx.subscribe_in(&text, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.read(window, cx),
            InputEvent::PressEnter { .. } if this.is_understood => this.close(cx),
            _ => {}
        })
        .detach();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Easter, full moon, Diwali"));
        cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        Self {
            repeats,
            is_slim: false,
            is_open: false,
            view: View::Days,
            text,
            is_understood: false,
            end,
            special: Loaded::Loading,
            search,
        }
    }

    /// Just the field, for a form in one line. What it does is for the form to show, see
    /// [`in_a_line`](Self::in_a_line).
    pub fn slim(mut self) -> Self {
        self.is_slim = true;
        self
    }

    pub fn value(&self) -> Option<TaskRepeat> {
        self.repeats.value()
    }

    /// Sets it from a sentence, with the day that is in there.
    pub fn say(&mut self, repeat: Option<TaskRepeat>, day: Option<Date>, window: &mut Window, cx: &mut Context<Self>) {
        self.change(|repeats| repeats.say(repeat, day), cx);
        self.show_end(window, cx);
    }

    /// Somebody chose another time, or none.
    pub fn follow(&mut self, when: Option<When>, cx: &mut Context<Self>) {
        let is_moved = self.repeats.follow(when);
        cx.notify();
        if is_moved {
            cx.emit(RepeatEvent::StartsOn(self.repeats.day()));
        }
    }

    /// Somebody chose something else. `change` says whether it begins on another day now.
    fn change(&mut self, change: impl FnOnce(&mut Repeats) -> bool, cx: &mut Context<Self>) {
        if change(&mut self.repeats) {
            cx.emit(RepeatEvent::StartsOn(self.repeats.day()));
        }
        cx.emit(RepeatEvent::Changed);
        cx.notify();
    }

    /// Somebody pressed something in the panel. What they wrote before does not hold any more.
    fn press(&mut self, change: impl FnOnce(&mut Repeats) -> bool, window: &mut Window, cx: &mut Context<Self>) {
        self.change(change, cx);
        self.clear_text(window, cx);
        self.show_end(window, cx);
    }

    fn clear_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_understood = false;
        if !self.text.read(cx).value().is_empty() {
            self.text.update(cx, |text, cx| text.set_value("", window, cx));
        }
    }

    fn show_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ends = self.repeats.ends();
        self.end.update(cx, |end, cx| {
            if end.date_time().start().map(|at| at.date()) != ends {
                end.set_date(ends.map_or(gpui_kit::component::calendar::Date::Single(None), Into::into), window, cx);
            }
        });
    }

    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text.read(cx).value().to_string();
        let mut repeats = self.repeats.clone();
        let read = repeats.read(text, hub_client::time_zone(), region().clock_24);
        self.is_understood = read.is_some();
        if let Some(is_moved) = read {
            self.change(
                |known| {
                    *known = repeats;
                    is_moved
                },
                cx,
            );
            self.show_end(window, cx);
        }
        cx.notify();
    }

    fn turn(&mut self, is_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.is_open = is_open;
        if is_open {
            self.view = View::Days;
            self.clear_text(window, cx);
        }
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.is_open = false;
        cx.notify();
    }

    /// The next few days, or none if nobody knows them yet. Nothing if it does not repeat.
    pub fn coming(&self) -> Option<&[Date]> {
        self.repeats.repeat()?;
        Some(self.repeats.preview().map_or(&[], |preview| &preview.days))
    }

    /// What it does, in one line under a form. The days can be left out if something else says them.
    pub fn in_a_line(&self, with_days: bool, style: &Style) -> Option<AnyElement> {
        let preview = self.repeats.preview()?;
        let days = (with_days && !self.repeats.is_after_done())
            .then(|| format!("   ·   Next: {}", preview.next_days(today())));
        let line = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(Icon::Repeat.size(px(14.)).text_color(style.colors.accent_text))
            .child(div().flex_none().text_color(style.colors.accent_text).child(preview.words.clone()))
            .children(days.map(|days| div().flex_1().min_w_0().truncate().child(days)));
        let moved = self.moved().map(|words| div().pl(px(22.)).child(words));
        let all = div().flex().flex_col().gap(px(2.)).px(px(4.)).text_caption(style).child(line).children(moved);
        Some(all.into_any_element())
    }

    /// Says so if it begins on another day than somebody had asked for.
    fn moved(&self) -> Option<String> {
        let from = self.repeats.moved_from()?;
        let day = |day: Date| day.strftime("%a %-d %b").to_string();
        Some(format!("Date changed from {} to {} to match the repeat.", day(from), day(self.repeats.starts())))
    }

    /// What its row is called, to scroll there. There can be several in a window.
    fn place(&self, cx: &Context<Self>) -> SharedString {
        format!("repeat-{}", cx.entity_id()).into()
    }

    /// How it repeats, in words.
    fn words(&self) -> String {
        match self.repeats.repeat() {
            // In one line the field itself has to say what it is for.
            None if self.is_slim => "Repeat".into(),
            None => "Never".into(),
            Some(_) => self.repeats.preview().map_or("Custom".into(), |preview| preview.words.clone()),
        }
    }
}

fn today() -> Date {
    ZonedDateTime::now().date()
}

impl Render for RepeatChoice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = Shown::new("repeat-shown", "Repeat", self.words());
        if self.is_slim {
            let this = cx.entity();
            let turn = cx.listener(|this, open: &bool, window, cx| this.turn(*open, window, cx));
            let field = flyout("repeat", shown.in_form(), Anchor::TopCenter, move |window, cx| {
                this.update(cx, |this, cx| this.floating(window, cx).into_any_element())
            })
            .open(self.is_open)
            .track_focus(&self.text.focus_handle(cx))
            .on_open_change(turn);
            return div().w_full().child(field);
        }
        // In a form with rows it unfolds below its own. That is often a small window, which grows with it.
        let turn = cx.listener(|this, by_key: &bool, window, cx| {
            this.turn(!this.is_open, window, cx);
            if this.is_open {
                window.focus(&this.text.focus_handle(cx), cx);
                scroll_to_opened(this.place(cx), cx);
            }
            if *by_key {
                cx.stop_propagation();
            }
        });
        let turn = Rc::new(turn);
        let by_key = turn.clone();
        let field = div()
            .id("repeat")
            .min_w_0()
            .mr(px(-2.))
            .on_click(move |_, window, cx| turn(&false, window, cx))
            .on_key_down(move |event, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space" | "down") {
                    by_key(&true, window, cx);
                }
            })
            .child(shown.selected(self.is_open));
        let panel = self.is_open.then(|| form_block().child(self.panel(window, cx)));
        let words = panel.is_none().then(|| {
            // The field says already how it repeats.
            let next = self.repeats.preview().filter(|_| !self.repeats.is_after_done());
            let next = next.map(|preview| format!("Next: {}", preview.next_days(today())));
            let late = self.repeats.late().map(Into::into);
            [next, self.moved(), late].into_iter().flatten().map(|words| form_words(words, cx))
        });
        div()
            .w_full()
            .child(form_row("Repeat", field, cx).relative().child(place(self.place(cx))))
            .children(words.into_iter().flatten())
            .child(smooth("repeat-panel").children(panel))
    }
}
