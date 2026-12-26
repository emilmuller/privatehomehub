//! An email that waits for its time, or is on its way out. It stands where it will be once it has left.

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, Window, div, px};
use hub_client::protocol::mail::{Draft, DraftState};
use hub_ui::{ActiveStyle, Button, Icon, Kind, StyledText, progress_ring};
use jiff::{Timestamp, ToSpan, ZonedDateTime};

use crate::{when, words};

/// What somebody can still do about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Then it does not leave.
    Edit,
    SendNow,
}

pub fn card(draft: &Draft, act: impl Fn(Act, &mut Window, &mut App) + Clone + 'static, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let number = draft.id.as_u64_pair().1;
    let soon = Timestamp::now() + 30.seconds();
    let problem = match &draft.state {
        DraftState::Waiting { problem, .. } => problem.clone(),
        _ => None,
    };
    let state = match draft.state {
        DraftState::Waiting { until, .. } if until > soon || problem.is_some() => {
            let button = |id: &'static str, name: &'static str, does: Act| {
                let act = act.clone();
                Button::new((id, number), name).kind(Kind::Subtle).on_click(move |_, window, cx| act(does, window, cx))
            };
            let (icon, ink, words) = match problem {
                None => (Icon::Clock, c.accent_text, format!("Scheduled for {}", when::until(until))),
                Some(_) => (Icon::Warning, c.waiting_text, format!("Not sent yet. Retrying {}", when::until(until))),
            };
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(icon.size(px(14.)).text_color(ink))
                .child(div().pr(px(6.)).text_caption(&style).text_color(ink).child(words))
                .child(button("edit-scheduled", "Edit", Act::Edit))
                .child(button("send-scheduled", "Send now", Act::SendNow))
        }
        _ => div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(progress_ring(("leaving", number), px(12.), cx))
            .child(div().text_caption(&style).child("Sending")),
    };
    let content = &draft.content;
    let line = |icon: Icon| {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pt(px(12.))
            .text_caption(&style)
            .child(icon.size(px(15.)).flex_none().text_color(c.accent_text))
    };
    let receivers = |name: &str, all: &[_]| {
        (!all.is_empty()).then(|| {
            let words = format!("{name} {}", words::people(all, &[]));
            div().truncate().text_caption(&style).text_color(c.text_secondary).child(words)
        })
    };
    div().flex().gap(px(12.)).py(px(16.)).border_color(c.divider).child(crate::who::my_avatar(px(38.), cx)).child(
        div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().text_strong(&style).child("You"))
                    .child(state),
            )
            // Why it is still here, and that nobody has to do anything about it.
            .children(problem.map(|problem| {
                let words = format!("{}. The hub retries automatically for 24 hours.", problem.trim_end_matches('.'));
                div().pt(px(2.)).text_caption(&style).text_color(c.text_secondary).child(words)
            }))
            // Below what it answers, this is clear.
            .when(draft.thread.is_none(), |this| {
                this.children(receivers("to", &content.to))
                    .children(receivers("cc", &content.cc))
                    .children(receivers("bcc", &content.bcc))
            })
            .children(draft.content.is_for_calendars().then(|| {
                let icon = Icon::Calendar.size(px(16.)).flex_none().text_color(c.accent_text);
                let line = div().flex().items_center().gap(px(8.)).pt(px(8.)).text_body(&style);
                line.child(icon).child(content.subject.clone())
            }))
            .child(
                div()
                    .pt(px(8.))
                    .text_reading(&style)
                    .max_w(style.metrics.measure)
                    .text_color(c.text_secondary)
                    .child(hub_format::to_plain(content.text.trim())),
            )
            .children(content.event.as_ref().map(|event| {
                let when = hub_calendar_ui::when(&event.when, ZonedDateTime::now().date());
                line(Icon::Calendar).child(format!("{}, {when} · added when this is sent", event.title))
            }))
            .children((!draft.files.is_empty()).then(|| {
                let names: Vec<_> = draft.files.iter().map(|file| file.name.as_str()).collect();
                line(Icon::Attach).child(names.join(", "))
            }))
            .children(
                draft
                    .remind_at
                    .map(|at| line(Icon::Bell).child(format!("Reminder if no one replies: {}", when::until(at)))),
            ),
    )
}
