//! A change that the AI shows before it makes it: what would be different, and what it leads to for the rest of the
//! hub. It is always as things are now, so when somebody else moves their appointment, a warning about it goes away.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, EventEmitter, Hsla, Role, SharedString, Window, div, px};
use hub_app::{Account, changed_things, on_any_change, online};
use hub_client::protocol::{
    ai::{Answer, Call, Preview, WaitsFor},
    notices::{self, Weight},
};
use hub_ui::{ActiveStyle, Button, Icon, Kind, Notice, Picture, StyledText, Tone, paper, region, smooth};

use crate::{code::Code, look};

/// Changes often come a few at a time, so they are looked at together.
const SOON: Duration = Duration::from_millis(400);
/// What is under the summary begins where its words do.
const INDENT: f32 = 28.;

/// What the AI hears when somebody wants to see it again, because it can no longer be applied like this.
const SHOW_AGAIN: &str = "Someone else has changed this in the meantime. Show me an updated preview.";

pub struct Planned {
    call: Call,
    /// As it is now. The call has it as it was when the AI showed it.
    preview: Preview,
    is_open: bool,
    asked: u64,
    answered: u64,
}

pub enum PlannedEvent {
    Answered(Answer),
    /// It is about to have another height.
    Resizes,
}

impl EventEmitter<PlannedEvent> for Planned {}

impl Planned {
    pub fn new(call: Call, cx: &mut Context<Self>) -> Self {
        // Every part of the hub can have something to say about it, so nobody knows what it depends on.
        on_any_change(cx, |_, cx| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SOON).await;
                let _ = this.update(cx, Self::load);
            })
        });
        let (preview, is_open) = match &call.waits_for {
            Some(WaitsFor::Preview { preview, reaches, .. }) => (preview.clone(), reaches.is_some()),
            _ => (Preview::default(), false),
        };
        let mut this = Self { call, preview, is_open, asked: 0, answered: 0 };
        // Much can have happened since the AI showed it.
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let (number, call) = (self.asked, self.call.id);
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.preview(call, region().clock_24).await });
        cx.spawn(async move |this, cx| {
            // Without an answer, what was there stays. When it has been applied or discarded, the row goes away by itself.
            let Ok(preview) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                // Answers can overtake each other.
                if number > this.answered {
                    this.answered = number;
                    if this.preview != preview {
                        this.preview = preview;
                        cx.emit(PlannedEvent::Resizes);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn answer(&self, id: &'static str, label: &'static str, answer: Answer, cx: &mut Context<Self>) -> Button {
        Button::new(id, label).on_click(cx.listener(move |_, _, _, cx| cx.emit(PlannedEvent::Answered(answer.clone()))))
    }

    /// Things that the hub notices, on a surface in the color of how much they matter.
    fn notices(
        &self,
        (icon, title, color): (Icon, &'static str, Hsla),
        notices: &[&notices::Notice],
        cx: &Context<Self>,
    ) -> Option<Div> {
        if notices.is_empty() {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let rows = notices.iter().map(|notice| {
            let text = div().text_caption(&style).text_color(c.text_secondary).child(notice.text.clone());
            div().flex().gap(px(10.)).child(Picture::new(&notice.icon).size(px(20.)).mt(px(1.))).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).child(notice.title.clone()))
                    .when(!notice.text.is_empty(), |this| this.child(text)),
            )
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(12.))
                .bg(color.opacity(if style.dark { 0.12 } else { 0.08 }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_caption(&style)
                        .text_color(color)
                        .child(icon.size(px(14.)).text_color(color))
                        .child(title),
                )
                .children(rows.collect::<Vec<_>>()),
        )
    }

    /// What it leads to, which can change at any moment.
    fn consequences(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let Preview { new, settled, is_incomplete, .. } = &self.preview;
        let (warnings, info): (Vec<_>, Vec<_>) = new.iter().partition(|notice| notice.weight > Weight::Note);
        let settled: Vec<_> = settled.iter().collect();
        let quiet = match (is_incomplete, warnings.is_empty()) {
            (true, _) => Some((Icon::Info, "Some checks couldn't run. There may be other warnings.")),
            (false, true) => Some((Icon::Check, "No warnings")),
            (false, false) => None,
        };
        let quiet = quiet.map(|(icon, words)| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_caption(&style)
                .text_color(c.text_secondary)
                .child(icon.size(px(14.)).text_color(c.text_secondary))
                .child(words)
        });
        // In the place of the warnings, which come and go.
        let sections = [
            ("quiet", quiet),
            ("warnings", self.notices((Icon::Warning, "Warnings", c.waiting_text), &warnings, cx)),
            ("info", self.notices((Icon::Info, "Info", c.text_secondary), &info, cx)),
            ("resolved", self.notices((Icon::Success, "Resolved", c.added), &settled, cx)),
        ];
        let sections = sections.into_iter().map(|(id, section)| smooth(id).in_gap(px(8.)).children(section));
        div().flex().flex_col().gap(px(8.)).children(sections.collect::<Vec<_>>()).into_any_element()
    }
}

impl Render for Planned {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let Some(WaitsFor::Preview { summary, details, reaches, .. }) = self.call.waits_for.clone() else {
            return div().into_any_element();
        };
        let is_outdated = self.preview.is_outdated;
        let radius = style.metrics.card_radius;
        let head = div()
            .flex()
            .gap(px(12.))
            .child(Icon::Eye.size(px(16.)).mt(px(3.)).text_color(c.accent_text))
            .child(div().flex_1().min_w_0().text_strong(&style).line_height(px(22.)).child(summary.clone()))
            .child(
                div()
                    .flex_none()
                    .h(px(22.))
                    .px(px(9.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .bg(c.accent_text.opacity(0.12))
                    .text_caption(&style)
                    .text_color(c.accent_text)
                    .child("Preview"),
            );
        let caution = match is_outdated {
            true => Some(
                Notice::new(Tone::Caution, "This preview is out of date")
                    .text("Someone else has changed the same thing, so this can't be applied."),
            ),
            false => reaches.map(|reaches| Notice::new(Tone::Caution, reaches)),
        };
        let buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .map(|this| match is_outdated {
                true => {
                    let again = Answer::Text { text: SHOW_AGAIN.into() };
                    this.child(self.answer("again", "Update preview", again, cx).primary())
                }
                false => this.child(self.answer("apply", "Apply", Answer::AllowOnce, cx).primary()),
            })
            .child(self.answer("discard", "Discard", Answer::Deny { text: String::new() }, cx))
            .child(div().flex_1())
            .when(!details.trim().is_empty(), |this| {
                let icon = if self.is_open { Icon::ChevronUp } else { Icon::ChevronDown };
                let toggle = cx.listener(|this, _, _, cx| {
                    this.is_open = !this.is_open;
                    cx.emit(PlannedEvent::Resizes);
                    cx.notify();
                });
                this.child(Button::new("details", "Details").icon(icon).kind(Kind::Subtle).on_click(toggle))
            });
        let id = self.call.id.as_u128() as u64;
        let exactly = self.is_open.then(|| {
            look::exact(&style)
                .id("exactly")
                .max_h(px(220.))
                .overflow_y_scroll()
                .child(Code::asked(&self.call.name, &details).draw(("details", id), cx))
        });
        let what = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .pl(px(INDENT))
            .child(changed_things(&self.preview.things, self.preview.more, cx))
            .child(self.consequences(cx));
        div()
            .id("preview")
            .relative()
            .rounded(radius)
            .child(paper(radius))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(18.))
            .role(Role::Group)
            .aria_label(SharedString::from(format!("Preview: {summary}")))
            .child(head)
            .child(what)
            .child(smooth("caution").in_gap(px(14.)).children(caution))
            .child(buttons)
            .child(smooth("exactly").in_gap(px(14.)).children(exactly))
            .into_any_element()
    }
}
