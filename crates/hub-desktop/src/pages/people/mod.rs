//! Everybody the hub knows, face by face. Each of them has a window of their own.

mod care;
mod one_line;
mod person;

use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, ElementId, Entity, SharedString, Window, div, px, relative};
use hub_app::{Account, Hit, HomePeople, Loaded, Section, failure, online, show, words::capital};
use hub_calendar_ui::{Birthday, birthdays, read_birthday};
use hub_client::{
    Error, Session,
    protocol::{Person, PersonSummary, clean_name},
};
use hub_messages_ui::{InShort, Steady, where_people_are};
use hub_ui::{
    ActiveStyle, Button, Field, Icon, Link, Notice, Portrait, StyledText, Tone, Toolbar, flyout, motion::Rise, smooth,
};
use jiff::ZonedDateTime;

pub const PEOPLE: Section =
    Section::new("people", "People", Icon::People, |window, cx| cx.new(|cx| People::new(window, cx)).into())
        .size(860., 680.)
        .things(|key, cx| Some(person::thing(key.parse().ok()?, cx)))
        .finds(|words, cx| {
            let known = HomePeople::all(cx).iter().filter(|person| person.name.to_lowercase().contains(words));
            let hit = |person: &Person| {
                let id = person.id;
                Hit {
                    icon: Icon::Person,
                    color: None,
                    title: person.name.clone().into(),
                    note: "".into(),
                    open: Rc::new(move |_, cx| show(person::thing(id, cx), cx)),
                }
            };
            gpui_kit::Task::ready(known.map(hit).collect())
        });

/// What the hub says when this has to be fetched again.
pub const TOPICS: &[&str] = &["entities", "people", "accounts"];

/// A birthday is worth a word from this many days before.
const SOON: i32 = 30;

/// What to call somebody whose whole name is this.
fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

/// Adds somebody, with the day they were born if `born` says one. `None` if it says something else.
async fn add(session: &Session, name: &str, born: String) -> Result<Option<Person>, Error> {
    let day = if born.is_empty() { None } else { read_birthday(session, born.clone()).await? };
    if day.is_none() && !born.is_empty() {
        return Ok(None);
    }
    let person = session.add_person(name).await?;
    if day.is_some()
        && let Err(error) = session.set_birthday(person.id, day).await
    {
        // They are here, and their window asks for it again.
        tracing::warn!(%error, "the birthday of somebody new was not saved");
    }
    Ok(Some(person))
}

struct People {
    people: Loaded<Vec<PersonSummary>>,
    birthdays: Loaded<Vec<Birthday>>,
    /// For somebody new.
    name: Entity<InputState>,
    born: Entity<InputState>,
    asks: bool,
    adding: bool,
    trouble: Option<SharedString>,
    where_they_are: Steady<InShort>,
}

impl People {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.people, |session| async move { session.people().await });
        Loaded::follow(cx, &["people", "calendars"], |this: &mut Self| &mut this.birthdays, birthdays);
        let [name, born] = ["Nora Hill", care::A_DAY].map(|example| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder(example));
            cx.subscribe_in(&field, window, |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } => this.add(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            })
            .detach();
            field
        });
        Self {
            people: Loaded::Loading,
            birthdays: Loaded::Loading,
            name,
            born,
            asks: false,
            adding: false,
            trouble: None,
            where_they_are: Steady::new(where_people_are, cx),
        }
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        let Ok(name) = clean_name(&self.name.read(cx).value()) else { return };
        if self.adding {
            return;
        }
        self.adding = true;
        self.trouble = None;
        let (session, born) = (Account::session(cx), self.born.read(cx).value().trim().to_owned());
        let call = online(cx, async move { add(&session, &name, born).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.adding = false;
                match answer {
                    Ok(Some(person)) => {
                        this.asks = false;
                        show(person::thing(person.id, cx), cx);
                    }
                    Ok(None) => this.trouble = Some(care::NO_DAY.into()),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// The few words under a face.
    fn note(&self, person: &PersonSummary, cx: &mut Context<Self>) -> SharedString {
        let today = ZonedDateTime::now().date();
        let birthday = self.birthdays.ready().into_iter().flatten().find(|other| other.person == person.person.id);
        let days = birthday.map(|birthday| (birthday, (birthday.day - today).get_days()));
        match days {
            Some((birthday, 0)) => format!("{} today!", capital(&birthday.words)).into(),
            Some((birthday, 1)) => format!("{} tomorrow", capital(&birthday.words)).into(),
            _ if person.person.id == cx.global::<Account>().me.person.id => "You".into(),
            days => self.where_they_are.get(cx).get(&person.person.id).cloned().unwrap_or_else(|| match days {
                Some((birthday, days)) if days <= SOON => format!("{} in {days} days", capital(&birthday.words)).into(),
                _ => " ".into(),
            }),
        }
    }

    /// The empty place at the end, which asks for a name in a small sheet under it.
    fn somebody_else(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity();
        let content = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                let style = cx.style();
                let Self { name, born, adding, trouble, .. } = this.read(cx);
                let written = name.read(cx).value();
                let add = this.clone();
                let button = Button::new("add", "Add")
                    .primary()
                    .large()
                    .busy(*adding)
                    .disabled(written.trim().is_empty())
                    .on_click(move |_, _, cx| add.update(cx, |this, cx| this.add(cx)));
                let born = Field::new(born, "Their birthday, if you know it").disabled(*adding);
                // Whoever is here already should not end up here twice.
                let known = HomePeople::called(&written, cx).map(|known| {
                    let name = HomePeople::name(known, cx).unwrap_or_default();
                    let open = this.clone();
                    let open = Link::new("known", format!("Open {}", first_name(name)), move |_, _, cx| {
                        open.update(cx, |this, cx| {
                            this.asks = false;
                            show(person::thing(known, cx), cx);
                            cx.notify();
                        });
                    });
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_caption(&style)
                        .child(format!("{name} is here already."))
                        .child(open)
                });
                div()
                    .w(px(320.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(Field::new(name, "Their name").icon(Icon::Person).disabled(*adding))
                    .child(smooth("known").in_gap(px(10.)).children(known))
                    .child(div().flex().items_end().gap(px(8.)).child(div().flex_1().child(born)).child(button))
                    .child(
                        div()
                            .text_caption(&style)
                            .text_color(style.colors.text_secondary)
                            .child("Children and grandparents can be here without an account."),
                    )
                    .child(
                        smooth("trouble")
                            .in_gap(px(10.))
                            .children(trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
                    )
            }
        };
        flyout("somebody-else", Portrait::empty("new", "Somebody else").note(""), Anchor::TopCenter, content, cx)
            .open(self.asks)
            .on_open_change(move |open, window, cx| {
                this.update(cx, |this, cx| {
                    (this.asks, this.trouble) = (*open, None);
                    if *open {
                        for field in [&this.name, &this.born] {
                            field.update(cx, |field, cx| field.set_value("", window, cx));
                        }
                        this.name.update(cx, |name, cx| name.focus(window, cx));
                    }
                    cx.notify();
                });
            })
    }
}

impl Render for People {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let somebody_else = self.somebody_else(cx).into_any_element();
        let faces = match &self.people {
            Loaded::Ready(people) => {
                let faces = people.iter().map(|person| {
                    let (id, name) = (person.person.id, person.person.name.clone());
                    let call = first_name(&name).to_owned();
                    let open = move |_: &_, _: &mut Window, cx: &mut gpui_kit::App| show(person::thing(id, cx), cx);
                    let portrait = Portrait::new("portrait", name, call, open).of(id).note(self.note(person, cx));
                    (ElementId::Uuid(id), portrait.into_any_element())
                });
                let faces: Vec<_> = faces.collect();
                let faces = faces.into_iter().chain([("somebody-else-too".into(), somebody_else)]);
                // Whoever is new comes into view, and the others only make room.
                let faces =
                    faces.enumerate().map(|(turn, (id, face))| div().child(face).rise(id, turn)).collect::<Vec<_>>();
                div()
                    .relative()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(14.))
                    .w_full()
                    .max_w(px(900.))
                    .mx_auto()
                    .children(faces)
                    .into_any_element()
            }
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(style.colors.pane)
            .child(Toolbar::new(PEOPLE.name).bare())
            .child(
                div().id("people").flex_1().min_h_0().overflow_y_scroll().child(
                    div()
                        .min_h_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .px(px(28.))
                        .pb(relative(0.18))
                        // Another row moves the ones that are there.
                        .child(smooth("faces").child(faces)),
                ),
            )
    }
}
