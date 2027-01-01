//! Everybody the hub knows on one page: those at home with what is on, those in connected homes, other people, and
//! organizations. Each of them is there once.

use std::collections::HashSet;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, ElementId, MouseButton, SharedString, Window, div, px};
use hub_app::{Account, Loaded, OtherHomes, picture_of_contact, seen_sign, words::capital};
use hub_client::protocol::{
    Circle, PersonSummary,
    contacts::{Contact, Is, PictureFrom},
    homes::{HomeState, OtherHome, PersonElsewhere},
};
use hub_messages_ui::can_write_to;
use hub_ui::{
    ActiveStyle, Avatar, Button, Card, Icon, PAGE_EDGE, Scrolls, StyledText, Tile, Toolbar, apart, heading, high,
    list_room, motion::Appears, page_width, screen, smooth,
};
use hub_views::people::NO_ACCOUNT;
use jiff::ZonedDateTime;
use uuid::Uuid;

use super::{Here, LIST, LIST_WIDTH, People, contacts, groups, person_menu, write_button, year};

/// A birthday is worth a word from this many days before.
const SOON: i32 = 30;
/// Narrower than this, a card has no room for what is on.
const CARD: f32 = 330.;
/// The same for somebody of whom there is only a name and a line.
const SMALL_CARD: f32 = 250.;
/// There can be hundreds of other people. This many rows of them are enough here.
const ROWS: usize = 2;
const GAP: gpui_kit::Pixels = px(22.);

impl People {
    /// The whole page. Scrolling only draws the toolbar and moves the rest.
    pub(super) fn everybody(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let room = f32::from(page_width(window, cx)) - list_room(LIST, LIST_WIDTH, window, cx);
        let columns = |least: f32, most: f32| ((room - 48.) / least).floor().clamp(1., most) as u16;
        let columns = (columns(CARD, 4.), columns(SMALL_CARD, 5.));
        let page = apart("everybody", columns, window, cx, |this, columns, window, cx| {
            let body = apart("cards", *columns, window, cx, Self::cards);
            let body = div().id("people").size_full().scrolls().px(PAGE_EDGE).pt(px(20.)).pb(px(28.)).child(body);
            let add = this.somebody_else(cx).into_any_element();
            screen(Toolbar::new("Everyone").inner().right(add), body, cx).into_any_element()
        });
        page.into_any_element()
    }

    /// Everybody in so many columns, and in how many those of whom little is known.
    fn cards(&mut self, &(columns, small): &(u16, u16), _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match &self.people {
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
                let birthdays = birthdays.map(|birthdays| year::draw(birthdays, today, open, cx));
                let this = cx.weak_entity();
                let open_group = move |group: &Circle, _: &mut Window, cx: &mut App| {
                    let id = group.id;
                    let _ = this.update(cx, |this, cx| this.go(Here::Group(id), cx));
                };
                let deleted = self.deleted_groups.ready().map(Vec::as_slice).unwrap_or_default();
                let groups = groups::draw(columns, deleted, open_group, cx);

                let homes = OtherHomes::all(cx).to_vec();
                let homes = homes.iter().filter(|home| !matches!(home.state, HomeState::Ended { .. }));
                let homes = homes.filter(|home| !home.people.is_empty()).map(|home| self.home(home, small, cx));
                let homes: Vec<_> = homes.collect();
                let [others, organizations] = [Is::Person, Is::Organization].map(|is| self.outside(is, small, cx));
                let below = homes.into_iter().chain(others).chain(organizations).collect::<Vec<_>>();
                div()
                    .flex()
                    .flex_col()
                    .gap(GAP)
                    .w_full()
                    .max_w(px(1400.))
                    .mx_auto()
                    .child(smooth("cards").child(div().grid().grid_cols(columns).gap(px(12.)).children(cards)))
                    .child(
                        smooth("below")
                            .in_gap(GAP)
                            .children((!below.is_empty()).then(|| div().flex().flex_col().gap(GAP).children(below))),
                    )
                    .child(smooth("groups").in_gap(GAP).child(groups))
                    .child(smooth("birthdays").in_gap(GAP).children(birthdays))
                    .into_any_element()
            }
            waiting => waiting.show(cx, |_| div().into_any_element()),
        }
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
        let beside = match person.account {
            Some(_) => can_write_to(id, cx).then(|| write_button(id, &name).into_any_element()),
            None => Some(no_account(cx)),
        };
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
                        .children(beside.map(|beside| div().flex_none().px(px(6.)).child(beside))),
                )
                .child(self.next.read(cx).of(id, cx)),
        )
    }

    /// Everybody in a connected home who can be seen from here, also those without an account there.
    fn home(&self, home: &OtherHome, columns: u16, cx: &mut Context<Self>) -> AnyElement {
        let id = home.id;
        let people = home.people.iter().map(|person| {
            let PersonElsewhere { id: person_id, name, account, .. } = person.clone();
            let known = self.contacts.read(cx).all().iter().find(|contact| is_same(contact.id, person_id, cx));
            let known = known.map(|contact| contact.id);
            // What this home knows about them, or else where they live.
            let open = cx.listener(move |this, _: &ClickEvent, window, cx| match known {
                Some(contact) => this.show_outside(contact, window, cx),
                None => this.homes.update(cx, |homes, cx| homes.come_forward(Some(id), cx)),
            });
            let can_write = can_write_to(person_id, cx);
            let words = if account.is_none() { NO_ACCOUNT } else { "" };
            let write = can_write.then(|| write_button(person_id, &name).into_any_element());
            let face = Avatar::new(name.clone()).of(person_id);
            small_card(person_id, face, name.into(), words.into(), write, open, cx)
        });
        let people: Vec<_> = people.collect();
        part(home.name.clone(), None::<Button>, columns, people, cx)
    }

    /// The first of those outside the home, and a way to all of them.
    fn outside(&self, is: Is, columns: u16, cx: &mut Context<Self>) -> Option<AnyElement> {
        let contacts = self.contacts.read(cx);
        let listed: HashSet<Uuid> =
            OtherHomes::all(cx).iter().flat_map(|home| &home.people).map(|person| person.id).collect();
        // Whoever stands under the name of their home is there already.
        let is_listed = |contact: &Contact| matches!(same(contact.id, cx), Some(person) if listed.contains(&person));
        let all = contacts.all().iter().filter(|contact| contact.is == is && !is_listed(contact));
        let all: Vec<Contact> = all.cloned().collect();
        let most = ROWS * usize::from(columns);
        let shown = all.iter().take(most).map(|contact| {
            let id = contact.id;
            let open = cx.listener(move |this, _: &ClickEvent, window, cx| this.show_outside(id, window, cx));
            let words = self.contacts.read(cx).words(contact).into();
            let sign = seen_sign(("everyone-seen", id.as_u64_pair().1), contact.audience, cx).into_any_element();
            small_card(id, contacts::picture(contact, 36.), contact.name.clone().into(), words, Some(sign), open, cx)
        });
        let shown: Vec<_> = shown.collect();
        let rest = (all.len() > most).then(|| {
            let open = cx.listener(move |this, _: &ClickEvent, window, cx| this.go_outside(is, window, cx));
            Button::new(("all", is as usize), format!("Show all {}", all.len())).on_click(open)
        });
        (!shown.is_empty()).then(|| part(contacts::called(is), rest, columns, shown, cx))
    }
}

/// The person in a connected home who is the same as this contact.
fn same(contact: Uuid, cx: &App) -> Option<Uuid> {
    match picture_of_contact(contact, cx)?.from {
        PictureFrom::Elsewhere { person } => Some(person),
        _ => None,
    }
}

fn is_same(contact: Uuid, person: Uuid, cx: &App) -> bool {
    same(contact, cx) == Some(person)
}

/// Says that somebody doesn't use the hub.
fn no_account(cx: &App) -> AnyElement {
    let style = cx.style();
    div().px(px(6.)).text_caption(&style).text_color(style.colors.text_tertiary).child(NO_ACCOUNT).into_any_element()
}

/// Some of them under a heading.
fn part(
    name: impl Into<SharedString>,
    button: Option<impl IntoElement>,
    columns: u16,
    cards: Vec<AnyElement>,
    cx: &App,
) -> AnyElement {
    let head = div().flex().items_end().gap(px(16.)).child(heading(name, "", cx).flex_1().min_w_0()).children(button);
    let cards = div().grid().grid_cols(columns).gap(px(12.)).children(cards);
    div().flex().flex_col().gap(px(10.)).child(head).child(cards).into_any_element()
}

/// Somebody of whom there is only a name and a line. `beside` stands at the other end.
fn small_card(
    id: Uuid,
    face: Avatar,
    name: SharedString,
    words: SharedString,
    beside: Option<AnyElement>,
    open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let line = div().text_caption(&style).text_color(style.colors.text_secondary).truncate();
    let line = (!words.is_empty()).then(|| line.child(words));
    let names = div().flex_1().min_w_0().child(div().text_strong(&style).truncate().child(name.clone())).children(line);
    let row = div().h(high(38.)).flex().items_center().gap(px(12.)).child(face.size(px(36.))).child(names);
    let tile = div().flex_1().min_w_0().child(Tile::new("open", name, open).child(row));
    let beside = beside.map(|beside| div().flex_none().pr(px(6.)).child(beside));
    let content = div().id(ElementId::Uuid(id)).p(px(4.)).flex().items_center().child(tile).children(beside);
    div().min_w_0().child(Card::new().flush().child(content)).into_any_element()
}
