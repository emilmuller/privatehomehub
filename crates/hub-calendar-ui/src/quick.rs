use std::sync::Arc;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, EventEmitter, SharedString, Stateful, Window, anchored, deferred, div, px,
};
use hub_app::{Account, HubIs, failure, online, seen_by_icon};
use hub_client::protocol::{Audience, Person, calendar::*};
use hub_ui::{
    ActiveStyle, Avatar, Button, Icon, Picture, Style, StyledText, fitting_icon, high, motion::Opens, progress_ring,
    region,
};
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::{tint::Tint, words};

pub enum QuickEvent {
    Added(Box<Event>),
    /// Something went to another part of the hub, for this day.
    Planned(Date),
    /// Somebody wants to look at the rest before it is saved.
    Edit(Box<EventDetails>),
}

/// Adds an event from a sentence, or a task. What it understands is shown while you type.
pub struct Quick {
    text: Entity<InputState>,
    calendars: Arc<Vec<Calendar>>,
    people: Arc<Vec<Person>>,
    /// Where events go, if somebody picked one.
    calendar: Option<Uuid>,
    draft: Option<EventDraft>,
    asked: u64,
    /// Whether the draft says what the text does. It takes a moment after every letter.
    is_read: bool,
    /// Somebody pressed Enter before that.
    adds_when_read: bool,
    saving: bool,
    trouble: Option<SharedString>,
}

impl EventEmitter<QuickEvent> for Quick {}

impl Quick {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| InputState::new(window, cx).placeholder("Type a new event or task"));
        cx.subscribe_in(&text, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.read(false, window, cx),
            InputEvent::PressEnter { .. } => this.add(window, cx),
            _ => {}
        })
        .detach();
        cx.observe_global_in::<HubIs>(window, |this, window, cx| {
            if this.trouble.is_some() && !this.saving && *cx.global::<HubIs>() == HubIs::There {
                this.read(false, window, cx);
            }
        })
        .detach();
        Self {
            text,
            calendars: Arc::default(),
            people: Arc::default(),
            calendar: None,
            draft: None,
            asked: 0,
            is_read: true,
            adds_when_read: false,
            saving: false,
            trouble: None,
        }
    }

    pub fn set_known(&mut self, calendars: Arc<Vec<Calendar>>, people: Arc<Vec<Person>>, cx: &mut Context<Self>) {
        (self.calendars, self.people) = (calendars, people);
        cx.notify();
    }

    fn read(&mut self, then_add: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.asked += 1;
        self.trouble = None;
        let asked = self.asked;
        let text = self.text.read(cx).value().to_string();
        self.is_read = text.trim().is_empty();
        self.adds_when_read = then_add && !self.is_read;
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
                let is_to_add = std::mem::take(&mut this.adds_when_read);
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
        let wanted = self.calendars.iter().find(|calendar| takes_new(calendar) && Some(calendar.id) == wanted);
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
        Some(details)
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asked += 1;
        self.is_read = true;
        self.adds_when_read = false;
        self.draft = None;
        self.calendar = None;
        self.trouble = None;
        self.text.update(cx, |text, cx| text.set_value("", window, cx));
        cx.notify();
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_read {
            match self.trouble {
                Some(_) => self.read(true, window, cx),
                None => self.adds_when_read = true,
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
                    session.touch_provided(calendar, &touch).await.map(|()| QuickEvent::Planned(day))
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

    fn understood(&self, draft: &EventDraft, cx: &mut Context<Self>) -> AnyElement {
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
        parts
            .extend(draft.repeats.clone().filter(|_| is_event).map(|text| part(Icon::Repeat, text).into_any_element()));
        if is_event && !draft.location.is_empty() {
            parts.push(part(Icon::Place, draft.location.clone()).into_any_element());
        }
        if is_event && !draft.people.is_empty() {
            let count = draft.people.len();
            let words = if count == 1 { "1 person".to_owned() } else { format!("{count} people") };
            parts.push(part(Icon::Person, words).into_any_element());
        }
        let own: Vec<&Calendar> = self.calendars.iter().filter(|calendar| takes_new(calendar)).collect();
        let target = self.target().map(|calendar| calendar.id);
        let calendars = own.into_iter().map(|calendar| {
            let (id, tint) = (calendar.id, Tint::of(&calendar.details.color, &style));
            let picked = target == Some(id);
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
        let icon = icon.or_else(|| self.target()?.details.icon.clone());
        let title = if draft.title.is_empty() { "Add a title.".to_owned() } else { draft.title.clone() };

        panel(&style)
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
            .children(self.trouble.clone().map(|words| div().text_body(&style).text_color(c.critical).child(words)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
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
            .into_any_element()
    }
}

/// What comes up below the field.
fn panel(style: &Style) -> Stateful<Div> {
    div()
        .id("understood")
        .occlude()
        .flex()
        .flex_col()
        .gap(px(12.))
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
        let understood = self.draft.clone().map(|draft| self.understood(&draft, cx));
        let trouble = self
            .trouble
            .clone()
            .filter(|_| understood.is_none())
            .map(|words| panel(&style).text_body(&style).text_color(c.critical).child(words).into_any_element());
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
                    .border_color(if understood.is_some() { c.accent } else { c.control_border })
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
                                .text_size(style.metrics.body),
                        ),
                    )
                    .when(understood.is_some(), |this| {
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
            .children(understood.or(trouble).map(|panel| {
                // Wherever the field is, all of it stays inside the window.
                let panel = div().w(px(440.)).child(div().child(panel).opens(false));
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
