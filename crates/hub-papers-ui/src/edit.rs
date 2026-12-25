//! Changing a proposal before it is added. Everything else about an event can be changed in the calendar afterwards.

use std::sync::Arc;

use gpui_kit::component::{date_picker::DatePickerState, input::InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window, div, px};
use hub_app::seen_by;
use hub_calendar_ui::Tint;
use hub_client::protocol::{
    Audience,
    calendar::{Calendar, CalendarContent, When},
    papers::{Proposal, Suggested},
};
use hub_ui::{ActiveStyle, Choice, DateField, Field, Picked, date_state};
use jiff::civil::DateTime;
use uuid::Uuid;

use crate::suggestions::Suggestions;

pub struct Edit {
    pub proposal: Uuid,
    what: Suggested,
    title: Entity<InputState>,
    /// When it begins and when it ends. A chore only has a last day.
    from: Option<Entity<DatePickerState>>,
    to: Option<Entity<DatePickerState>>,
}

impl Edit {
    pub fn new(proposal: &Proposal, window: &mut Window, cx: &mut Context<Suggestions>) -> Self {
        let what = proposal.what.clone();
        let title = cx.new(|cx| InputState::new(window, cx).default_value(what.title().to_owned()));
        title.update(cx, |title, cx| title.focus(window, cx));
        let mut state = |at: DateTime, with_time| {
            let state = date_state(with_time, window, cx);
            state.update(cx, |state, cx| state.set_date_time(at, window, cx));
            state
        };
        let (from, to) = match &what {
            Suggested::Event(details) | Suggested::Reminder(details) => {
                let (from, to, with_time) = match &details.when {
                    When::Days { first, last } => (first.at(0, 0, 0, 0), last.at(0, 0, 0, 0), false),
                    When::Times { start, end, .. } => (*start, *end, true),
                };
                // One day is enough to say when something has to be done.
                let to = matches!(what, Suggested::Event(_)).then(|| state(to, with_time));
                (Some(state(from, with_time)), to)
            }
            Suggested::Chore(chore) => (chore.due.map(|due| state(due.at(0, 0, 0, 0), false)), None),
        };
        Self { proposal: proposal.id, what, title, from, to }
    }

    /// What it is now.
    pub fn done(&self, cx: &App) -> Suggested {
        let read = |state: &Option<Entity<DatePickerState>>| state.as_ref()?.read(cx).date_time().start();
        let title = self.title.read(cx).value().trim().to_owned();
        let mut what = self.what.clone();
        match &mut what {
            Suggested::Event(details) | Suggested::Reminder(details) => {
                if !title.is_empty() {
                    details.title = title;
                }
                let (from, to) = (read(&self.from), read(&self.to));
                // Whoever only moves the beginning means all of it.
                match &mut details.when {
                    When::Days { first, last } => {
                        let (old, length) = (*last, *last - *first);
                        *first = from.map_or(*first, |from| from.date());
                        let chosen = to.map(|to| to.date()).filter(|to| *to != old && *to >= *first);
                        *last = chosen.unwrap_or(first.saturating_add(length));
                    }
                    When::Times { start, end, .. } => {
                        let (old, length) = (*end, *end - *start);
                        *start = from.unwrap_or(*start);
                        let chosen = to.filter(|to| *to != old && *to > *start);
                        *end = chosen.unwrap_or(start.saturating_add(length));
                    }
                }
            }
            Suggested::Chore(chore) => {
                if !title.is_empty() {
                    chore.title = title;
                }
                chore.due = read(&self.from).map(|due| due.date());
            }
        }
        what
    }

    pub fn draw(&self, calendars: &Arc<Vec<Calendar>>, cx: &mut Context<Suggestions>) -> impl IntoElement + use<> {
        let style = cx.style();
        let names = if self.to.is_some() { ["Starts", "Ends"] } else { ["Due", ""] };
        let fields = [&self.from, &self.to].into_iter().zip(names);
        let fields: Vec<_> = fields.filter_map(|(state, name)| Some(DateField::new(state.as_ref()?, name))).collect();
        let choice = match &self.what {
            Suggested::Event(details) | Suggested::Reminder(details) => {
                let own = calendars.iter().filter(|calendar| calendar.details.content == CalendarContent::Events);
                let own: Vec<_> = own.collect();
                let options = own.iter().map(|calendar| {
                    let name = match calendar.audience {
                        Audience::Home => calendar.details.name.clone(),
                        audience => format!("{} ({})", calendar.details.name, seen_by(audience, cx)),
                    };
                    Picked::from(name).color(Tint::of(&calendar.details.color, &style).solid)
                });
                let options: Vec<_> = options.collect();
                let ids: Vec<_> = own.iter().map(|calendar| calendar.id).collect();
                let selected = ids.iter().position(|id| *id == details.calendar);
                let pick = cx.listener(move |this: &mut Suggestions, index: &usize, _, cx| {
                    if let Some(edit) = &mut this.edit
                        && let Suggested::Event(details) | Suggested::Reminder(details) = &mut edit.what
                    {
                        details.calendar = ids[*index];
                    }
                    cx.notify();
                });
                Some(
                    Choice::new("edit-calendar", options, selected)
                        .label("Calendar")
                        .on_pick(move |index, window, cx| pick(&index, window, cx)),
                )
            }
            Suggested::Chore(_) => None,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(Field::new(&self.title, "Title"))
            // Below each other, because a day with a time needs the room.
            .children(fields)
            .children(choice)
    }
}
