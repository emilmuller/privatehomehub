//! One home that is connected: how it is, who lives there, and what it may see.

use std::{collections::HashSet, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Div, Role as Aria, SharedString, WeakEntity, Window, div, px};
use hub_app::{HomePeople, ToShare, access_words, hide_shared, words::ago};
use hub_client::protocol::homes::{
    ALBUMS, Access, CALENDARS, FILES, Feature, HomeState, Homes, OnlyOne, OtherHome, PEOPLE, Way,
};
use hub_ui::{
    ActiveStyle, Avatar, Button, Card, DetailRows, Details, Icon, Kind, Picked, StyledText, Sure, Toolbar, heading,
    home_sign, in_order, menu, pt,
};
use uuid::Uuid;

use crate::{
    look::{COMPARE, area, feature, index_of, numbers, who_is_found},
    page::{HomesPage, Wish},
};

fn state(home: &OtherHome) -> String {
    match home.state {
        _ if home.needs_update => "Can't connect. Your hub and theirs need compatible versions. Update both".into(),
        HomeState::Here => "Online".into(),
        HomeState::Away { since: Some(since) } => format!("Last seen {}", ago(since)),
        HomeState::Away { since: None } => "Offline".into(),
        HomeState::Ended { at } => format!("They disconnected {}. Nothing is shared any more", ago(at)),
    }
}

/// One line in the list of all of them. It leads to the page about it.
pub fn card(home: &OtherHome, is_owner: bool, cx: &mut Context<HomesPage>) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let (id, index) = (home.id, index_of(home.id));
    let faces = home.people.iter().take(5).map(|person| {
        let face = Avatar::new(person.name.clone()).of(person.id).size(px(30.));
        div().ml(px(-8.)).rounded_full().border_2().border_color(c.card).child(face)
    });
    let words = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(1.))
        .child(div().text_subtitle(&style).truncate().child(home.name.clone()))
        .child(how_it_is(home, cx));
    let row = div()
        .id(("home", index))
        .flex()
        .items_center()
        .gap(px(14.))
        .p(px(16.))
        .rounded(style.metrics.card_radius)
        .child(home_sign(&home.name, px(42.)))
        .child(words)
        .child(div().flex().flex_none().pl(px(8.)).children(faces));
    // There is nothing more to know about one that is gone.
    if has_ended(home) {
        return Card::new().flush().child(row.children(remove(home, is_owner, cx)));
    }
    let row = row
        .role(Aria::Button)
        .aria_label(home.name.clone())
        .hover(|this| this.bg(c.subtle_hover))
        .active(|this| this.bg(c.subtle_pressed))
        .child(Icon::ChevronRight.size(px(16.)).text_color(c.text_secondary))
        .on_click(cx.listener(move |this, _, _, cx| this.come_forward(Some(id), cx)));
    Card::new().flush().child(row)
}

fn has_ended(home: &OtherHome) -> bool {
    matches!(home.state, HomeState::Ended { .. })
}

/// Whether its hub is there, with a small lamp.
fn how_it_is(home: &OtherHome, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let lamp = if home.state == HomeState::Here { c.accent } else { c.text_tertiary };
    div()
        .flex()
        .items_center()
        .gap(px(7.))
        .child(div().flex_none().size(px(7.)).rounded_full().bg(lamp))
        .child(div().min_w_0().text_caption(&style).text_color(c.text_secondary).child(state(home)))
}

/// Takes one that is gone out of the list.
fn remove(home: &OtherHome, is_owner: bool, cx: &mut Context<HomesPage>) -> Option<Button> {
    let id = home.id;
    is_owner.then(|| {
        Button::new(("remove", index_of(id)), "Remove").on_click(cx.listener(move |this, _, _, cx| {
            this.run(cx, |session| async move { session.end_home(id).await });
        }))
    })
}

pub fn toolbar(home: &OtherHome, is_owner: bool, cx: &mut Context<HomesPage>) -> Toolbar {
    let toolbar = Toolbar::new(home.name.clone());
    if !is_owner || has_ended(home) {
        return toolbar;
    }
    let end = Picked::from("Disconnect").icon(Icon::Close);
    let (this, id, name) = (cx.weak_entity(), home.id, home.name.clone());
    let trigger = Button::icon_only("home-deeds", Icon::More, "More");
    toolbar.right(menu("home-deeds-menu", trigger, Anchor::TopRight, vec![end], move |_, window, cx| {
        ask_to_end(id, &name, this.clone(), window, cx);
    }))
}

fn ask_to_end(home: Uuid, name: &str, page: WeakEntity<HomesPage>, window: &mut Window, cx: &mut App) {
    let end = move |cx: &mut App| {
        _ = page.update(cx, |this, cx| {
            this.run(cx, |session| async move { session.end_home(home).await });
        });
    };
    let words = "They lose access to everything you've shared with them. To connect again, you'll need a new \
                 invitation.";
    Sure::ask(format!("Disconnect from {name}?"), words, "Disconnect", "Cancel", end, window, cx);
}

/// Everything about one of them.
pub fn page(home: &OtherHome, all: &Homes, is_owner: bool, cx: &mut Context<HomesPage>) -> Div {
    let style = cx.style();
    let head = div().flex().items_center().gap(px(20.)).child(home_sign(&home.name, px(72.))).child(
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(3.))
            .child(div().heading(&style, pt(28.)).truncate().child(home.name.clone()))
            .child(how_it_is(home, cx)),
    );
    let page = div().flex().flex_col().gap(px(18.));
    match has_ended(home) {
        true => page.child(head.children(remove(home, is_owner, cx))),
        false => page.child(head).children(parts(home, all, cx)),
    }
}

/// The areas in which a home can see things, or change them too.
const SHARED_ANY_WAY: [&str; 3] = [CALENDARS, ALBUMS, FILES];

/// What a home can do, for the middle of a sentence.
fn quietly(access: Access) -> String {
    access_words(access).to_lowercase()
}

/// Something that one home shares with another.
fn line(icon: Icon, name: String, words: String, is_hidden: bool, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let words = div().text_caption(&style).text_color(c.text_secondary).truncate().child(words);
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(px(44.))
        .child(div().flex().flex_none().w(px(30.)).justify_center().child(icon.size(px(20.))))
        .child(div().flex().flex_col().flex_1().min_w_0().child(div().truncate().child(name)).child(words))
        .when(is_hidden, |this| this.text_color(c.text_secondary))
}

/// What there is to know about it, each on a card of its own.
fn parts(home: &OtherHome, all: &Homes, cx: &mut Context<HomesPage>) -> Vec<Card> {
    let style = cx.style();
    let c = &style.colors;
    let quiet = |words: &'static str| div().text_body(&style).text_color(c.text_secondary).child(words);
    let part = |title, words: SharedString, content: Div| Card::new().child(heading(title, words, cx)).child(content);
    let id = home.id;

    let people = home.people.iter().map(|person| {
        let (id, name) = (person.id, SharedString::from(person.name.clone()));
        let write = cx.listener(move |_, _, _, cx| cx.emit(Wish::Write(id)));
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .py(px(5.))
            .child(Avatar::new(name.clone()).of(id).size(px(34.)))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(Button::new(("write", index_of(id)), "Message").icon(Icon::Comment).on_click(write))
    });
    let who = match home.people.is_empty() {
        true => quiet("No one is visible yet. They choose this in their own app."),
        false => div().flex().flex_col().children(people.collect::<Vec<_>>()),
    };
    let who = part("People", "People who chose to be visible to you.".into(), who);

    let found: HashSet<Uuid> =
        home.shares.iter().filter(|share| share.area == PEOPLE).filter_map(|share| share.item.parse().ok()).collect();
    let this = cx.weak_entity();
    let choose = move |person: Uuid, on: bool, _: &mut Window, cx: &mut App| {
        _ = this.update(cx, |this, cx| {
            this.run(cx, |session| async move { session.let_find(id, person, on).await });
        });
    };
    let finds = div().child(who_is_found(&all.decides_for, &found, true, Rc::new(choose), cx));
    let words = format!("{} can see the name and picture. Everyone chooses this for themselves.", home.name);
    let finds = part("Who they can find", words.into(), finds);

    let others = home.shares.iter().filter(|share| share.area != PEOPLE);
    let lines = others.map(|share| {
        let (icon, kind) = area(&share.area);
        let by = share.by.and_then(|by| HomePeople::name(by, cx)).map(|name| format!(", shared by {name}"));
        // What can be shared in more than one way says how.
        let is_general = SHARED_ANY_WAY.contains(&share.area.as_str());
        let how = if is_general { format!(", {}", quietly(share.access)) } else { String::new() };
        let words = format!("{kind}{how}{}, {}", by.unwrap_or_default(), ago(share.since));
        let share_id = share.id;
        let change = share.is_mine.then(|| {
            if is_general {
                let thing = ToShare::new(share.area.clone(), &share.item, share.label.clone());
                return Button::new(("share", index_of(share_id)), "Change")
                    .kind(Kind::Subtle)
                    .on_click(move |_, window, cx| hub_app::share(thing.clone(), window, cx));
            }
            Button::new(("share", index_of(share_id)), "Stop sharing").kind(Kind::Subtle).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.run(cx, |session| async move { session.stop_sharing_with_home(id, share_id).await });
                },
            ))
        });
        (share_id, line(icon, share.label.clone(), words, false, cx).children(change))
    });
    let lines: Vec<_> = lines.collect();
    let sees = match lines.is_empty() {
        true => quiet("Nothing shared yet."),
        false => div().child(in_order("shares", px(0.), lines)),
    };
    let sees = part("Shared with them", "Shared by people in your home.".into(), sees);

    let received = home.received.iter().map(|got| {
        let (icon, kind) = area(&got.area);
        let known = home.only.there.iter().find(|one| one.name == got.area).map(feature);
        let kind = match got.is_supported {
            true => kind.to_owned(),
            false => format!("{}, not supported by your hub", known.unwrap_or_else(|| kind.to_owned())),
        };
        let by = home.people.iter().find(|person| Some(person.id) == got.by);
        let by = by.map(|by| format!(", shared by {}", by.name)).unwrap_or_default();
        let words = format!("{kind}, {}{by}, {}", quietly(got.access), ago(got.since));
        let (id, hidden, name) = (got.id, got.is_hidden, SharedString::from(got.name.clone()));
        let show = Button::new(("received", index_of(id)), if hidden { "Show" } else { "Hide" }).kind(Kind::Subtle);
        let show = show.on_click(cx.listener(move |this, _, _, cx| match hidden {
            true => this.run(cx, |session| async move { session.hide_received(id, false).await }),
            false => hide_shared(vec![id], format!("“{name}”"), cx),
        }));
        (id, line(icon, got.name.clone(), words, hidden, cx).child(show))
    });
    let received: Vec<_> = received.collect();
    let received = match received.is_empty() {
        true => quiet("Nothing shared yet."),
        false => div().child(in_order("received", px(0.), received)),
    };
    let received = part("Shared with you", "Visible to everyone at home.".into(), received);

    let since = div().pt(px(6.)).text_caption(&style).text_color(c.text_secondary);
    let since = since.child(format!("Connected {}", ago(home.since)));
    let numbers = div().child(numbers(&home.name, &home.number, &all.number, cx)).child(since);
    let connection = Card::new()
        .flush()
        .child(
            div()
                .flex()
                .flex_col()
                .p(px(18.))
                .gap(px(12.))
                .child(heading("Verify connection", COMPARE, cx))
                .child(numbers),
        )
        .child(Details::new(("connection", index_of(id)), connection(home)));
    let mut parts = vec![who, received, sees, finds];
    parts.extend(differences(home, cx));
    parts.push(connection);
    parts
}

/// What only one of the two hubs can do. Usually that is nothing, and then nobody has to think about it.
fn differences(home: &OtherHome, cx: &App) -> Option<Card> {
    let style = cx.style();
    let c = &style.colors;
    let OnlyOne { here, there } = &home.only;
    if here.is_empty() && there.is_empty() {
        return None;
    }
    let list = |title: &'static str, all: &[Feature]| {
        let lines = all.iter().map(|one| {
            let about = one.about.iter().map(|about| {
                let about = about.split_whitespace().collect::<Vec<_>>().join(" ");
                div().text_caption(&style).text_color(c.text_secondary).line_clamp(3).child(about)
            });
            div().py(px(4.)).child(div().text_body(&style).child(feature(one))).children(about.collect::<Vec<_>>())
        });
        let lines: Vec<_> = lines.collect();
        let title = div().text_caption(&style).text_color(c.text_secondary).child(title);
        (!lines.is_empty()).then(|| div().flex().flex_col().child(title).children(lines))
    };
    let content = div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .children(list("Only on their hub", there))
        .children(list("Only on your hub", here));
    let words = "Your hub and theirs have different versions. You can use everything together that both support.";
    Some(Card::new().child(heading("Different features", words, cx)).child(content))
}

/// How what is sent gets there, and who could read it on the way.
fn connection(home: &OtherHome) -> DetailRows {
    let way = match &home.way {
        Some(Way::Direct) => vec!["Direct, from your hub to theirs".to_owned()],
        Some(Way::Relay { host }) => vec![
            format!("Through the relay server {host}, because there's no direct connection right now"),
            "The relay server can't read anything".to_owned(),
        ],
        None => vec!["Offline. The hub reconnects automatically".to_owned()],
    };
    let runs = home.software.iter().map(|software| format!("{} {}", software.name, software.version));
    let from = home.software.iter().filter_map(|software| software.source.clone());
    DetailRows::new()
        .lines("Connection", way)
        .lines("Their hub", runs.chain(from).collect::<Vec<_>>())
        .lines(
            "Encryption",
            [
                "TLS 1.3, X25519 with ML-KEM-768. Both hubs prove who they are with an ML-DSA-65 key",
                "Messages and calls are also end-to-end encrypted between devices",
            ],
        )
        .lines("Location", ["Removed from photos and videos before they're sent"])
        .lines("History", ["Settings › Activity shows what was sent and when"])
}
