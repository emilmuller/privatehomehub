//! Everybody the hub knows: where they are, what is on with them, and when they have their birthday. Beside them are the
//! homes of friends that are connected with this one. Each person can have a window of their own.

mod care;
mod child;
mod contacts;
mod facts;
mod file;
mod group;
mod groups;
mod one_line;
pub mod person;
mod ways;
mod wiki;
mod year;

use std::{collections::HashMap, rc::Rc};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, Context, ElementId, Entity, MouseButton, MouseDownEvent, SharedString, Window,
    div, px,
};
use hub_app::{
    Account, AskHub, Circles, GroupPictures, HomePeople, INVITE, Loaded, Part, Section, Seen, add_group, did_not_work,
    failure, go_to_and, group_deeds, group_face, keep_in, online, show, words::capital,
};
use hub_attachments_ui::AttachmentList;
use hub_calendar_ui::{Everybody, next_for_everybody};
use hub_client::Birthday;
use hub_client::{
    Error, Session,
    protocol::{Circle, DeletedCircle, Person, PersonSummary, clean_name},
};
use hub_homes_ui::{HomesPage, OTHER_HOMES, Wish};
use hub_messages_ui::{InShort, NewMeeting, Steady, can_write_to, friends, message_group, where_people_are, write_to};
use hub_ui::{
    ActiveStyle, AfterClick, Avatar, Button, Card, Edge, Field, FormGroup, Icon, Link, ListKey, ListKeys, Notice,
    PAGE_EDGE, Picked, RightClickMenu, Scrolls, Side, StyledText, Tile, Tone, Toolbar, Tools, Turn, flyout, form_block,
    heading, high, home_sign, list_room, motion::Appears, open_menu, options, page_width, screen, side, side_heading,
    side_icon, side_title, smooth, switch, with_list,
};
use hub_views::{
    chat::{Friend, first_name},
    people::is_young,
};
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

use contacts::{ContactsPage, ToPeople};

pub const PEOPLE: Section =
    Section::new(hub_app::PEOPLE, "People", Icon::People, |window, cx| People::of(window, cx).into())
        .seen(Seen::Each)
        .about("Your family, contacts and other homes")
        .also("family members, users, phone number, birthdays, who lives here, shoe size, familie, brukere, bursdager")
        .parts(&[
            Part::of(INVITE, Icon::PersonAdd)
                .also(
                    "add family member, add user, add person, invite someone, new account, child account, new baby, \
                     add my brother, grandma, partner, legg til person, inviter",
                )
                .entered(|window, cx| {
                    People::of(window, cx).update(cx, |this, cx| this.ask(window, cx));
                }),
            Part::of("Contacts", Icon::Phone).also("address book, phone numbers, addresses, kontakter").entered(
                |window, cx| {
                    People::of(window, cx).update(cx, |this, cx| this.go(Here::Contacts, cx));
                },
            ),
            Part::of("Groups", Icon::Named("group")).also("who sees what together, parents only").entered(
                |window, cx| {
                    People::of(window, cx).update(cx, |this, cx| this.go(Here::Everybody, cx));
                },
            ),
        ])
        .size(1080., 780.)
        .handles(file::HANDLES)
        .things(|key, cx| match group::from_key(key) {
            Some(group) => Some(group::thing(group, cx)),
            None => Some(person::thing(key.parse().ok()?, cx)),
        })
        .opens(|thing, _| {
            if let Some(contact) = thing.is("home", "contact") {
                return Some(Rc::new(move |_, cx| {
                    go_to_and(PEOPLE.id, move |window, cx| show_contact(contact, window, cx), cx)
                }));
            }
            if let Some(group) = thing.is("home", "group") {
                return Some(Rc::new(move |_, cx| {
                    go_to_and(PEOPLE.id, move |window, cx| show_group(group, window, cx), cx)
                }));
            }
            if let Some(fact) = thing.is("home", "fact") {
                return Some(Rc::new(move |_, cx| show_whose(fact, cx)));
            }
            let person = thing.is("home", "person")?;
            Some(Rc::new(move |_, cx| show(person::thing(person, cx), cx)))
        });

/// Files and whatever else belongs to somebody, such as a passport or an insurance policy. More can be dropped on it.
fn attached(attachments: &Entity<AttachmentList>, cx: &App) -> FormGroup {
    let list = form_block().py(px(6.)).id("attachments").child(attachments.clone());
    FormGroup::new().title("Attachments").child(AttachmentList::takes_drops(attachments, list, cx))
}

fn show_contact(contact: Uuid, window: &mut Window, cx: &mut App) {
    People::of(window, cx).update(cx, |this, cx| {
        this.contacts.update(cx, |contacts, cx| contacts.show(contact, window, cx));
        this.go(Here::Contacts, cx);
    });
}

fn show_group(group: Uuid, window: &mut Window, cx: &mut App) {
    People::of(window, cx).update(cx, |this, cx| this.go(Here::Group(group), cx));
}

/// Opens the person that a fact is about.
fn show_whose(fact: Uuid, cx: &mut App) {
    let session = Account::session(cx);
    let found = online(cx, async move { session.fact(fact).await });
    cx.spawn(async move |cx| {
        let found = found.await;
        cx.update(|cx| match found {
            Ok(fact) => show(person::thing(fact.about, cx), cx),
            Err(error) => did_not_work("Couldn't open it.", &error, cx),
        });
    })
    .detach();
}

/// What the hub says when this has to be fetched again.
pub const TOPICS: &[&str] = &["entities", "people", "accounts"];

/// The list beside the page, for [`hub_ui::side_width`].
const LIST: &str = "people-list";
const LIST_WIDTH: f32 = 220.;

/// A birthday is worth a word from this many days before.
const SOON: i32 = 30;

/// Adds somebody, with the day they were born if `born` says one. `None` if it says something else.
async fn add(session: &Session, name: &str, born: String) -> Result<Option<(Person, Option<Date>)>, Error> {
    let day = if born.is_empty() { None } else { session.read_birthday(born.clone()).await? };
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
    Ok(Some((person, day)))
}

/// What is shown beside the list.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Here {
    Everybody,
    Person(Uuid),
    /// Some of those at home.
    Group(Uuid),
    /// Those outside the home.
    Contacts,
    /// The homes of friends, all of them or one.
    Homes,
}

/// A row of the list.
#[derive(Clone, PartialEq)]
enum Row {
    To(Here),
    /// It is no page, and asks who is in it.
    NewGroup,
    Home(Option<Uuid>),
}

struct People {
    here: Here,
    keys: ListKeys,
    /// Those that somebody looked at, so that going back to one is instant.
    known: HashMap<Uuid, Entity<person::Person>>,
    groups: HashMap<Uuid, Entity<group::Group>>,
    deleted_groups: Loaded<Vec<DeletedCircle>>,
    contacts: Entity<ContactsPage>,
    homes: Entity<HomesPage>,
    people: Loaded<Vec<PersonSummary>>,
    birthdays: Loaded<Vec<Birthday>>,
    /// For somebody new.
    name: Entity<InputState>,
    born: Entity<InputState>,
    asks: bool,
    /// Whether it is about somebody at home, and not still a question whom to invite.
    is_at_home: bool,
    /// Whether they get an invitation right away.
    gets_account: bool,
    adding: bool,
    trouble: Option<SharedString>,
    where_they_are: Steady<InShort>,
    next: Entity<Everybody>,
    /// Whose page opens with an invitation, and whether it is for a child.
    invites: Option<(Uuid, bool)>,
    /// In the homes that are connected with this one.
    friends: Steady<Vec<(String, Vec<Friend>)>>,
}

impl People {
    fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.people, |session| async move { session.people().await });
        Loaded::follow(
            cx,
            &["people", "calendars"],
            |this: &mut Self| &mut this.birthdays,
            async |session| session.birthdays().await,
        );
        let deleted = |session: Session| async move { session.deleted_circles().await };
        Loaded::follow(cx, &[], |this: &mut Self| &mut this.deleted_groups, deleted);
        let [name, born] = ["Add name", care::A_DAY].map(|example| {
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
        cx.observe_global::<Circles>(Self::follow_groups).detach();
        cx.observe_global::<GroupPictures>(|_, cx| cx.notify()).detach();
        let contacts = ContactsPage::of(window, cx);
        cx.observe(&contacts, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&contacts, window, |this, _, _: &ToPeople, window, cx| this.keys.focus(window, cx)).detach();
        let homes = HomesPage::of(window, cx);
        cx.observe(&homes, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&homes, |this, _, wish: &Wish, cx| match wish {
            Wish::ComeForward => this.go(Here::Homes, cx),
            Wish::Write(id) => write_to(*id, cx),
        })
        .detach();
        let keys = ListKeys::new(cx);
        keys.focus(window, cx);
        Self {
            here: Here::Everybody,
            keys,
            known: HashMap::new(),
            groups: HashMap::new(),
            deleted_groups: Loaded::Loading,
            contacts,
            homes,
            people: Loaded::Loading,
            birthdays: Loaded::Loading,
            name,
            born,
            asks: false,
            is_at_home: false,
            gets_account: true,
            adding: false,
            trouble: None,
            where_they_are: Steady::new(where_people_are, cx),
            next,
            invites: None,
            friends: Steady::new(friends, cx),
        }
    }

    fn go(&mut self, here: Here, cx: &mut Context<Self>) {
        self.here = here;
        cx.notify();
    }

    /// Leaves the page of a group that this person is not in any more.
    fn follow_groups(&mut self, cx: &mut Context<Self>) {
        if let Here::Group(id) = self.here
            && self.groups.contains_key(&id)
            && Circles::get(id, cx).is_none()
        {
            self.here = Here::Everybody;
        }
        self.groups.retain(|id, _| Circles::get(*id, cx).is_some());
        cx.notify();
    }

    fn go_to(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        self.keys.reveal();
        match row {
            Row::To(here) => self.go(*here, cx),
            Row::NewGroup => add_group(window, cx),
            Row::Home(home) => self.homes.update(cx, |homes, cx| homes.come_forward(*home, cx)),
        }
    }

    fn on_key(&mut self, key: &ListKey<Row>, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            // The keys only pass by what asks something.
            ListKey::Select(Row::NewGroup) => {}
            ListKey::Open(row @ Row::NewGroup) => self.go_to(row, window, cx),
            ListKey::Select(row) => self.go_to(row, window, cx),
            ListKey::Open(Row::To(Here::Contacts)) | ListKey::Unfold(Row::To(Here::Contacts)) => {
                self.contacts.update(cx, |contacts, cx| contacts.focus(window, cx));
            }
            ListKey::Open(Row::To(Here::Person(id))) => show(person::thing(*id, cx), cx),
            ListKey::Open(Row::To(Here::Group(id))) => show(group::thing(*id, cx), cx),
            // On to the page.
            ListKey::Open(_) => window.focus_next(cx),
            _ => {}
        }
    }

    fn list(&self, window: &Window, cx: &mut Context<Self>) -> Side {
        let homes = self.homes.read(cx);
        let here = match self.here {
            Here::Homes => Row::Home(homes.showing()),
            here => Row::To(here),
        };
        let mut rows: Vec<(Row, SharedString)> = Vec::new();
        let mut item =
            |row: Row, id: ElementId, front: AnyElement, name: SharedString, count, cx: &mut Context<Self>| {
                rows.push((row.clone(), name.clone()));
                let item = self.keys.item_with(id, front, name, count, row == here, cx);
                item.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    match (event.click_count(), &row) {
                        (2, Row::To(Here::Person(id))) => show(person::thing(*id, cx), cx),
                        (2, Row::To(Here::Group(id))) => show(group::thing(*id, cx), cx),
                        (2, Row::NewGroup) => {}
                        _ => this.go_to(&row, window, cx),
                    }
                }))
            };
        let icon = |icon, cx: &App| side_icon(icon, cx).into_any_element();
        let row = Row::To(Here::Everybody);
        let front = icon(Icon::People, cx);
        let everybody = item(row, "everybody".into(), front, "Everyone".into(), None, cx);
        let people: Vec<_> = self.people.ready().into_iter().flatten().map(|person| person.person.clone()).collect();
        let people = people.into_iter().map(|Person { id, name, .. }| {
            let name = SharedString::from(name);
            let face = Avatar::new(name.clone()).of(id).size(px(20.)).into_any_element();
            item(Row::To(Here::Person(id)), id.into(), face, name.clone(), None, cx)
                .on_mouse_down(MouseButton::Right, person_menu(id, name))
        });
        let people: Vec<_> = people.collect();
        let how_many = Some(self.contacts.read(cx).how_many()).filter(|number| *number > 0);
        let how_many = how_many.map(|number| SharedString::from(number.to_string()));
        let row = Row::To(Here::Contacts);
        let front = icon(Icon::Phone, cx);
        let contacts = item(row, "contacts".into(), front, "Contacts".into(), how_many, cx);
        let groups: Vec<Circle> = Circles::groups(cx).cloned().collect();
        let groups = groups.into_iter().map(|group| {
            let name = SharedString::from(group.name.clone().unwrap_or_default());
            let face = group_face(&group, px(20.), cx);
            item(Row::To(Here::Group(group.id)), group.id.into(), face, name, None, cx)
                .right_click_menu(move |_, _| group_menu(&group))
        });
        let groups: Vec<_> = groups.collect();
        let front = icon(Icon::Add, cx);
        let new_group = item(Row::NewGroup, "new-group".into(), front, "New group".into(), None, cx);
        let named: Vec<_> =
            self.homes.read(cx).all().iter().map(|home| (home.id, SharedString::from(home.name.clone()))).collect();
        // The page with all of them has the ways to connect one.
        let (sign, words) = match named.is_empty() {
            true => (Icon::Add, "Connect a home"),
            false => (Icon::Named("homes"), "All homes"),
        };
        let front = icon(sign, cx);
        let all_homes = item(Row::Home(None), "homes".into(), front, words.into(), None, cx);
        let named = named.into_iter().map(|(id, name)| {
            let front = home_sign(&name, px(18.)).into_any_element();
            item(Row::Home(Some(id)), id.into(), front, name, None, cx)
        });
        let named: Vec<_> = named.collect();
        let on_key = cx.listener(Self::on_key);
        let on_key = move |key, window: &mut Window, cx: &mut App| on_key(&key, window, cx);
        let content =
            div().size_full().flex().flex_col().child(side_title(PEOPLE.name, Tools::new(), window, cx)).child(
                self.keys
                    .over(div(), rows, Some(&here), on_key, cx)
                    .id("people-places")
                    .track_scroll(self.keys.scroll())
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .scrolls()
                    .gap(px(1.))
                    .px(px(8.))
                    .pb(px(12.))
                    .child(everybody)
                    .children(people)
                    .child(contacts)
                    .child(side_heading("Groups", cx))
                    .children(groups)
                    .child(new_group)
                    .child(side_heading(OTHER_HOMES.name, cx))
                    .child(all_homes)
                    .children(named),
            );
        side(LIST, Edge::Left, LIST_WIDTH, content, cx)
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        let Ok(name) = clean_name(&self.name.read(cx).value()) else { return };
        if self.adding {
            return;
        }
        self.adding = true;
        self.trouble = None;
        let (session, born) = (Account::session(cx), self.born.read(cx).value().trim().to_owned());
        let invites = self.gets_account && cx.global::<Account>().me.role.is_in_charge();
        cx.ask(async move { add(&session, &name, born).await }, move |this, answer, cx| {
            this.adding = false;
            match answer {
                Ok(Some((person, born))) => {
                    this.asks = false;
                    this.invites = invites
                        .then(|| (person.id, born.is_some_and(|born| is_young(born, ZonedDateTime::now().date()))));
                    this.go(Here::Person(person.id), cx);
                }
                Ok(None) => this.trouble = Some(care::NO_DAY.into()),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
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
        let open = cx.listener(move |this, _: &ClickEvent, _, cx| this.go(Here::Person(id), cx));
        let menu = person_menu(id, name.clone().into());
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
                            .h(high(18.))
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
                .id("card")
                .on_mouse_down(MouseButton::Right, menu)
                .px(px(2.))
                .py(px(6.))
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
            .child(heading(home.to_owned(), "", cx))
            .child(div().grid().grid_cols(columns).gap(px(12.)).children(people))
    }

    /// Opens the question whom somebody wants to add.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.asks, self.is_at_home, self.trouble, self.gets_account) = (true, false, None, true);
        for field in [&self.name, &self.born] {
            field.update(cx, |field, cx| field.set_value("", window, cx));
        }
        self.name.update(cx, |name, cx| name.focus(window, cx));
        cx.notify();
    }

    /// Who somebody wants to add. Everything after that is different.
    fn ask_whom(this: &Entity<Self>, cx: &App) -> AnyElement {
        let mut choices = vec![
            (Whom::AtHome, Picked::from("Someone at home").icon(Icon::Person).note("Everyone at home can see them")),
            (
                Whom::Guest,
                Picked::from("Guest in a meeting")
                    .icon(Icon::Named("video-call"))
                    .note("Joins from a browser with a link, without an account"),
            ),
            (
                Whom::Contact,
                Picked::from("Contact").icon(Icon::Phone).note("Only you can see them until you share them").divided(),
            ),
            (
                Whom::Group,
                Picked::from("Group").icon(Icon::Named("group")).note("Some of you, with a chat and shared files"),
            ),
        ];
        // Only administrators connect homes.
        if cx.global::<Account>().me.role.is_in_charge() {
            let home = Picked::from("Another home").icon(Icon::Named("homes"));
            choices.insert(1, (Whom::Home, home.note("Friends or family with their own hub")));
        }
        let (whom, choices): (Vec<_>, Vec<_>) = choices.into_iter().unzip();
        let this = this.clone();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| {
                this.asks = whom[index] == Whom::AtHome;
                match whom[index] {
                    Whom::AtHome => {
                        this.is_at_home = true;
                        this.name.update(cx, |name, cx| name.focus(window, cx));
                    }
                    Whom::Home => this.homes.update(cx, |homes, cx| homes.invite(window, cx)),
                    Whom::Guest => NewMeeting::ask(window, cx),
                    Whom::Contact => contacts::add(window, cx),
                    Whom::Group => add_group(window, cx),
                }
                cx.notify();
            });
        };
        div().w(px(300.)).child(options(&choices, pick, cx)).into_any_element()
    }

    /// The button for everybody who is not here yet, with a small sheet under it.
    fn somebody_else(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity();
        // The others can only add somebody without an account.
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        let content = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                let style = cx.style();
                let Self { name, born, is_at_home, gets_account, adding, trouble, .. } = this.read(cx);
                if !is_at_home {
                    return Self::ask_whom(&this, cx);
                }
                let account = is_in_charge.then(|| {
                    let this = this.clone();
                    switch("account", "Create an account", *gets_account, cx, move |on, _, cx| {
                        this.update(cx, |this, cx| {
                            this.gets_account = on;
                            cx.notify();
                        });
                    })
                });
                let words = match is_in_charge && *gets_account {
                    true => "You get an invitation to send to them next.",
                    false => "Without an account, they can still have a birthday, events and photos.",
                };
                let written = name.read(cx).value();
                let add = this.clone();
                let button = Button::new("add", "Add")
                    .primary()
                    .large()
                    .busy(*adding)
                    .needs(written.trim().is_empty().then_some("Enter a name"))
                    .on_click(move |_, _, cx| add.update(cx, |this, cx| this.add(cx)));
                let born = Field::new(born, "Birthday (optional)").disabled(*adding);
                // Whoever is here already should not end up here twice.
                let known = HomePeople::called(&written, cx).map(|known| {
                    let name = HomePeople::name(known, cx).unwrap_or_default();
                    let open = this.clone();
                    let open = Link::new("known", format!("Open {}", first_name(name)), move |_, _, cx| {
                        open.update(cx, |this, cx| {
                            this.asks = false;
                            this.go(Here::Person(known), cx);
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
                    .child(
                        FormGroup::new()
                            .child(Field::new(name, "Name").disabled(*adding))
                            .child(born)
                            .children(account),
                    )
                    .child(smooth("known").in_gap(px(10.)).children(known))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_caption(&style)
                                    .text_color(style.colors.text_secondary)
                                    .child(words),
                            )
                            .child(button),
                    )
                    .child(
                        smooth("trouble")
                            .in_gap(px(10.))
                            .children(trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
                    )
                    .into_any_element()
            }
        };
        let trigger = Button::new("new", "Add").primary().icon(Icon::PersonAdd).folds().in_toolbar();
        flyout("somebody-else", trigger, Anchor::TopCenter, content).open(self.asks).on_open_change(
            move |open, window, cx| {
                this.update(cx, |this, cx| {
                    if *open {
                        return this.ask(window, cx);
                    }
                    (this.asks, this.is_at_home, this.trouble) = (false, false, None);
                    cx.notify();
                });
            },
        )
    }
}

/// Whom somebody can add or invite.
#[derive(Clone, Copy, PartialEq)]
enum Whom {
    AtHome,
    Home,
    Guest,
    Contact,
    Group,
}

/// What can be done with somebody, with a right click.
fn person_menu(id: Uuid, name: SharedString) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        cx.stop_propagation();
        let mut options = vec![Picked::from("Open in new window").icon(Icon::Apart)];
        if can_write_to(id, cx) {
            options.push(Picked::from(format!("Message {}", first_name(&name))).icon(Icon::Comment));
        }
        let pick = move |index: usize, _: &mut Window, cx: &mut App| match index {
            0 => show(person::thing(id, cx), cx),
            _ => write_to(id, cx),
        };
        open_menu(event.position, options, pick, window, cx);
    }
}

/// The same for a group.
fn group_menu(group: &Circle) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + 'static + use<>) {
    let id = group.id;
    let (more, run) = group_deeds(group, true);
    let message = Picked::from("Message").icon(Icon::Comment);
    let apart = Picked::from("Open in new window").icon(Icon::Apart);
    let options = [message, apart].into_iter().chain(more).collect();
    let group = group.clone();
    let pick = move |index: usize, window: &mut Window, cx: &mut App| match index {
        0 => message_group(&group, cx),
        1 => show(group::thing(id, cx), cx),
        index => run(index - 2, window, cx),
    };
    (options, pick)
}

fn write_button(id: Uuid, name: &str) -> impl IntoElement + use<> {
    Button::icon_only("write", Icon::Comment, format!("Message {}", first_name(name)))
        .on_click(move |_, _, cx| write_to(id, cx))
}

impl Render for People {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Here::Person(id) = self.here {
            let known = self.known.entry(id);
            let person = known.or_insert_with(|| cx.new(|cx| person::Person::new(id, true, window, cx)));
            if let Some((_, is_child)) = self.invites.take_if(|(whom, _)| *whom == id) {
                person.update(cx, |person, cx| person.open_invitation(is_child, cx));
            }
        }
        if let Here::Group(id) = self.here {
            self.groups.entry(id).or_insert_with(|| cx.new(|cx| group::Group::new(id, true, window, cx)));
        }
        let page = Turn::to("here", self.here, window, cx).draw(|here| match here {
            Here::Everybody => self.everybody(window, cx),
            Here::Homes => self.homes.clone().into_any_element(),
            Here::Contacts => self.contacts.clone().into_any_element(),
            Here::Person(id) => div().size_full().children(self.known.get(id).cloned()).into_any_element(),
            Here::Group(id) => div().size_full().children(self.groups.get(id).cloned()).into_any_element(),
        });
        with_list(self.list(window, cx), page, AfterClick::Goes, window, cx)
    }
}

impl People {
    /// All of them at once, with what is on.
    fn everybody(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        /// Narrower than this, a card has no room for what is on.
        const CARD: f32 = 330.;
        let room = f32::from(page_width(window, cx)) - list_room(LIST, LIST_WIDTH, window, cx);
        let columns = ((room - 48.) / CARD).floor().clamp(1., 4.) as u16;
        let body = match &self.people {
            Loaded::Ready(people) => {
                // Whoever is new comes into view, and the others only make room.
                let cards = people.iter().map(|person| {
                    let id = ElementId::Uuid(person.person.id);
                    div().id(id.clone()).min_w_0().child(self.card(person, cx)).appears(id)
                });
                let cards: Vec<_> = cards.collect();
                let today = ZonedDateTime::now().date();
                let birthdays = self.birthdays.ready().filter(|birthdays| !birthdays.is_empty());
                let this = cx.weak_entity();
                let open = move |id, cx: &mut App| {
                    let _ = this.update(cx, |this, cx| this.go(Here::Person(id), cx));
                };
                let this = cx.weak_entity();
                let open_group = move |group: &Circle, _: &mut Window, cx: &mut App| {
                    let id = group.id;
                    let _ = this.update(cx, |this, cx| this.go(Here::Group(id), cx));
                };
                let deleted = self.deleted_groups.ready().map(Vec::as_slice).unwrap_or_default();
                let groups = groups::draw(columns, deleted, open_group, cx);
                let birthdays = birthdays.map(|birthdays| year::draw(birthdays, today, open, cx));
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
                    .child(smooth("groups").in_gap(px(22.)).child(groups))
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
            Toolbar::new("Everyone").inner().right(add),
            div().id("people").size_full().scrolls().px(PAGE_EDGE).pt(px(20.)).pb(px(28.)).child(body),
            cx,
        )
        .into_any_element()
    }
}
