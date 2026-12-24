//! Everybody the hub knows: where they are, what is on with them, and when they have their birthday. Each of them has a
//! window of their own.

mod care;
mod one_line;
mod person;
mod year;

use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, ClickEvent, Context, ElementId, Entity, SharedString, Window, div, px};
use hub_app::{Account, Hit, HomePeople, Loaded, Section, failure, online, show, words::capital};
use hub_calendar_ui::{Birthday, Everybody, birthdays, next_for_everybody, read_birthday};
use hub_client::{
    Error, Session,
    protocol::{Person, PersonSummary, clean_name},
};
use hub_messages_ui::{Friend, InShort, Steady, can_write_to, friends, where_people_are, write_to};
use hub_ui::{
    ActiveStyle, Avatar, Button, Card, Field, Icon, Link, Notice, StyledText, Tile, Tone, Toolbar, flyout,
    motion::Rise, page_width, screen, smooth,
};
use jiff::ZonedDateTime;

pub const PEOPLE: Section =
    Section::new("people", "People", Icon::People, |window, cx| cx.new(|cx| People::new(window, cx)).into())
        .size(880., 760.)
        .things(|key, cx| Some(person::thing(key.parse().ok()?, cx)))
        .opens(|thing, _| {
            let person = thing.is("home", "person")?;
            Some(Rc::new(move |_, cx| show(person::thing(person, cx), cx)))
        })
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
    next: Entity<Everybody>,
    /// In the homes that are connected with this one.
    friends: Steady<Vec<(String, Vec<Friend>)>>,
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
        let next = next_for_everybody(cx);
        cx.observe(&next, |_, _, cx| cx.notify()).detach();
        Self {
            people: Loaded::Loading,
            birthdays: Loaded::Loading,
            name,
            born,
            asks: false,
            adding: false,
            trouble: None,
            where_they_are: Steady::new(where_people_are, cx),
            next,
            friends: Steady::new(friends, cx),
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

    /// The few words under a name.
    fn note(&self, person: &PersonSummary, cx: &mut Context<Self>) -> SharedString {
        let id = person.person.id;
        let today = ZonedDateTime::now().date();
        let birthday = self.birthdays.ready().into_iter().flatten().find(|other| other.person == id);
        let days = birthday.map(|birthday| (birthday, (birthday.day - today).get_days()));
        match days {
            Some((birthday, 0)) => return format!("{} today!", capital(&birthday.words)).into(),
            Some((birthday, 1)) => return format!("{} tomorrow", capital(&birthday.words)).into(),
            _ => {}
        }
        if id == cx.global::<Account>().me.person.id {
            return "You".into();
        }
        if let Some(place) = self.where_they_are.get(cx).get(&id) {
            return place.clone();
        }
        match days {
            Some((birthday, days)) if days <= SOON => format!("{} in {days} days", capital(&birthday.words)).into(),
            Some((birthday, _)) => {
                format!("{} on {}", capital(&birthday.words), birthday.day.strftime("%-d %B")).into()
            }
            None => "".into(),
        }
    }

    /// Somebody at home, and what comes next for them.
    fn card(&self, person: &PersonSummary, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let (id, name) = (person.person.id, person.person.name.clone());
        let note = self.note(person, cx);
        let is_there = self.where_they_are.get(cx).get(&id).is_some_and(|place| *place == note);
        let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| show(person::thing(id, cx), cx);
        let write = can_write_to(id, cx).then(|| write_button(id, &name));
        let top = Tile::new("open", name.clone(), open).child(
            div().flex().items_center().gap(px(14.)).child(Avatar::new(name.clone()).of(id).size(px(48.))).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_subtitle(&style).truncate().child(name))
                    // As high without a word, because the words may come later.
                    .child(
                        div()
                            .h(px(18.))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_caption(&style)
                            .text_color(style.colors.text_secondary)
                            .when(is_there, |this| this.child(Icon::Place.size(px(12.))))
                            .child(div().min_w_0().truncate().child(note)),
                    ),
            ),
        );
        Card::new().flush().child(
            div()
                .p(px(6.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(div().flex_1().min_w_0().child(top))
                        .children(write.map(|write| div().flex_none().px(px(6.)).child(write))),
                )
                .child(self.next.read(cx).of(id, cx)),
        )
    }

    /// Those in another home. What is on with them is not known here, so there is only their name and a way to write.
    fn friends_in(&self, home: &str, people: &[Friend], columns: u16, cx: &App) -> impl IntoElement + use<> {
        let style = cx.style();
        let people = people.iter().map(|(id, name)| {
            let (id, name) = (*id, SharedString::from(name.clone()));
            let write = move |_: &ClickEvent, _: &mut Window, cx: &mut App| write_to(id, cx);
            Card::new().flush().child(
                div().id(ElementId::Uuid(id)).p(px(6.)).child(
                    Tile::new("write", format!("Message {name}"), write).child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(Avatar::new(name.clone()).of(id).size(px(32.)))
                            .child(div().flex_1().min_w_0().truncate().text_strong(&style).child(name))
                            .child(Icon::Comment.size(px(16.))),
                    ),
                ),
            )
        });
        let people: Vec<_> = people.collect();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().text_strong(&style).child(home.to_owned()))
            .child(div().grid().grid_cols(columns).gap(px(12.)).children(people))
    }

    /// The button that asks for a name in a small sheet under it.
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
                let born = Field::new(born, "Birthday (optional)").disabled(*adding);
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
                        .child(format!("{name} is already here."))
                        .child(open)
                });
                div()
                    .w(px(320.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(Field::new(name, "Name").icon(Icon::Person).disabled(*adding))
                    .child(smooth("known").in_gap(px(10.)).children(known))
                    .child(div().flex().items_end().gap(px(8.)).child(div().flex_1().child(born)).child(button))
                    .child(
                        div()
                            .text_caption(&style)
                            .text_color(style.colors.text_secondary)
                            .child("You can also add people without an account, such as children and grandparents."),
                    )
                    .child(
                        smooth("trouble")
                            .in_gap(px(10.))
                            .children(trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
                    )
            }
        };
        let trigger = Button::new("new", "Add person").primary().icon(Icon::Add).folds();
        flyout("somebody-else", trigger, Anchor::TopRight, content, cx).open(self.asks).on_open_change(
            move |open, window, cx| {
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
            },
        )
    }
}

fn write_button(id: uuid::Uuid, name: &str) -> impl IntoElement + use<> {
    Button::icon_only("write", Icon::Comment, format!("Message {}", first_name(name)))
        .on_click(move |_, _, cx| write_to(id, cx))
}

impl Render for People {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        /// Narrower than this, a card has no room for what is on.
        const CARD: f32 = 330.;
        let style = cx.style();
        let columns = ((f32::from(page_width(window, cx)) - 48.) / CARD).floor().clamp(1., 4.) as u16;
        let body = match &self.people {
            Loaded::Ready(people) => {
                // Whoever is new comes into view, and the others only make room.
                let cards = people.iter().enumerate().map(|(turn, person)| {
                    let id = ElementId::Uuid(person.person.id);
                    div().id(id.clone()).min_w_0().child(self.card(person, cx)).rise(id, turn)
                });
                let cards: Vec<_> = cards.collect();
                let today = ZonedDateTime::now().date();
                let birthdays = self.birthdays.ready().filter(|birthdays| !birthdays.is_empty());
                let birthdays = birthdays.map(|birthdays| year::draw(birthdays, today, cx));
                let friends = self.friends.get(cx).clone();
                let friends = friends.iter().map(|(home, people)| self.friends_in(home, people, columns, cx));
                let friends: Vec<_> = friends.collect();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(22.))
                    .w_full()
                    .max_w(px(1400.))
                    .mx_auto()
                    .child(smooth("cards").child(div().grid().grid_cols(columns).gap(px(12.)).children(cards)))
                    .child(smooth("birthdays").in_gap(px(22.)).children(birthdays))
                    .child(smooth("friends").in_gap(px(22.)).children(
                        (!friends.is_empty()).then(|| div().flex().flex_col().gap(px(22.)).children(friends)),
                    ))
                    .into_any_element()
            }
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        let add = self.somebody_else(cx).into_any_element();
        screen(
            Toolbar::new(PEOPLE.name).right(add),
            div().id("people").size_full().overflow_y_scroll().px(px(24.)).pt(px(20.)).pb(px(28.)).child(body),
            cx,
        )
        .bg(style.colors.pane)
    }
}
