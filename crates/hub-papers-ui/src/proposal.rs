//! One thing to remember because of a letter: what it is, where it says so, and the buttons to decide.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, FontWeight, SharedString, Window, div, px};
use hub_app::{seen_by, seen_by_icon, task_line};
use hub_calendar_ui::{Tint, day, when};
use hub_client::protocol::{
    calendar::{Calendar, EventDetails, When},
    contacts::{Contact, Ways},
    papers::{Proposal, ProposalState, Suggested},
    to_dos::Listed,
};
use hub_ui::{ActiveStyle, Avatar, Button, Card, Icon, Kind, LEAST_FACE, Picture, Style, StyledText, high, pt, wide};
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::suggestions::Suggestions;

const ORGANIZATION: Icon = Icon::Named("building");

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
                (Suggested::Contact(contact), _) => {
                    let words = format!("Added to People. Visible to: {}", seen_by(contact.audience, cx));
                    self.decided(proposal, Icon::Success, words, "Undo", cx)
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
                Suggested::Contact(_) => (ORGANIZATION, "in People"),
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
                (Some(details.when.start().date()), about(details, proposal.repeats.as_deref()), &*details.notes)
            }
            Suggested::Task(task) => {
                let due = task.due.map(|due| format!("Due {}", lower(&day(due, today))));
                (task.due, vec![due.unwrap_or_else(|| "No due date".into())], &*task.notes)
            }
            Suggested::Contact(contact) => (None, reach(contact), &*contact.about),
        };
        let color = match what {
            Suggested::Event(details) => self.tint(details.calendar, &style),
            Suggested::Task(_) | Suggested::Contact(_) => None,
        };
        let icon = match what {
            Suggested::Event(details) => details.icon.clone(),
            Suggested::Task(_) | Suggested::Contact(_) => None,
        };
        let front = match what {
            Suggested::Contact(_) => sign(ORGANIZATION, &style),
            _ => leaf(date, color, &style),
        };
        div().flex().gap(px(14.)).child(front).child(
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
                        .children(icon.map(|icon| Picture::new(&icon).size(pt(20.)))),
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
            Suggested::Contact(contact) => {
                let sign = seen_by_icon(contact.audience).size(px(14.)).text_color(style.colors.text_secondary);
                (sign.into_any_element(), format!("Visible to: {}", seen_by(contact.audience, cx)), Vec::new())
            }
        };
        let faces = people.into_iter().filter_map(|id| {
            let person = self.people.iter().find(|person| person.id == id)?;
            Some(Avatar::new(person.name.clone()).of(id).size(LEAST_FACE))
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
fn about(details: &EventDetails, repeats: Option<&str>) -> Vec<String> {
    let mut lines = vec![when(&details.when)];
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

/// How to reach whoever sent it, a line for each.
fn reach(contact: &Contact) -> Vec<String> {
    let Ways { phones, emails, addresses, links } = &contact.ways;
    let ways = [phones, emails, addresses, links].into_iter().flatten().map(|way| way.value.clone());
    ways.chain(contact.hours.lines().map(str::to_owned)).collect()
}

/// In the middle of a sentence. Weekdays keep their capital letter.
fn lower(day: &str) -> String {
    match day {
        "Today" | "Tomorrow" | "Yesterday" => day.to_lowercase(),
        other => other.to_owned(),
    }
}

/// What stands in front of every proposal.
fn front(style: &Style) -> Div {
    let front = div().flex().flex_col().flex_none().items_center().w(wide(52.)).h(high(60.));
    front.rounded(px(10.)).overflow_hidden().bg(style.colors.control)
}

/// One that has nothing to do with a day.
fn sign(icon: Icon, style: &Style) -> Div {
    front(style).justify_center().child(icon.size(px(22.)).text_color(style.colors.text_secondary))
}

/// A page of a calendar that is torn off every day.
fn leaf(date: Option<Date>, tint: Option<Tint>, style: &Style) -> Div {
    let c = &style.colors;
    let (band, on_band) = tint.map_or((c.selected, c.text_secondary), |tint| (tint.solid, tint.on_solid));
    let small = |words: String| div().text_fine(style).font_weight(FontWeight::SEMIBOLD).child(words);
    let Some(date) = date else { return sign(Icon::Check, style) };
    front(style)
        .child(
            div()
                .w_full()
                .flex()
                .justify_center()
                .py(px(1.))
                .bg(band)
                .text_color(on_band)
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
