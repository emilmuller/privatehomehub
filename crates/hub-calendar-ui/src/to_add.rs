//! What somebody typed in the field for everything, read as something to add. What there is to do goes on a list, and what
//! happens at some time goes to a calendar, as an event or as something for the part of the hub that fills it. Before it
//! is saved, it shows what was understood, where it goes and who can see it there.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, EventEmitter, SharedString, div, px};
use hub_app::{AccessChip, Account, AskHub, HubIs, can_undo, failure, online, seen_by};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, Person,
        calendar::*,
        search::Named,
        to_dos::{NewTask, TaskList},
    },
};
use hub_ui::{
    ActiveStyle, Avatar, Button, Icon, LEAST_FACE, Picture, Reachable, StyledText, fitting_icon, high, region,
};
use hub_views::{
    calendar::{changes::empty, guests::in_short},
    search::{is_to_add, says_when},
    to_add::{Fact, ToDo, is_of_a_list},
};
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::{editor::name_with_audience, guests, tint::Tint, words};

const LIST: Icon = Icon::Named("checklist");

pub enum Added {
    Event(Box<Event>),
    /// Something went to another part of the hub, for this day. The calendar shows it.
    Planned {
        calendar: Uuid,
        day: Date,
    },
    /// These tasks are on a list now.
    Tasks {
        ids: Vec<Uuid>,
        list: Uuid,
    },
    /// Somebody wants to look at the rest before it is saved.
    Edit(Box<EventDetails>),
}

/// In one line what would be added.
pub struct InShort {
    /// The name of the calendar or the list.
    pub place: SharedString,
    pub title: SharedString,
    /// When it is, or who can see it if it does not say that.
    pub detail: SharedString,
}

/// Where something new can go.
#[derive(Clone, Copy)]
enum Goes<'a> {
    Calendar(&'a Calendar),
    List(&'a TaskList),
}

impl<'a> Goes<'a> {
    fn id(self) -> Uuid {
        match self {
            Self::Calendar(calendar) => calendar.id,
            Self::List(list) => list.id,
        }
    }

    fn name(self) -> &'a str {
        match self {
            Self::Calendar(calendar) => &calendar.details.name,
            Self::List(list) => &list.name,
        }
    }

    fn audience(self) -> Audience {
        match self {
            Self::Calendar(calendar) => calendar.audience,
            Self::List(list) => list.audience,
        }
    }
}

/// Reads what somebody types, and adds it. Whoever has the field hands over the words with [`ToAdd::read`] at every letter.
pub struct ToAdd {
    typed: String,
    calendars: Arc<Vec<Calendar>>,
    lists: Arc<Vec<TaskList>>,
    people: Arc<Vec<Person>>,
    known: Known,
    /// The calendar or the list it goes to, if somebody picked one.
    picked: Option<Uuid>,
    draft: Option<EventDraft>,
    /// The same as something to do.
    to_do: Option<ToDo>,
    asked: u64,
    /// Whether the draft says what the text does. It takes a moment after every letter.
    is_read: bool,
    /// Somebody pressed Enter before that, or before the calendars were there.
    adds_when_ready: bool,
    saving: bool,
    trouble: Option<SharedString>,
}

/// Whether the calendars, lists and people are there yet.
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
            lists: Arc::default(),
            people: Arc::default(),
            known: Known::No,
            picked: None,
            draft: None,
            to_do: None,
            asked: 0,
            is_read: true,
            adds_when_ready: false,
            saving: false,
            trouble: None,
        }
    }

    /// Asks the hub for the calendars, lists and people, which nobody needs before they type.
    fn fetch_known(&mut self, cx: &mut Context<Self>) {
        self.known = Known::Asked;
        let session = Account::session(cx);
        let call =
            online(cx, async move { tokio::try_join!(session.calendars(), session.task_lists(), session.people()) });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok((calendars, lists, people)) => {
                        (this.calendars, this.lists) = (Arc::new(calendars), Arc::new(lists));
                        this.people = Arc::new(people.into_iter().map(|person| person.person).collect());
                        this.known = Known::Yes;
                        this.to_do = this.read_as_to_do(cx);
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
            self.picked = None;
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

    /// What was understood, in short. Nothing if there is no name for it, or no place.
    pub fn in_short(&self, cx: &App) -> Option<InShort> {
        let draft = self.draft.as_ref().filter(|_| self.is_read)?;
        let goes = self.target()?;
        let (title, detail) = match goes {
            Goes::Calendar(_) if draft.title.is_empty() => return None,
            Goes::Calendar(_) => {
                let when = self.plan().and_then(|(_, _, touch)| touch.when).unwrap_or_else(|| draft.when.clone());
                (self.title_of_event(draft), words::when(&when).into())
            }
            Goes::List(list) => {
                let facts = self.facts(list, cx);
                let facts: Vec<&str> = facts.iter().map(Fact::words).collect();
                let detail = if facts.is_empty() { seen_by(list.audience, cx) } else { facts.join(" · ").into() };
                (self.to_do.as_ref()?.title(list), detail)
            }
        };
        Some(InShort { place: goes.name().to_owned().into(), title: title.into(), detail })
    }

    /// Whether they more likely want to add this than to find it.
    pub fn is_likely(&self) -> bool {
        let Some(draft) = &self.draft else { return false };
        let is_to_do = self.to_do.as_ref().is_some_and(|to_do| to_do.is_likely(&self.typed, &self.lists));
        is_to_do || is_to_add(&self.typed, draft, ZonedDateTime::now().date())
    }

    /// What the calendar or the list with this id is called.
    pub fn name_of(&self, id: Uuid) -> Option<SharedString> {
        let calendars = self.calendars.iter().map(Goes::Calendar);
        let all = calendars.chain(self.lists.iter().map(Goes::List));
        all.into_iter().find(|goes| goes.id() == id).map(|goes| goes.name().to_owned().into())
    }

    /// Picks the place after the one it goes to now, or the one before.
    pub fn turn_to_next(&mut self, forward: bool, cx: &mut Context<Self>) {
        let all: Vec<Uuid> = self.offered().map(Goes::id).collect();
        let now = self.target().and_then(|now| all.iter().position(|id| *id == now.id()));
        if let Some(now) = now.filter(|_| self.draft.is_some()) {
            let by = if forward { 1 } else { all.len() - 1 };
            self.picked = Some(all[(now + by) % all.len()]);
            cx.notify();
        }
    }

    /// Whether what they typed says when it is.
    fn says_when(&self) -> bool {
        self.draft.as_ref().is_some_and(says_when)
    }

    /// Whether it happens at some time, so that it belongs in a calendar. Anything else belongs on a list.
    fn is_event(&self) -> bool {
        self.says_when() && !self.to_do.as_ref().is_some_and(ToDo::is_to_do)
    }

    /// Those that something new can go to, first the ones of the kind that it is. What a part of the hub puts in a
    /// calendar needs a day, and a calendar that shows the tasks is not another place for them.
    fn offered(&self) -> impl Iterator<Item = Goes<'_>> {
        let says_when = self.says_when();
        let lists: Vec<_> = self.lists.iter().map(Goes::List).collect();
        let calendars = self.calendars.iter().filter(move |calendar| {
            calendar.details.content.can_change()
                || says_when && calendar.to_add.is_some() && !is_of_a_list(calendar, &self.lists)
        });
        let calendars = calendars.map(Goes::Calendar).collect();
        let (first, second) = if self.is_event() { (calendars, lists) } else { (lists, calendars) };
        first.into_iter().chain(second)
    }

    fn typed(&self) -> ReadText {
        ReadText {
            text: self.typed.clone(),
            now: ZonedDateTime::now().datetime(),
            time_zone: hub_client::time_zone(),
            clock_24: region().clock_24,
        }
    }

    fn read_as_to_do(&self, cx: &App) -> Option<ToDo> {
        let me = me(cx)?;
        (!self.typed.trim().is_empty()).then(|| ToDo::read(&self.typed(), &self.people, me, &self.lists))
    }

    /// What is worth knowing about it as a task on this list.
    fn facts(&self, list: &TaskList, cx: &App) -> Vec<Fact> {
        let (Some(to_do), Some(me)) = (&self.to_do, me(cx)) else { return vec![] };
        to_do.facts(list, &self.people, me, &ZonedDateTime::now(), region())
    }

    fn title_of_event(&self, draft: &EventDraft) -> String {
        let title = self.to_do.as_ref().and_then(ToDo::title_of_event);
        title.unwrap_or(&draft.title).to_owned()
    }

    fn understand(&mut self, then_add: bool, cx: &mut Context<Self>) {
        self.asked += 1;
        self.trouble = None;
        let asked = self.asked;
        self.is_read = self.typed.trim().is_empty();
        self.adds_when_ready = then_add && !self.is_read;
        cx.notify();
        self.to_do = self.read_as_to_do(cx);
        if self.is_read {
            self.draft = None;
            return;
        }
        if self.known == Known::No {
            self.fetch_known(cx);
        }
        let typed = self.typed();
        let session = Account::session(cx);
        cx.ask(async move { session.read_event(&typed).await }, move |this, answer, cx| {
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
        .detach();
    }

    fn target(&self) -> Option<Goes<'_>> {
        let place = |id: Uuid| self.offered().find(|goes| goes.id() == id);
        if let Some(picked) = self.picked.and_then(place) {
            return Some(picked);
        }
        let own = || self.calendars.iter().find(|calendar| calendar.details.content.can_change()).map(Goes::Calendar);
        if self.is_event() {
            return self.draft.as_ref()?.calendar.and_then(place).or_else(own);
        }
        self.to_do.as_ref()?.list().and_then(place).or_else(own)
    }

    /// The calendar it goes to, if it is no task.
    fn calendar(&self) -> Option<&Calendar> {
        match self.target()? {
            Goes::Calendar(calendar) => Some(calendar),
            Goes::List(_) => None,
        }
    }

    /// What goes to the part of the hub that fills the calendar, if one does. There it is for a day, not for a time.
    fn plan(&self) -> Option<(Uuid, Date, TouchProvided)> {
        let (draft, calendar) = (self.draft.as_ref()?, self.calendar()?);
        let day = draft.when.start().date();
        let touch = TouchProvided {
            with: calendar.to_add.clone()?,
            title: Some(self.title_of_event(draft)),
            when: Some(When::Days { first: day, last: day }),
            repeat: draft.repeat.clone(),
            time_zone: hub_client::time_zone(),
        };
        Some((calendar.id, day, touch))
    }

    fn details(&self) -> Option<EventDetails> {
        let draft = self.draft.clone()?;
        let calendar = self.calendar()?;
        let people: Vec<&str> = self.people.iter().map(|person| person.name.as_str()).collect();
        let title = self.title_of_event(&draft);
        let mut details = empty(calendar.id, draft.when);
        details.title = title;
        details.icon = fitting_icon(&details.title, &people, calendar.details.icon.as_deref());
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
        (self.draft, self.to_do) = (None, None);
        self.picked = None;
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
        if self.saving || self.draft.is_none() {
            return;
        }
        let session = Account::session(cx);
        let call = match self.target() {
            None => return,
            Some(Goes::List(list)) => {
                let Some(tasks) = self.to_do.as_ref().map(|to_do| to_do.tasks(list, &self.people)) else { return };
                let list = list.id;
                online(cx, async move { add_all(&session, &tasks).await.map(|ids| Added::Tasks { ids, list }) })
            }
            Some(Goes::Calendar(_)) => {
                let Some(details) = self.details().filter(|details| !details.title.is_empty()) else {
                    self.trouble = Some("Add a title.".into());
                    return cx.notify();
                };
                let plan = self.plan();
                online(cx, async move {
                    match plan {
                        Some((calendar, day, touch)) => {
                            session.touch_provided(calendar, &touch).await.map(|()| Added::Planned { calendar, day })
                        }
                        None => session.add_event(&details).await.map(|event| Added::Event(Box::new(event))),
                    }
                })
            }
        };
        self.saving = true;
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.saving = false;
                match answer {
                    Ok(added) => {
                        this.clear();
                        match &added {
                            Added::Event(event) => {
                                let (id, delete) = (event.id, DeleteEvent::default());
                                can_undo(async move |session| session.delete_event(id, &delete).await, cx);
                            }
                            Added::Tasks { ids, .. } => {
                                let ids = ids.clone();
                                let back = async move |session: Session| {
                                    for id in ids {
                                        session.take_back_task(id).await?;
                                    }
                                    Ok(())
                                };
                                can_undo(back, cx);
                            }
                            Added::Planned { .. } | Added::Edit(_) => {}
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
        let (target, plan) = (self.target(), self.plan());
        let is_task = matches!(target, Some(Goes::List(_)));
        let is_event = !is_task && plan.is_none();
        let mut parts = Vec::new();
        if let Some(Goes::List(list)) = target {
            parts.extend(self.facts(list, cx).into_iter().map(|fact| {
                let icon = match fact {
                    Fact::When(_) => Icon::Clock,
                    Fact::Reminder(_) => Icon::Bell,
                    Fact::Repeats(_) => Icon::Repeat,
                    Fact::Who(_) => Icon::Person,
                    Fact::IsThere(_) => LIST,
                };
                part(icon, fact.words().to_owned()).into_any_element()
            }));
        } else {
            let when = plan.and_then(|(_, _, touch)| touch.when).unwrap_or_else(|| draft.when.clone());
            parts.push(part(Icon::Clock, words::when(&when)).into_any_element());
            parts.extend(draft.repeats.clone().map(|text| part(Icon::Repeat, text).into_any_element()));
        }
        if is_event && !draft.location.is_empty() {
            parts.push(part(Icon::Place, draft.location.clone()).into_any_element());
        }
        if is_event && !(draft.people.is_empty() && draft.guests.is_empty()) {
            let at_home = self.people.iter().filter(|person| draft.people.contains(&person.id));
            let at_home = at_home.map(|person| person.name.split_whitespace().next().unwrap_or(&person.name));
            let names = in_short(at_home.chain(draft.guests.iter().map(|guest| guest.name.as_str())));
            parts.push(part(Icon::Person, names).into_any_element());
        }
        let parts = (!parts.is_empty()).then(|| div().flex().flex_wrap().gap(px(8.)).children(parts));
        let places = self.offered().map(|goes| {
            let id = goes.id();
            let picked = target.is_some_and(|target| target.id() == id);
            let (color, sign) = match goes {
                Goes::Calendar(calendar) => {
                    let color = Tint::of(&calendar.details.color, &style).plain;
                    (color, div().size(px(8.)).rounded_full().bg(color).into_any_element())
                }
                Goes::List(_) => {
                    let color = if picked { c.accent_text } else { c.text_secondary };
                    (c.accent, LIST.size(px(13.)).text_color(color).into_any_element())
                }
            };
            div()
                .id(SharedString::from(format!("into-{id}")))
                .flex()
                .items_center()
                .gap(px(7.))
                .h(high(28.))
                .px(px(10.))
                .rounded_full()
                .border_1()
                .border_color(if picked { color } else { c.control_border })
                .when(picked, |this| this.bg(color.opacity(0.16)))
                .hover(|this| this.bg(c.subtle_hover))
                .text_caption(&style)
                .when(picked, |this| this.text_color(c.text))
                .as_button(goes.name(), cx)
                .aria_selected(picked)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.picked = Some(id);
                    cx.notify();
                }))
                .child(sign)
                .child(name_with_audience(goes.name(), goes.audience(), cx))
                .into_any_element()
        });
        let places: Vec<_> = places.collect();
        let title = match (target, &self.to_do) {
            (Some(Goes::List(list)), Some(to_do)) => to_do.title(list),
            _ => self.title_of_event(draft),
        };
        let has_title = !title.is_empty();
        let title = if has_title { title } else { "Add a title.".to_owned() };
        let icon = match target {
            // Of several things, the first one, and not what all their words together look like.
            Some(Goes::List(_)) => title.split(',').find_map(|one| fitting_icon(one, &[], None)),
            _ => self.details().and_then(|details| details.icon),
        };
        let icon = icon.or_else(|| self.calendar()?.details.icon.clone());

        let hints = if is_event { guests::hints(&draft.guests, &draft.title, self.calendar(), cx) } else { vec![] };

        // Where it goes, in words, and who can see it there.
        let place = target.map(|goes| {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(6.))
                .text_caption(&style)
                .text_color(c.text_secondary)
                .child(div().min_w_0().truncate().child(format!("Saves to {}", goes.name())))
                .child(AccessChip::new("quick-access", Named::thing(goes.id()), goes.audience()).plain())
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
                            .when(!has_title, |this| this.text_color(c.text_tertiary))
                            .child(title),
                    ),
            )
            .children(parts)
            .child(div().flex().flex_wrap().gap(px(6.)).children(places))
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

fn me(cx: &App) -> Option<Uuid> {
    cx.try_global::<Account>().map(|account| account.me.person.id)
}

/// Several things to buy are added one by one. What is on the list already does not keep the others from it.
async fn add_all(session: &Session, tasks: &[NewTask]) -> Result<Vec<Uuid>, Error> {
    let mut ids = Vec::new();
    let mut refused = None;
    for task in tasks {
        match session.add_task(task).await {
            Ok(id) => ids.push(id),
            Err(error @ Error::Refused(_)) => refused = Some(error),
            Err(error) => return Err(error),
        }
    }
    match refused.filter(|_| ids.is_empty()) {
        Some(error) => Err(error),
        None => Ok(ids),
    }
}

/// People as small circles.
pub fn faces(people: &[Person]) -> impl IntoElement {
    let face = |person: &Person| Avatar::new(person.name.clone()).of(person.id).size(LEAST_FACE);
    div().flex().gap(px(4.)).children(people.iter().map(face).collect::<Vec<_>>())
}
