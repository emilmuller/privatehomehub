//! A small window to add an event or a task with one line of text, over whatever program somebody uses. Before anything
//! is saved it shows what was understood, which calendar it goes to and who can see it there. A question goes to the
//! assistant instead.

use std::time::Duration;

use gpui_kit::component::input::{Input, InputEvent};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, Context, Entity, KeyBinding, Pixels, SharedString, Subscription, Window, actions,
    div, px, size,
};
use hub_app::{Account, half_written, keep_half_written};
use hub_calendar_ui::{Quick, QuickEvent, fill_in};
use hub_ui::{ActiveStyle, Button, Icon, Style, StyledText, high, progress_ring, pt, region, smooth};

use crate::{desk, floating};

actions!(quick_add, [Take, Leave, NextCalendar, LastCalendar]);

/// Where the keys of this window count.
const CONTEXT: &str = "QuickAdd";
/// Which one of the [`floating`] windows it is, and where the text waits that somebody has not saved.
const KIND: &str = "quick-add";
const WIDTH: Pixels = px(580.);
const HEIGHT: Pixels = px(460.);
/// For how long it says that something was saved, before it closes.
const SAID: Duration = Duration::from_millis(900);

pub fn init(cx: &mut App) {
    let keys = format!("{CONTEXT} > Input");
    cx.bind_keys([
        KeyBinding::new("enter", Take, Some(&keys)),
        KeyBinding::new("escape", Leave, Some(&keys)),
        KeyBinding::new("tab", NextCalendar, Some(&keys)),
        KeyBinding::new("shift-tab", LastCalendar, Some(&keys)),
    ]);
}

/// Opens it, or closes it again.
pub fn open(cx: &mut App) {
    if !Account::is_in(cx) {
        return desk::show_home(cx);
    }
    floating::toggle(KIND, size(WIDTH, HEIGHT), QuickAdd::new, cx);
}

struct QuickAdd {
    quick: Entity<Quick>,
    /// Where it was saved, once it is.
    saved_to: Option<SharedString>,
    _follows: [Subscription; 6],
}

impl QuickAdd {
    fn new(_: Option<AnyWindowHandle>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let quick = cx.new(|cx| Quick::new(window, cx));
        cx.observe(&quick, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&quick, window, Self::hear).detach();
        let begun = half_written(KIND, cx);
        let text = quick.update(cx, |quick, cx| {
            quick.fetch_known(window, cx);
            if let Some(begun) = begun {
                quick.go_on_with(begun, window, cx);
            }
            quick.text().clone()
        });
        text.update(cx, |text, cx| {
            text.focus(window, cx);
            // The next letter begins something new, and the arrow keys go on with what was there.
            text.select_all(window, cx);
        });
        cx.subscribe(&text, |this, text, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) && this.saved_to.is_none() {
                keep_half_written(KIND, text.read(cx).value(), cx);
                cx.notify();
            }
        })
        .detach();
        Self { quick, saved_to: None, _follows: Style::follow_system(window, cx) }
    }

    fn hear(&mut self, quick: &Entity<Quick>, event: &QuickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let calendar = match event {
            QuickEvent::Added(event) => event.details.calendar,
            QuickEvent::Planned { calendar, .. } => *calendar,
            QuickEvent::Edit(details) => {
                floating::close(KIND, window, cx);
                return fill_in(*details.clone(), cx);
            }
        };
        keep_half_written(KIND, "", cx);
        self.saved_to = Some(quick.read(cx).name_of(calendar).unwrap_or_default());
        cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(SAID).await;
            let _ = cx.update(|window, cx| floating::close(KIND, window, cx));
        })
        .detach();
        cx.notify();
    }

    /// The question in the field, if it is one.
    fn question(&self, cx: &App) -> Option<String> {
        let words = self.quick.read(cx).text().read(cx).value().trim().to_owned();
        words.ends_with(['?', '？', '؟']).then_some(words)
    }

    /// What Enter does.
    fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saved_to.is_some() {
            return;
        }
        match self.question(cx) {
            Some(question) => {
                keep_half_written(KIND, "", cx);
                floating::close(KIND, window, cx);
                hub_chat_ui::ask(question, cx);
            }
            None => self.quick.update(cx, |quick, cx| quick.add(window, cx)),
        }
    }

    /// Whoever closes it with Escape does not want the text back.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        keep_half_written(KIND, "", cx);
        floating::close(KIND, window, cx);
    }

    fn below(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        if let Some(calendar) = &self.saved_to {
            return div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(Icon::Check.size(px(18.)).text_color(c.added_line))
                .child(div().text_body(&style).child(format!("Added to {calendar}")))
                .into_any_element();
        }
        if self.question(cx).is_some() {
            return div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(Icon::Assistant.size(px(18.)).text_color(c.accent_text))
                .child(div().flex_1().min_w_0().child("Questions go to your assistant. Nothing is saved."))
                .child(
                    Button::new("ask", "Ask")
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| this.take(window, cx))),
                )
                .into_any_element();
        }
        let preview = self.quick.update(cx, |quick, cx| quick.preview(cx));
        preview.map_or_else(
            || {
                let time = if region().clock_24 { "14:00" } else { "2 pm" };
                let words = format!("For example, “Dentist on Friday at {time}” or “Dinner with friends tomorrow”.");
                div().text_caption(&style).text_color(c.text_secondary).child(words).into_any_element()
            },
            IntoElement::into_any_element,
        )
    }
}

impl Render for QuickAdd {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let quick = self.quick.read(cx);
        let icon = if quick.is_saving() {
            progress_ring("saving", px(16.), cx).into_any_element()
        } else {
            Icon::Add.size(px(16.)).text_color(c.text_secondary).into_any_element()
        };
        let field = Input::new(quick.text())
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .aria_label("Add an event or a task")
            .px(px(0.))
            .text_size(pt(17.))
            .line_height(pt(26.));
        let card = floating::card(size(WIDTH, HEIGHT), cx)
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &Take, window, cx| this.take(window, cx)))
            .on_action(cx.listener(|this, _: &Leave, window, cx| this.leave(window, cx)))
            .on_action(cx.listener(|this, _: &NextCalendar, _, cx| {
                this.quick.update(cx, |quick, cx| quick.turn_to_next(true, cx));
            }))
            .on_action(cx.listener(|this, _: &LastCalendar, _, cx| {
                this.quick.update(cx, |quick, cx| quick.turn_to_next(false, cx));
            }))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(high(54.))
                    .px(px(16.))
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(c.divider)
                    .child(div().flex().flex_none().justify_center().w(px(18.)).child(icon))
                    .child(field),
            )
            .child(
                div()
                    .relative()
                    .min_h_0()
                    .overflow_hidden()
                    .child(smooth("below").child(div().p(px(16.)).child(self.below(cx)))),
            );
        floating::around(KIND, card, cx)
    }
}
