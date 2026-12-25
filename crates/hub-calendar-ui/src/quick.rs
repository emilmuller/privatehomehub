use std::sync::Arc;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, EventEmitter, SharedString, Stateful, Window, anchored, deferred, div, px};
use hub_app::{Account, HubIs, failure, online, seen_by, seen_by_icon};
use hub_client::protocol::{Audience, Person, calendar::*};
use hub_ui::{
    ActiveStyle, Avatar, Button, Icon, Picture, Style, StyledText, fitting_icon, high, motion::Opens, progress_ring,
    region,
};
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::{guests, tint::Tint, words};

pub enum QuickEvent {
    Added(Box<Event>),
    /// Something went to another part of the hub, for this day. The calendar shows it.
    Planned {
        calendar: Uuid,
        day: Date,
    },
    /// Somebody wants to look at the rest before it is saved.
    Edit(Box<EventDetails>),
}

/// Adds an event from a sentence, or a task. What it understands is shown while you type, and which calendar it goes to.
///
/// It draws itself as a field for a toolbar. Something else can have the field where it likes, with [`Quick::text`] and
/// [`Quick::preview`].
pub struct Quick {
    text: Entity<InputState>,
    calendars: Arc<Vec<Calendar>>,
    people: Arc<Vec<Person>>,
    /// Whether these are there yet.
    has_known: bool,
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

impl EventEmitter<QuickEvent> for Quick {}

impl Quick {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| InputState::new(window, cx).placeholder("New event or task"));
        cx.subscribe_in(&text, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.read(false, window, cx),
            InputEvent::PressEnter { .. } => this.add(window, cx),
            _ => {}
        })
        .detach();
        cx.observe_global_in::<HubIs>(window, |this, window, cx| {
            if this.trouble.is_some() && !this.saving && *cx.global::<HubIs>() == HubIs::There {
                if !this.has_known {
                    this.fetch_known(window, cx);
                }
                this.read(false, window, cx);
            }
        })
        .detach();
        Self {
            text,
            calendars: Arc::default(),
            people: Arc::default(),
            has_known: false,
            calendar: None,
            draft: None,
            asked: 0,
            is_read: true,
            adds_when_ready: false,
            saving: false,
            trouble: None,
        }
    }

    pub fn set_known(&mut self, calendars: Arc<Vec<Calendar>>, people: Arc<Vec<Person>>, cx: &mut Context<Self>) {
        (self.calendars, self.people, self.has_known) = (calendars, people, true);
        cx.notify();
    }

    /// Asks the hub for the calendars and people, for a place that has none to hand over.
    pub fn fetch_known(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let call = online(cx, async move { tokio::try_join!(session.calendars(), session.people()) });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok((calendars, people)) => {
                        let people = people.into_iter().map(|person| person.person).collect();
                        this.set_known(Arc::new(calendars), Arc::new(people), cx);
                        if this.is_read && std::mem::take(&mut this.adds_when_ready) {
                            this.add(window, cx);
                        }
                    }
                    Err(error) => (this.trouble, this.adds_when_ready) = (Some(failure(&error, cx)), false),
                }
                cx.notify();
            })
        })
        .detach();
    }

    /// The field, for whoever draws it.
    pub fn text(&self) -> &Entity<InputState> {
        &self.text
    }

    /// Goes on with what somebody had begun to write.
    pub fn go_on_with(&mut self, begun: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.set_value(begun, window, cx));
        self.read(false, window, cx);
    }

    pub fn is_saving(&self) -> bool {
        self.saving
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

    fn read(&mut self, then_add: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.asked += 1;
        self.trouble = None;
        let asked = self.asked;
        let text = self.text.read(cx).value().to_string();
        self.is_read = text.trim().is_empty();
        self.adds_when_ready = then_add && !self.is_read;
        if self.is_read {
            self.draft = None;
            cx.notify();
            return;
        }
        let typed = ReadText {
            text,
            now: ZonedDateTime::now().datetime(),
            time_zone: hub_client::time_zone(),
            clock_24: region().clock_24,
        };
        let session = Account::session(cx);
        let call = online(cx, async move { session.read_event(&typed).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                if this.asked != asked {
                    return;
                }
                let is_to_add = std::mem::take(&mut this.adds_when_ready);
                match answer {
                    Ok(draft) => {
                        (this.draft, this.is_read) = (Some(draft), true);
                        if is_to_add {
                            this.add(window, cx);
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
        let mut details = crate::editor::empty(calendar.id, draft.when);
        details.icon = fitting_icon(&draft.title, &people, calendar.details.icon.as_deref());
        details.title = draft.title;
        details.repeat = draft.repeat;
        details.location = draft.location;
        details.people = draft.people.into_iter().map(|person| Participant { person, reply: Reply::Waiting }).collect();
        details.guests = Some(draft.guests);
        Some(details)
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asked += 1;
        self.is_read = true;
        self.adds_when_ready = false;
        self.draft = None;
        self.calendar = None;
        self.trouble = None;
        self.text.update(cx, |text, cx| text.set_value("", window, cx));
        cx.notify();
    }

    pub fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_read || self.draft.is_some() && !self.has_known {
            match self.trouble {
                Some(_) => self.read(true, window, cx),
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
                    session.touch_provided(calendar, &touch).await.map(|()| QuickEvent::Planned { calendar, day })
                }
                None => session.add_event(&details).await.map(|event| QuickEvent::Added(Box::new(event))),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match answer {
                    Ok(added) => {
                        this.clear(window, cx);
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
        let today = ZonedDateTime::now().date();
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
        let mut parts = vec![part(Icon::Clock, words::when(&when, today)).into_any_element()];
        parts.extend(draft.repeats.clone().map(|text| part(Icon::Repeat, text).into_any_element()));
        if is_event && !draft.location.is_empty() {
            parts.push(part(Icon::Place, draft.location.clone()).into_any_element());
        }
        if is_event && !(draft.people.is_empty() && draft.guests.is_empty()) {
            let at_home = self.people.iter().filter(|person| draft.people.contains(&person.id));
            let at_home = at_home.map(|person| person.name.split_whitespace().next().unwrap_or(&person.name));
            let names = guests::in_short(at_home.chain(draft.guests.iter().map(|guest| guest.name.as_str())));
            parts.push(part(Icon::Person, names).into_any_element());
        }
        let target = self.target();
        let calendars = self.offered().map(|calendar| {
            let (id, tint) = (calendar.id, Tint::of(&calendar.details.color, &style));
            let picked = target.is_some_and(|target| target.id == id);
            // Everyone at home and each person can have one with the same name, such as To-do.
            let limited = (calendar.audience != Audience::Home).then(|| seen_by_icon(calendar.audience));
            div()
                .id(SharedString::from(format!("into-{id}")))
                .flex()
                .items_center()
                .gap(px(7.))
                .h(high(28.))
                .px(px(10.))
                .rounded_full()
                .border_1()
                .border_color(if picked { tint.solid } else { c.control_border })
                .when(picked, |this| this.bg(tint.solid.opacity(0.16)))
                .hover(|this| this.bg(c.subtle_hover))
                .text_caption(&style)
                .when(picked, |this| this.text_color(c.text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.calendar = Some(id);
                    cx.notify();
                }))
                .child(div().size(px(8.)).rounded_full().bg(tint.solid))
                .child(calendar.details.name.clone())
                .children(limited.map(|icon| icon.size(px(12.)).text_color(c.text_tertiary)))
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
                .child(seen_by_icon(calendar.audience).size(px(12.)).flex_none())
                .child(div().min_w_0().truncate().child(seen_by(calendar.audience, cx)))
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
                            |this, _, window, cx| {
                                if let Some(details) = this.details() {
                                    this.clear(window, cx);
                                    cx.emit(QuickEvent::Edit(Box::new(details)));
                                }
                            },
                        ))
                    }))
                    .child(
                        Button::new("add", "Add")
                            .primary()
                            .busy(self.saving)
                            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                    ),
            )
    }
}

/// What comes up below the field.
fn panel(style: &Style) -> Stateful<Div> {
    div()
        .id("understood")
        .occlude()
        .p(px(16.))
        .rounded(style.metrics.card_radius)
        .border_1()
        .border_color(style.colors.control_border)
        .bg(style.colors.flyout)
        .shadow_lg()
}

/// Whether something new can go there: an event, or something for the part of the hub that fills it.
fn takes_new(calendar: &Calendar) -> bool {
    calendar.details.content.can_change() || calendar.to_add.is_some()
}

impl Render for Quick {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let height = cx.style().metrics.control_height;
        let preview = self.preview(cx);
        let is_understood = self.draft.is_some();
        let text = self.text.clone();
        div()
            .relative()
            .flex_none()
            .child(
                div()
                    .id("quick")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(height)
                    .px(px(9.))
                    .rounded(style.metrics.control_radius)
                    .border_1()
                    .border_color(if is_understood { c.accent } else { c.control_border })
                    .bg(c.field)
                    .on_click(move |_, window, cx: &mut App| text.update(cx, |text, cx| text.focus(window, cx)))
                    .child(if self.saving {
                        progress_ring("saving", px(14.), cx).into_any_element()
                    } else {
                        Icon::Assistant.size(px(14.)).text_color(c.accent_text).into_any_element()
                    })
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.text)
                                .appearance(false)
                                .bordered(false)
                                .focus_bordered(false)
                                .aria_label("Add an event or a task")
                                .px(px(0.))
                                .letters(style.metrics.body),
                        ),
                    )
                    .when(is_understood, |this| {
                        this.child(
                            div()
                                .flex_none()
                                .px(px(8.))
                                .py(px(2.))
                                .rounded(px(5.))
                                .border_1()
                                .border_color(c.control_border)
                                .text_caption(&style)
                                .child("Enter"),
                        )
                    }),
            )
            .children(preview.map(|preview| {
                // Wherever the field is, all of it stays inside the window.
                let panel = div().w(px(440.)).child(div().child(panel(&style).child(preview)).opens(false));
                let panel = anchored().snap_to_window_with_margin(px(10.)).child(panel);
                deferred(div().absolute().top(height + px(6.)).left_0().child(panel)).with_priority(1).beyond_window()
            }))
    }
}

/// People as small circles.
pub fn faces(people: &[Person]) -> impl IntoElement {
    let face = |person: &Person| Avatar::new(person.name.clone()).of(person.id).size(px(24.));
    div().flex().gap(px(4.)).children(people.iter().map(face).collect::<Vec<_>>())
}
