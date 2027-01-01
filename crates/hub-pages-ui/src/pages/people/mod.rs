//! Everybody the hub knows: where they are, what is on with them, and when they have their birthday. Beside them are the
//! homes of friends that are connected with this one. Each person can have a window of their own.

mod belonging;
mod care;
mod child;
mod contacts;
mod everyone;
mod file;
mod group;
mod groups;
mod moving;
mod new_account;
mod one_line;
mod permissions;
pub mod person;
mod ways;
mod wiki;
mod year;

use std::{collections::HashMap, rc::Rc};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, Context, Div, ElementId, Entity, MouseButton, MouseDownEvent, SharedString,
    Window, div, px,
};
use hub_app::{
    Account, AskHub, Circles, GroupPictures, HomePeople, INVITE, Loaded, Part, Section, Seen, add_group, failure,
    go_to_and, group_deeds, group_face, keep_in, show,
};
use hub_attachments_ui::AttachmentList;
use hub_calendar_ui::{Everybody, next_for_everybody};
use hub_client::Birthday;
use hub_client::{
    Error, Session,
    protocol::{
        Circle, DeletedCircle, Person, PersonSummary, clean_name,
        contacts::{Contacts, Is},
    },
};
use hub_fields_ui::Details;
use hub_homes_ui::{HomesPage, OTHER_HOMES, Wish};
use hub_messages_ui::{InShort, NewMeeting, Steady, can_write_to, message_group, where_people_are, write_to};
use hub_ui::{
    ActiveStyle, AfterClick, Avatar, Button, CARD_EDGE, Edge, Field, FormGroup, Icon, LEAST_FACE, Link, ListKey,
    ListKeys, Notice, Picked, RightClickMenu, Scrolls, Side, StyledText, Tone, Tools, Turn, flyout, high, home_sign,
    open_menu, options, side, side_heading, side_icon, side_title, smooth, switch, with_list,
};
use hub_views::{
    chat::first_name,
    people::{NO_ACCOUNT, is_young},
};
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

use belonging::Belonging;
use contacts::{ContactsPage, ToPeople};

/// The ways to add what there is none of yet, in one line. A part of the page without anything in it would stand between
/// people and what they came for.
fn firsts(
    links: Vec<Link>,
    contacts: Option<&Contacts>,
    belonging: &Entity<Belonging>,
    details: &Entity<Details>,
    attachments: &Entity<AttachmentList>,
    cx: &App,
) -> Option<Div> {
    let belonging = contacts.and_then(|contacts| Belonging::first(belonging, contacts, cx));
    let all = [
        Details::first(details, cx).map(IntoElement::into_any_element),
        belonging.map(IntoElement::into_any_element),
        AttachmentList::first(attachments, cx).map(IntoElement::into_any_element),
    ];
    let all: Vec<_> = links.into_iter().map(IntoElement::into_any_element).chain(all.into_iter().flatten()).collect();
    (!all.is_empty()).then(|| div().flex().flex_wrap().gap_x(px(20.)).gap_y(px(8.)).px(CARD_EDGE).children(all))
}

pub const PEOPLE: Section =
    Section::new(hub_app::PEOPLE, "People", Icon::People, |window, cx| People::of(window, cx).into())
        .seen(Seen::Each)
        .about("Your family, everyone else you know, organizations and other homes")
        .also("family members, users, contacts, address book, phone numbers, birthdays, who lives here, shoe size, familie, brukere, kontakter, bursdager")
        .parts(&[
            Part::of(INVITE, Icon::PersonAdd)
                .also(
                    "add family member, add user, add person, invite someone, new account, child account, new baby, \
                     add my brother, grandma, partner, legg til person, inviter",
                )
                .entered(|window, cx| {
                    People::of(window, cx).update(cx, |this, cx| this.ask(window, cx));
                }),
            Part::of(contacts::OTHERS, contacts::icon(Is::Person))
                .also("contacts, friends, neighbors, relatives, address book, phone numbers, addresses, kontakter, venner")
                .entered(|window, cx| {
                    People::of(window, cx).update(cx, |this, cx| this.go_outside(Is::Person, window, cx));
                }),
            Part::of(contacts::ORGANIZATIONS, contacts::icon(Is::Organization))
                .also("companies, businesses, authorities, opening hours, customer number, bedrifter, åpningstider")
                .entered(|window, cx| {
                    People::of(window, cx).update(cx, |this, cx| this.go_outside(Is::Organization, window, cx));
                }),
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
            if let Some(organization) = thing.is("home", "organization") {
                return Some(Rc::new(move |_, cx| show_outside(organization, cx)));
            }
            if let Some(group) = thing.is("home", "group") {
                return Some(Rc::new(move |_, cx| {
                    go_to_and(PEOPLE.id, move |window, cx| show_group(group, window, cx), cx)
                }));
            }
            let person = thing.is("home", "person")?;
            Some(Rc::new(move |_, cx| show_person(person, cx)))
        });

/// Opens the page about somebody, wherever they live.
pub fn show_person(person: Uuid, cx: &mut App) {
    match HomePeople::name(person, cx) {
        Some(_) => show(person::thing(person, cx), cx),
        None => show_outside(person, cx),
    }
}

/// Opens the page about somebody who doesn't live here, or about an organization.
fn show_outside(id: Uuid, cx: &mut App) {
    let show = move |window: &mut Window, cx: &mut App| {
        People::of(window, cx).update(cx, |this, cx| this.show_outside(id, window, cx));
    };
    go_to_and(PEOPLE.id, show, cx);
}

fn show_group(group: Uuid, window: &mut Window, cx: &mut App) {
    People::of(window, cx).update(cx, |this, cx| this.go(Here::Group(group), cx));
}

/// What the hub says when this has to be fetched again.
pub const TOPICS: &[&str] = &["entities", "people", "accounts"];

/// The list beside the page, for [`hub_ui::side_width`].
const LIST: &str = "people-list";
const LIST_WIDTH: f32 = 220.;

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
    /// Those who don't live here, or the organizations.
    Outside,
    /// The homes of friends, all of them or one.
    Homes,
}

/// A row of the list.
#[derive(Clone, PartialEq)]
enum Row {
    To(Here),
    Outside(Is),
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
        let keys = ListKeys::new("People", cx);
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
        }
    }

    fn go(&mut self, here: Here, cx: &mut Context<Self>) {
        self.here = here;
        cx.notify();
    }

    fn go_outside(&mut self, is: Is, window: &mut Window, cx: &mut Context<Self>) {
        self.contacts.update(cx, |contacts, cx| contacts.turn_to(is, window, cx));
        self.go(Here::Outside, cx);
    }

    /// Goes to one of them.
    fn show_outside(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.contacts.update(cx, |contacts, cx| contacts.show(id, window, cx));
        self.go(Here::Outside, cx);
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
            Row::Outside(is) => self.go_outside(*is, window, cx),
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
            ListKey::Open(Row::Outside(_)) | ListKey::Unfold(Row::Outside(_)) => {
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
            Here::Outside => Row::Outside(self.contacts.read(cx).is()),
            here => Row::To(here),
        };
        let mut rows: Vec<(Row, SharedString)> = Vec::new();
        let mut item =
            |row: Row, id: ElementId, front: AnyElement, name: SharedString, count, cx: &mut Context<Self>| {
                rows.push((row.clone(), name.clone()));
                // Icons take as much room as faces, so that all names begin at the same place.
                let front = div().flex().justify_center().w(LEAST_FACE).child(front);
                let item = self.keys.item_with(id, front, name, count, row == here, cx).h(high(36.));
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
        let people = self.people.ready().into_iter().flatten();
        let people: Vec<_> = people.map(|one| (one.person.clone(), one.account.is_some())).collect();
        let people = people.into_iter().map(|(Person { id, name, .. }, has_account)| {
            let name = SharedString::from(name);
            let face = Avatar::new(name.clone()).of(id).size(LEAST_FACE).into_any_element();
            let about = (!has_account).then(|| NO_ACCOUNT.into());
            item(Row::To(Here::Person(id)), id.into(), face, name.clone(), about, cx)
                .on_mouse_down(MouseButton::Right, person_menu(id, name))
        });
        let people: Vec<_> = people.collect();
        let outside = [Is::Person, Is::Organization].map(|is| {
            let how_many = self.contacts.read(cx).all().iter().filter(|contact| contact.is == is).count();
            let how_many = (how_many > 0).then(|| how_many.to_string().into());
            let (front, name) = (icon(contacts::icon(is), cx), contacts::called(is));
            item(Row::Outside(is), name.into(), front, name.into(), how_many, cx)
        });
        let groups: Vec<Circle> = Circles::groups(cx).cloned().collect();
        let groups = groups.into_iter().map(|group| {
            let name = SharedString::from(group.name.clone().unwrap_or_default());
            let face = group_face(&group, LEAST_FACE, cx);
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
            let front = home_sign(&name, LEAST_FACE).into_any_element();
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
                    .children(outside)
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

    /// Opens the question whom somebody wants to add.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.asks, self.is_at_home, self.trouble, self.gets_account) = (true, false, None, true);
        for field in [&self.name, &self.born] {
            field.update(cx, |field, cx| field.set_value("", window, cx));
        }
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
                Whom::Outside(Is::Person),
                Picked::from("Someone else")
                    .icon(contacts::icon(Is::Person))
                    .note("Friends, relatives and others who don't live here")
                    .divided(),
            ),
            (
                Whom::Outside(Is::Organization),
                Picked::from("Organization")
                    .icon(contacts::icon(Is::Organization))
                    .note("A school, a doctor, a club or a company"),
            ),
            (
                Whom::Group,
                Picked::from("Group")
                    .icon(Icon::Named("group"))
                    .note("Some of you, with a chat and shared files")
                    .divided(),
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
                    Whom::Outside(is) => contacts::add(is, window, cx),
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
    Outside(Is),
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
            Here::Outside => self.contacts.clone().into_any_element(),
            Here::Person(id) => div().size_full().children(self.known.get(id).cloned()).into_any_element(),
            Here::Group(id) => div().size_full().children(self.groups.get(id).cloned()).into_any_element(),
        });
        with_list(self.list(window, cx), page, AfterClick::Goes, window, cx)
    }
}
