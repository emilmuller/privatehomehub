//! What somebody typed in the field for everything, read as something for a calendar: an event, or something for the part
//! of the hub that fills one, such as a task. Before it is saved, it shows what was understood, which calendar it goes to
//! and who can see it there.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, EventEmitter, SharedString, div, px};
use hub_app::{AccessChip, Account, HubIs, can_undo, failure, online};
use hub_client::protocol::{Person, calendar::*, search::Named};
use hub_ui::{ActiveStyle, Avatar, Button, Icon, Picture, StyledText, fitting_icon, high, region};
use hub_views::{
    calendar::{changes::empty, guests::in_short},
    search::is_to_add,
};
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::{editor::name_in_list, guests, tint::Tint, words};

pub enum Added {
    Event(Box<Event>),
    /// Something went to another part of the hub, for this day. The calendar shows it.
    Planned {
        calendar: Uuid,
        day: Date,
    },
    /// Somebody wants to look at the rest before it is saved.
    Edit(Box<EventDetails>),
}

/// In one line what would be added.
pub struct InShort {
    pub calendar: SharedString,
    pub title: SharedString,
    pub when: SharedString,
}

/// Reads what somebody types, and adds it. Whoever has the field hands over the words with [`ToAdd::read`] at every letter.
pub struct ToAdd {
    typed: String,
    calendars: Arc<Vec<Calendar>>,
    people: Arc<Vec<Person>>,
    known: Known,
    /// Where events go, if somebody picked one.
    calendar: Option<Uuid>,
    draft: Option<EventDraft>,
    asked: u64,
    /// Whether the draft says what the text does. It takes a moment after every letter.
    is_read: bool,
    /// Somebody pressed Enter before that, or before the calendars were there.
    adds_when_ready: bool,
    saving: bool,
    trouble: Option<SharedString>,
}

/// Whether the calendars and people are there yet.
#[derive(PartialEq)]
enum Known {
    No,
    Asked,
    Yes,
}

impl EventEmitter<Added> for ToAdd {}

impl ToAdd {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.observe_global::<HubIs>(|this, cx| {
            if this.trouble.is_some() && !this.saving && *cx.global::<HubIs>() == HubIs::There {
                this.understand(false, cx);
            }
        })
        .detach();
        Self {
            typed: String::new(),
            calendars: Arc::default(),
            people: Arc::default(),
            known: Known::No,
            calendar: None,
            draft: None,
            asked: 0,
            is_read: true,
            adds_when_ready: false,
            saving: false,
            trouble: None,
        }
    }

    /// Asks the hub for the calendars and people, which nobody needs before they type.
    fn fetch_known(&mut self, cx: &mut Context<Self>) {
        self.known = Known::Asked;
        let session = Account::session(cx);
        let call = online(cx, async move { tokio::try_join!(session.calendars(), session.people()) });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok((calendars, people)) => {
                        this.calendars = Arc::new(calendars);
                        this.people = Arc::new(people.into_iter().map(|person| person.person).collect());
                        this.known = Known::Yes;
                        if this.is_read && std::mem::take(&mut this.adds_when_ready) {
                            this.add(cx);
                        }
                    }
                    Err(error) => {
                        (this.trouble, this.adds_when_ready) = (Some(failure(&error, cx)), false);
                        this.known = Known::No;
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }

    /// Takes the words that are in the field now.
    pub fn read(&mut self, typed: &str, cx: &mut Context<Self>) {
        if typed == self.typed {
            return;
        }
        self.typed = typed.to_owned();
        if typed.is_empty() {
            self.calendar = None;
        }
        self.understand(false, cx);
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    /// Whether the hub has not answered yet to what is typed.
    pub fn is_reading(&self) -> bool {
        !self.is_read && self.trouble.is_none()
    }

    /// What was understood, in short. Nothing if there is no name for it, or no calendar.
    pub fn in_short(&self) -> Option<InShort> {
        let draft = self.draft.as_ref().filter(|draft| self.is_read && !draft.title.is_empty())?;
        let when = self.plan().and_then(|(_, _, touch)| touch.when).unwrap_or_else(|| draft.when.clone());
        Some(InShort {
            calendar: self.target()?.details.name.clone().into(),
            title: draft.title.clone().into(),
            when: words::when(&when).into(),
        })
    }

    /// Whether they more likely want to add this than to find it.
    pub fn is_likely(&self) -> bool {
        self.draft.as_ref().is_some_and(|draft| is_to_add(&self.typed, draft, ZonedDateTime::now().date()))
    }

    /// What the calendar with this id is called.
    pub fn name_of(&self, calendar: Uuid) -> Option<SharedString> {
        let calendar = self.calendars.iter().find(|one| one.id == calendar)?;
        Some(calendar.details.name.clone().into())
    }

    /// Picks the calendar after the one it goes to now, or the one before.
    pub fn turn_to_next(&mut self, forward: bool, cx: &mut Context<Self>) {
        let all: Vec<Uuid> = self.offered().map(|calendar| calendar.id).collect();
        let now = self.target().and_then(|now| all.iter().position(|id| *id == now.id));
        if let Some(now) = now.filter(|_| self.draft.is_some()) {
            let by = if forward { 1 } else { all.len() - 1 };
            self.calendar = Some(all[(now + by) % all.len()]);
            cx.notify();
        }
    }

    /// Those that something new can go to.
    fn offered(&self) -> impl Iterator<Item = &Calendar> {
        self.calendars.iter().filter(|calendar| takes_new(calendar))
    }

    fn understand(&mut self, then_add: bool, cx: &mut Context<Self>) {
        self.asked += 1;
        self.trouble = None;
        let asked = self.asked;
        self.is_read = self.typed.trim().is_empty();
        self.adds_when_ready = then_add && !self.is_read;
        cx.notify();
        if self.is_read {
            self.draft = None;
            return;
        }
        if self.known == Known::No {
            self.fetch_known(cx);
        }
        let typed = ReadText {
            text: self.typed.clone(),
            now: ZonedDateTime::now().datetime(),
            time_zone: hub_client::time_zone(),
            clock_24: region().clock_24,
        };
        let session = Account::session(cx);
        let call = online(cx, async move { session.read_event(&typed).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                let is_to_add = std::mem::take(&mut this.adds_when_ready);
                match answer {
                    Ok(draft) => {
                        (this.draft, this.is_read) = (Some(draft), true);
                        if is_to_add {
                            this.add(cx);
                        }
                    }
                    // What was read before is not what it says now.
                    Err(error) => (this.draft, this.trouble) = (None, Some(failure(&error, cx))),
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn target(&self) -> Option<&Calendar> {
        let mut own = self.calendars.iter().filter(|calendar| calendar.details.content.can_change());
        // What somebody picked goes first, then what the hub thinks.
        let wanted = self.calendar.or_else(|| self.draft.as_ref()?.calendar);
        let wanted = self.offered().find(|calendar| Some(calendar.id) == wanted);
        wanted.or_else(|| own.next())
    }

    /// What goes to the part of the hub that fills the calendar, if one does. There it is for a day, not for a time.
    fn plan(&self) -> Option<(Uuid, Date, TouchProvided)> {
        let (draft, calendar) = (self.draft.as_ref()?, self.target()?);
        let day = draft.when.start().date();
        let touch = TouchProvided {
            with: calendar.to_add.clone()?,
            title: Some(draft.title.clone()),
            when: Some(When::Days { first: day, last: day }),
            repeat: draft.repeat.clone(),
            time_zone: hub_client::time_zone(),
        };
        Some((calendar.id, day, touch))
    }

    fn details(&self) -> Option<EventDetails> {
        let draft = self.draft.clone()?;
        let calendar = self.target()?;
        let people: Vec<&str> = self.people.iter().map(|person| person.name.as_str()).collect();
        let mut details = empty(calendar.id, draft.when);
        details.icon = fitting_icon(&draft.title, &people, calendar.details.icon.as_deref());
        details.title = draft.title;
        details.repeat = draft.repeat;
        details.location = draft.location;
        details.people = draft.people.into_iter().map(|person| Participant { person, reply: Reply::Waiting }).collect();
        details.guests = Some(draft.guests);
        Some(details)
    }

    fn clear(&mut self) {
        self.asked += 1;
        self.typed.clear();
        self.is_read = true;
        self.adds_when_ready = false;
        self.draft = None;
        self.calendar = None;
        self.trouble = None;
    }

    pub fn add(&mut self, cx: &mut Context<Self>) {
        if !self.is_read || self.draft.is_some() && self.known != Known::Yes {
            match self.trouble {
                Some(_) => self.understand(true, cx),
                None => self.adds_when_ready = true,
            }
            return;
        }
        let Some(details) = self.details().filter(|_| !self.saving) else { return };
        if details.title.is_empty() {
            self.trouble = Some("Add a title.".into());
            cx.notify();
            return;
        }
        self.saving = true;
        let session = Account::session(cx);
        let plan = self.plan();
        let call = online(cx, async move {
            match plan {
                Some((calendar, day, touch)) => {
                    session.touch_provided(calendar, &touch).await.map(|()| Added::Planned { calendar, day })
                }
                None => session.add_event(&details).await.map(|event| Added::Event(Box::new(event))),
            }
        });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.saving = false;
                match answer {
                    Ok(added) => {
                        this.clear();
                        if let Added::Event(event) = &added {
                            let (id, delete) = (event.id, DeleteEvent::default());
                            can_undo(move |session| async move { session.delete_event(id, &delete).await }, cx);
                        }
                        cx.emit(added);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// What the text means and where it goes, with the buttons to save it, or why that did not work. Nothing until
    /// somebody types.
    pub fn preview(&self, cx: &mut Context<Self>) -> Option<Div> {
        let style = cx.style();
        let trouble = || Some(div().text_body(&style).text_color(style.colors.critical).child(self.trouble.clone()?));
        self.draft.as_ref().map(|draft| self.understood(draft, cx)).or_else(trouble)
    }

    fn understood(&self, draft: &EventDraft, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let part = |icon: Icon, text: String| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(high(30.))
                .px(px(11.))
                .rounded_full()
                .bg(c.selected)
                .text_body(&style)
                .text_color(c.accent_text)
                .child(icon.size(px(14.)))
                .child(text)
        };
        let plan = self.plan();
        let is_event = plan.is_none();
        let when = plan.and_then(|(_, _, touch)| touch.when).unwrap_or_else(|| draft.when.clone());
        let mut parts = vec![part(Icon::Clock, words::when(&when)).into_any_element()];
        parts.extend(draft.repeats.clone().map(|text| part(Icon::Repeat, text).into_any_element()));
        if is_event && !draft.location.is_empty() {
            parts.push(part(Icon::Place, draft.location.clone()).into_any_element());
        }
        if is_event && !(draft.people.is_empty() && draft.guests.is_empty()) {
            let at_home = self.people.iter().filter(|person| draft.people.contains(&person.id));
            let at_home = at_home.map(|person| person.name.split_whitespace().next().unwrap_or(&person.name));
            let names = in_short(at_home.chain(draft.guests.iter().map(|guest| guest.name.as_str())));
            parts.push(part(Icon::Person, names).into_any_element());
        }
        let target = self.target();
        let calendars = self.offered().map(|calendar| {
            let (id, tint) = (calendar.id, Tint::of(&calendar.details.color, &style));
            let picked = target.is_some_and(|target| target.id == id);
            div()
                .id(SharedString::from(format!("into-{id}")))
                .flex()
                .items_center()
                .gap(px(7.))
                .h(high(28.))
                .px(px(10.))
                .rounded_full()
                .border_1()
                .border_color(if picked { tint.plain } else { c.control_border })
                .when(picked, |this| this.bg(tint.plain.opacity(0.16)))
                .hover(|this| this.bg(c.subtle_hover))
                .text_caption(&style)
                .when(picked, |this| this.text_color(c.text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.calendar = Some(id);
                    cx.notify();
                }))
                .child(div().size(px(8.)).rounded_full().bg(tint.plain))
                .child(name_in_list(calendar, cx))
                .into_any_element()
        });
        let calendars: Vec<_> = calendars.collect();
        let icon = self.details().and_then(|details| details.icon);
        let icon = icon.or_else(|| target?.details.icon.clone());
        let title = if draft.title.is_empty() { "Add a title.".to_owned() } else { draft.title.clone() };

        let hints = if is_event { guests::hints(&draft.guests, &draft.title, target, cx) } else { vec![] };

        // Where it goes, in words, and who can see it there.
        let place = target.map(|calendar| {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(6.))
                .text_caption(&style)
                .text_color(c.text_secondary)
                .child(div().min_w_0().truncate().child(format!("Saves to {}", calendar.details.name)))
                .child(AccessChip::new("quick-access", Named::thing(calendar.id), calendar.audience).plain())
        });

        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .children(icon.map(|icon| Picture::new(&icon).size(px(24.))))
                    .child(
                        div()
                            .text_subtitle(&style)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(draft.title.is_empty(), |this| this.text_color(c.text_tertiary))
                            .child(title),
                    ),
            )
            .child(div().flex().flex_wrap().gap(px(8.)).children(parts))
            .child(div().flex().flex_wrap().gap(px(6.)).children(calendars))
            .children(hints)
            .children(self.trouble.clone().map(|words| div().text_body(&style).text_color(c.critical).child(words)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .children(place)
                    .children(is_event.then(|| {
                        Button::new("more", "More options").kind(hub_ui::Kind::Subtle).on_click(cx.listener(
                            |this, _, _, cx| {
                                if let Some(details) = this.details() {
                                    this.clear();
                                    cx.emit(Added::Edit(Box::new(details)));
                                }
                            },
                        ))
                    }))
                    .child(
                        Button::new("add", "Add")
                            .primary()
                            .busy(self.saving)
                            .on_click(cx.listener(|this, _, _, cx| this.add(cx))),
                    ),
            )
    }
}

/// Whether something new can go there: an event, or something for the part of the hub that fills it.
fn takes_new(calendar: &Calendar) -> bool {
    calendar.details.content.can_change() || calendar.to_add.is_some()
}

/// People as small circles.
pub fn faces(people: &[Person]) -> impl IntoElement {
    let face = |person: &Person| Avatar::new(person.name.clone()).of(person.id).size(px(24.));
    div().flex().gap(px(4.)).children(people.iter().map(face).collect::<Vec<_>>())
}
