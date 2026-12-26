//! One thing to remember because of a letter: what it is, where it says so, and the buttons to decide.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, FontWeight, SharedString, Window, div, px};
use hub_app::{seen_by, task_line};
use hub_calendar_ui::{Tint, day, when};
use hub_client::protocol::{
    calendar::{Calendar, EventDetails, When},
    papers::{Proposal, ProposalState, Suggested},
    to_dos::Listed,
};
use hub_ui::{ActiveStyle, Avatar, Button, Card, Icon, Kind, Style, StyledText, high, pt, wide};
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::suggestions::Suggestions;

impl Suggestions {
    pub fn proposal(&self, proposal: &Proposal, is_only: bool, cx: &mut Context<Self>) -> AnyElement {
        match proposal.state {
            ProposalState::Waiting => self.waiting(proposal, is_only, cx),
            ProposalState::Added { .. } => match (&proposal.what, &proposal.task) {
                (Suggested::Event(details), _) => {
                    let calendar = self.calendar(details.calendar).map(|calendar| calendar.details.name.as_str());
                    let words = format!("In {}", calendar.unwrap_or("the calendar"));
                    self.decided(proposal, Icon::Success, words, "Undo", cx)
                }
                (Suggested::Task(_), Some(task)) => self.on_a_list(proposal.id, task, cx),
                (Suggested::Task(_), None) => {
                    self.decided(proposal, Icon::Delete, "Deleted from To-do".into(), "Restore", cx)
                }
            },
            ProposalState::Dismissed => self.decided(proposal, Icon::Close, "Skipped".into(), "Restore", cx),
        }
    }

    fn waiting(&self, proposal: &Proposal, is_only: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = proposal.id;
        let is_busy = self.busy.contains(&id);
        let edit = self.edit.as_ref().filter(|edit| edit.proposal == id);
        let button = |name: &str| SharedString::from(format!("{name}-{id}"));
        let add = Button::new(button("add"), "Add")
            .when(is_only, Button::primary)
            .busy(is_busy)
            .on_click(cx.listener(move |this, _, _, cx| this.accept(&[id], cx)));

        if let Some(edit) = edit {
            let fields = edit.draw(&self.calendars, cx);
            let cancel = Button::cancel(button("cancel")).on_click(cx.listener(|this, _, _, cx| this.stop_edit(cx)));
            let buttons = div().flex().justify_end().gap(px(8.)).pt(px(4.)).child(cancel).child(add);
            return Card::new().child(fields).child(buttons).into_any_element();
        }

        let change = Button::icon_only(button("change"), Icon::Edit, "Edit").on_click(cx.listener({
            let proposal = proposal.clone();
            move |this, _, window, cx| this.start_edit(&proposal, window, cx)
        }));
        let leave_out = Button::icon_only(button("leave-out"), Icon::Close, "Skip")
            .disabled(is_busy)
            .on_click(cx.listener(move |this, _, _, cx| this.dismiss(id, cx)));
        let remark = |icon: Icon, color, words: String| {
            div()
                .flex()
                .gap(px(8.))
                .text_caption(&style)
                .text_color(color)
                .child(icon.size(px(14.)).flex_none().mt(px(1.)))
                .child(div().flex_1().min_w_0().child(words))
        };
        let doubt = proposal.doubt.clone().map(|doubt| remark(Icon::Warning, c.waiting_text, doubt));
        let already = proposal.already.as_ref().map(|title| {
            let (icon, place) = match &proposal.what {
                Suggested::Event(_) => (Icon::Calendar, "in the calendar on that day"),
                Suggested::Task(_) => (Icon::Named("chores"), "in To-do"),
            };
            remark(icon, c.text_secondary, format!("“{title}” is already {place}"))
        });
        let quote =
            (!proposal.quote.is_empty()).then(|| {
                div().flex().gap(px(9.)).child(div().flex_none().w(px(2.)).rounded_full().bg(c.divider)).child(
                    div().flex_1().min_w_0().text_caption(&style).italic().child(format!("“{}”", proposal.quote)),
                )
            });
        Card::new()
            .child(self.what(proposal, cx))
            .children(quote)
            .children(doubt)
            .children(already)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(self.place(&proposal.what, &style, cx))
                    .child(change)
                    .child(leave_out)
                    .child(div().pl(px(4.)).child(add)),
            )
            .into_any_element()
    }

    /// A task that was added, with its box. What somebody does with it here happens on the list.
    fn on_a_list(&self, id: Uuid, task: &Listed, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.weak_entity();
        let tick = move |is_done, _: &mut Window, cx: &mut App| {
            _ = this.update(cx, |this, cx| this.tick(id, is_done, cx));
        };
        let line = div().flex_1().min_w_0().child(task_line(task, tick, cx));
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(16.))
            .py(px(4.))
            .child(line)
            .child(self.back(id, "Undo", cx))
            .into_any_element()
    }

    /// Takes back what somebody has decided.
    fn back(&self, id: Uuid, words: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(SharedString::from(format!("back-{id}")), words)
            .kind(Kind::Subtle)
            .busy(self.busy.contains(&id))
            .on_click(cx.listener(move |this, _, _, cx| this.take_back(id, cx)))
    }

    /// One line for what somebody has decided about.
    fn decided(
        &self,
        proposal: &Proposal,
        icon: Icon,
        words: String,
        back: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(18.))
            .py(px(4.))
            .child(icon.size(px(18.)).flex_none().text_color(c.text_tertiary))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).truncate().child(proposal.what.title().to_owned()))
                    .child(div().text_caption(&style).truncate().child(words)),
            )
            .child(self.back(proposal.id, back, cx))
            .into_any_element()
    }

    /// The day like a page of a calendar, and next to it what is on.
    fn what(&self, proposal: &Proposal, cx: &App) -> Div {
        let what = &proposal.what;
        let style = cx.style();
        let c = &style.colors;
        let today = ZonedDateTime::now().date();
        let (date, words, notes) = match what {
            Suggested::Event(details) => {
                (Some(details.when.start().date()), about(details, proposal.repeats.as_deref(), today), &*details.notes)
            }
            Suggested::Task(task) => {
                let due = task.due.map(|due| format!("Due {}", lower(&day(due, today))));
                (task.due, vec![due.unwrap_or_else(|| "No due date".into())], &*task.notes)
            }
        };
        let color = match what {
            Suggested::Event(details) => self.tint(details.calendar, &style),
            Suggested::Task(_) => None,
        };
        let icon = match what {
            Suggested::Event(details) => details.icon.clone(),
            Suggested::Task(_) => None,
        };
        div().flex().gap(px(14.)).child(leaf(date, color.map_or(c.text_tertiary, |tint| tint.plain), &style)).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(div().flex_1().min_w_0().text_subtitle(&style).child(what.title().to_owned()))
                        .children(icon.map(|icon| div().flex_none().text_emoji(pt(17.)).child(icon))),
                )
                .children(
                    words.into_iter().map(|words| {
                        div().text_body(&style).text_color(c.text_secondary).child(words).into_any_element()
                    }),
                )
                .when(!notes.is_empty(), |this| {
                    this.child(div().pt(px(4.)).text_caption(&style).child(notes.to_owned()))
                }),
        )
    }

    /// Where it would go, and who it is about.
    fn place(&self, what: &Suggested, style: &Style, cx: &App) -> Div {
        let dot = |color| div().flex_none().size(px(8.)).rounded_full().bg(color).into_any_element();
        let (sign, name, people) = match what {
            Suggested::Event(details) => {
                let name = self.calendar(details.calendar).map(|calendar| calendar.details.name.clone());
                let people = details.people.iter().map(|person| person.person).collect();
                let tint = self.tint(details.calendar, style).map_or(style.colors.text_tertiary, |tint| tint.plain);
                (dot(tint), name.unwrap_or_default(), people)
            }
            Suggested::Task(task) => {
                let list = self.lists.iter().find(|list| Some(list.id) == task.list);
                let name = list.map(|list| format!("{} ({})", list.name, seen_by(list.audience, cx)));
                let sign = Icon::Named("chores").size(px(14.)).text_color(style.colors.text_secondary);
                (
                    sign.into_any_element(),
                    name.unwrap_or_else(|| "To-do".into()),
                    task.who.into_iter().collect::<Vec<_>>(),
                )
            }
        };
        let faces = people.into_iter().filter_map(|id| {
            let person = self.people.iter().find(|person| person.id == id)?;
            Some(Avatar::new(person.name.clone()).of(id).size(px(22.)))
        });
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(7.))
            .child(sign)
            .child(div().min_w_0().truncate().text_caption(style).child(name))
            .children(faces.collect::<Vec<_>>())
    }

    pub fn calendar(&self, id: Uuid) -> Option<&Calendar> {
        self.calendars.iter().find(|calendar| calendar.id == id)
    }

    fn tint(&self, calendar: Uuid, style: &Style) -> Option<Tint> {
        Some(Tint::of(&self.calendar(calendar)?.details.color, style))
    }
}

/// When and where, a line for each.
fn about(details: &EventDetails, repeats: Option<&str>, today: Date) -> Vec<String> {
    let mut lines = vec![when(&details.when, today)];
    if let Some(repeats) = repeats {
        let time = matches!(details.when, When::Times { .. });
        lines[0] = format!("{}{}", if time { "First time " } else { "First on " }, lower(&lines[0]));
        lines.push(repeats.to_owned());
    }
    if !details.location.is_empty() {
        lines.push(details.location.clone());
    }
    lines
}

/// In the middle of a sentence. Weekdays keep their capital letter.
fn lower(day: &str) -> String {
    match day {
        "Today" | "Tomorrow" | "Yesterday" => day.to_lowercase(),
        other => other.to_owned(),
    }
}

/// A page of a calendar that is torn off every day.
fn leaf(date: Option<Date>, color: gpui_kit::Hsla, style: &Style) -> Div {
    let c = &style.colors;
    let leaf = div()
        .flex()
        .flex_col()
        .flex_none()
        .items_center()
        .w(wide(52.))
        .h(high(60.))
        .rounded(px(10.))
        .overflow_hidden()
        .border_1()
        .border_color(c.card_border)
        .bg(c.control);
    let small = |words: String| div().text_fine(&style).font_weight(FontWeight::SEMIBOLD).child(words);
    let Some(date) = date else {
        return leaf.justify_center().child(Icon::Check.size(px(22.)).text_color(c.text_secondary));
    };
    leaf.child(
        div()
            .w_full()
            .flex()
            .justify_center()
            .py(px(1.))
            .bg(color)
            .text_color(gpui_kit::white())
            .child(small(date.strftime("%b").to_string().to_uppercase())),
    )
    .child(
        div()
            .pt(px(1.))
            .text_as_sign(0.84, pt(25.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c.text)
            .child(date.day().to_string()),
    )
    .child(small(date.strftime("%a").to_string()).text_color(c.text_secondary))
}
