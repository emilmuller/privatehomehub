//! Changing a proposal before it is added. Everything else about an event can be changed in the calendar afterwards.

use std::sync::Arc;

use gpui_kit::component::{date_picker::DatePickerState, input::InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Focusable, Window};
use hub_app::{TaskEntered, TaskForm, seen_by, visible_to};
use hub_calendar_ui::Tint;
use hub_client::protocol::{
    Audience,
    calendar::{Calendar, CalendarContent, EventDetails, When},
    contacts::{Contact, Way},
    papers::{Proposal, Suggested},
};
use hub_ui::{ActiveStyle, Choice, DateField, Field, FormGroup, Picked, date_state};
use jiff::civil::DateTime;
use uuid::Uuid;

use crate::suggestions::Suggestions;

pub struct Edit {
    pub proposal: Uuid,
    form: Form,
}

enum Form {
    Event(Box<EventForm>),
    Task(Entity<TaskForm>),
    Contact(Box<ContactForm>),
}

/// Whoever sent it. The rest can be changed under People afterwards.
struct ContactForm {
    contact: Contact,
    name: Entity<InputState>,
    phone: Entity<InputState>,
}

impl ContactForm {
    fn new(contact: Contact, window: &mut Window, cx: &mut Context<Suggestions>) -> Self {
        let phone = contact.ways.phones.first().map(|way| way.value.clone()).unwrap_or_default();
        let [name, phone] =
            [contact.name.clone(), phone].map(|text| cx.new(|cx| InputState::new(window, cx).default_value(text)));
        name.update(cx, |name, cx| name.focus(window, cx));
        Self { contact, name, phone }
    }

    fn done(&self, cx: &App) -> Option<Contact> {
        let read = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let (name, phone) = (read(&self.name), read(&self.phone));
        let mut contact = self.contact.clone();
        match contact.ways.phones.first_mut() {
            Some(way) => way.value = phone,
            None => contact.ways.phones.push(Way { label: String::new(), value: phone }),
        }
        (!name.is_empty()).then(|| Contact { name, ..contact }.clean())
    }

    fn draw(&self, cx: &mut Context<Suggestions>) -> AnyElement {
        let choose = cx.listener(|this: &mut Suggestions, audience: &Audience, _, cx| {
            if let Some(Edit { form: Form::Contact(form), .. }) = &mut this.edit {
                form.contact.audience = *audience;
            }
            cx.notify();
        });
        let choose = move |audience, window: &mut Window, cx: &mut App| choose(&audience, window, cx);
        FormGroup::new()
            .child(Field::new(&self.name, "Name"))
            .child(Field::new(&self.phone, "Phone"))
            .child(visible_to("edit-audience", self.contact.audience, cx, choose))
            .into_any_element()
    }
}

struct EventForm {
    details: EventDetails,
    title: Entity<InputState>,
    from: Entity<DatePickerState>,
    to: Entity<DatePickerState>,
}

impl EventForm {
    fn new(details: EventDetails, window: &mut Window, cx: &mut Context<Suggestions>) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx).default_value(details.title.clone()));
        title.update(cx, |title, cx| title.focus(window, cx));
        let mut state = |at: DateTime, with_time| {
            let state = date_state(with_time, window, cx);
            state.update(cx, |state, cx| state.set_date_time(at, window, cx));
            state
        };
        let (from, to, with_time) = match &details.when {
            When::Days { first, last } => (first.at(0, 0, 0, 0), last.at(0, 0, 0, 0), false),
            When::Times { start, end, .. } => (*start, *end, true),
        };
        let (from, to) = (state(from, with_time), state(to, with_time));
        Self { details, title, from, to }
    }

    fn done(&self, cx: &App) -> EventDetails {
        let read = |state: &Entity<DatePickerState>| state.read(cx).date_time().start();
        let title = self.title.read(cx).value().trim().to_owned();
        let mut details = self.details.clone();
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
        details
    }

    fn draw(&self, calendars: &Arc<Vec<Calendar>>, cx: &mut Context<Suggestions>) -> AnyElement {
        let style = cx.style();
        let own = calendars.iter().filter(|calendar| calendar.details.content == CalendarContent::Events);
        let own: Vec<_> = own.collect();
        let options = own.iter().map(|calendar| {
            let name = match calendar.audience {
                Audience::Home => calendar.details.name.clone(),
                audience => format!("{} ({})", calendar.details.name, seen_by(audience, cx)),
            };
            Picked::from(name).color(Tint::of(&calendar.details.color, &style).plain)
        });
        let options: Vec<_> = options.collect();
        let ids: Vec<_> = own.iter().map(|calendar| calendar.id).collect();
        let selected = ids.iter().position(|id| *id == self.details.calendar);
        let pick = cx.listener(move |this: &mut Suggestions, index: &usize, _, cx| {
            if let Some(Edit { form: Form::Event(form), .. }) = &mut this.edit {
                form.details.calendar = ids[*index];
            }
            cx.notify();
        });
        let choice = Choice::new("edit-calendar", options, selected).label("Calendar");
        FormGroup::new()
            .child(Field::new(&self.title, "Title"))
            // Below each other, because a day with a time needs the room.
            .child(DateField::new(&self.from, "Starts"))
            .child(DateField::new(&self.to, "Ends"))
            .child(choice.on_pick(move |index, window, cx| pick(&index, window, cx)))
            .into_any_element()
    }
}

impl Edit {
    pub fn new(proposal: &Proposal, window: &mut Window, cx: &mut Context<Suggestions>) -> Self {
        let form = match proposal.what.clone() {
            Suggested::Event(details) => Form::Event(Box::new(EventForm::new(details, window, cx))),
            Suggested::Task(task) => {
                let (form, id) = (TaskForm::new(task, window, cx), proposal.id);
                form.focus_handle(cx).focus(window, cx);
                cx.subscribe(&form, move |this, _, _: &TaskEntered, cx| this.accept(&[id], cx)).detach();
                Form::Task(form)
            }
            Suggested::Contact(contact) => Form::Contact(Box::new(ContactForm::new(contact, window, cx))),
        };
        Self { proposal: proposal.id, form }
    }

    /// What it is now. `None` for a task or an organization without a name.
    pub fn done(&self, cx: &App) -> Option<Suggested> {
        match &self.form {
            Form::Event(form) => Some(Suggested::Event(form.done(cx))),
            Form::Task(form) => form.read(cx).value(cx).map(Suggested::Task),
            Form::Contact(form) => form.done(cx).map(Suggested::Contact),
        }
    }

    pub fn draw(&self, calendars: &Arc<Vec<Calendar>>, cx: &mut Context<Suggestions>) -> AnyElement {
        match &self.form {
            Form::Event(form) => form.draw(calendars, cx),
            Form::Task(form) => form.clone().into_any_element(),
            Form::Contact(form) => form.draw(cx),
        }
    }
}
