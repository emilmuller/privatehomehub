//! Everybody the hub knows, face by face. Each of them has a window of their own.

mod person;

use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, ElementId, Entity, SharedString, Window, div, px, relative};
use hub_app::{Account, Hit, HomePeople, Loaded, Section, failure, online, show};
use hub_calendar_ui::{Birthday, birthdays};
use hub_client::protocol::{PersonSummary, clean_name};
use hub_messages_ui::{follow_where_people_are, where_is};
use hub_ui::{
    ActiveStyle, Button, Field, Icon, Notice, Portrait, StyledText, Tone, Toolbar, flyout, motion::Rise, smooth,
};
use jiff::ZonedDateTime;

pub const PEOPLE: Section =
    Section::new("people", "People", Icon::People, |window, cx| cx.new(|cx| People::new(window, cx)).into())
        .size(860., 680.)
        .things(|key, cx| Some(person::thing(key.parse().ok()?, cx)))
        .finds(|words, cx| {
            let known = HomePeople::all(cx).iter().filter(|person| person.name.to_lowercase().contains(words));
            let hit = |person: &hub_client::protocol::Person| {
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

struct People {
    people: Loaded<Vec<PersonSummary>>,
    birthdays: Loaded<Vec<Birthday>>,
    /// For somebody new.
    name: Entity<InputState>,
    asks: bool,
    adding: bool,
    trouble: Option<SharedString>,
}

impl People {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.people, |session| async move { session.people().await });
        Loaded::follow(cx, &["people", "calendars"], |this: &mut Self| &mut this.birthdays, birthdays);
        follow_where_people_are(cx);
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Nora Hill"));
        cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.add(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        Self { people: Loaded::Loading, birthdays: Loaded::Loading, name, asks: false, adding: false, trouble: None }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(name) = clean_name(&self.name.read(cx).value()) else { return };
        if self.adding {
            return;
        }
        self.adding = true;
        self.trouble = None;
        let session = Account::session(cx);
        let call = online(cx, async move { session.add_person(&name).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.adding = false;
                match answer {
                    Ok(_) => {
                        this.asks = false;
                        this.name.update(cx, |name, cx| name.set_value("", window, cx));
                    }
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
            Some((birthday, 0)) => format!("{} today!", person::capital(&birthday.words)).into(),
            Some((birthday, 1)) => format!("{} tomorrow", person::capital(&birthday.words)).into(),
            _ if person.person.id == cx.global::<Account>().me.person.id => "You".into(),
            days => where_is(person.person.id, cx).unwrap_or_else(|| match days {
                Some((birthday, days)) if days <= SOON => {
                    format!("{} in {days} days", person::capital(&birthday.words)).into()
                }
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
                let Self { name, adding, trouble, .. } = this.read(cx);
                let add = this.clone();
                let button = Button::new("add", "Add")
                    .primary()
                    .large()
                    .busy(*adding)
                    .disabled(name.read(cx).value().trim().is_empty())
                    .on_click(move |_, window, cx| add.update(cx, |this, cx| this.add(window, cx)));
                let field = div().flex_1().child(Field::new(name, "Their name").icon(Icon::Person).disabled(*adding));
                div()
                    .w(px(320.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(div().flex().items_end().gap(px(8.)).child(field).child(button))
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
        flyout("somebody-else", Portrait::empty("new", "Somebody else"), Anchor::TopCenter, content, cx)
            .open(self.asks)
            .on_open_change(move |open, window, cx| {
                this.update(cx, |this, cx| {
                    (this.asks, this.trouble) = (*open, None);
                    if *open {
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
                    let call = name.split_whitespace().next().unwrap_or(&name).to_owned();
                    let open = move |_: &_, _: &mut Window, cx: &mut gpui_kit::App| show(person::thing(id, cx), cx);
                    Portrait::new(ElementId::Uuid(id), name, call, open).of(id).note(self.note(person, cx))
                });
                let faces: Vec<_> = faces.collect();
                let faces = faces.into_iter().map(IntoElement::into_any_element).chain([somebody_else]);
                let faces = faces
                    .enumerate()
                    .map(|(turn, face)| div().child(face).rise(("face", turn), turn))
                    .collect::<Vec<_>>();
                div()
                    .relative()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(14.))
                    .max_w(px(900.))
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
                        .child(faces),
                ),
            )
    }
}
