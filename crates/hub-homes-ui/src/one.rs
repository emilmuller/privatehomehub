//! One home that is connected: how it is, who lives there, and what it may see.

use std::{collections::HashSet, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Div, Role as Aria, SharedString, WeakEntity, Window, div, px};
use hub_app::{HomePeople, words::ago};
use hub_client::protocol::homes::{HomeState, Homes, OtherHome, PEOPLE};
use hub_ui::{ActiveStyle, Avatar, Button, Card, Icon, Kind, Picked, StyledText, Sure, Toolbar, menu};
use uuid::Uuid;

use crate::{
    look::{COMPARE, area, heading, index_of, numbers, sign, who_is_found},
    page::{HomesPage, Wish},
};

fn state(home: &OtherHome) -> String {
    match home.state {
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
        .child(sign(&home.name, px(42.)))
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
    let head = div().flex().items_center().gap(px(20.)).child(sign(&home.name, px(72.))).child(
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(3.))
            .child(div().heading(&style, px(28.)).truncate().child(home.name.clone()))
            .child(how_it_is(home, cx)),
    );
    let page = div().flex().flex_col().gap(px(18.));
    match has_ended(home) {
        true => page.child(head.children(remove(home, is_owner, cx))),
        false => page.child(head).children(parts(home, all, cx)),
    }
}

/// What there is to know about it, each on a card of its own.
fn parts(home: &OtherHome, all: &Homes, cx: &mut Context<HomesPage>) -> [Card; 4] {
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
        let words = format!("{kind}{}, {}", by.unwrap_or_default(), ago(share.since));
        let share_id = share.id;
        let take_back = share.is_mine.then(|| {
            Button::new(("share", index_of(share_id)), "Stop sharing").kind(Kind::Subtle).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.run(cx, |session| async move { session.stop_sharing_with_home(id, share_id).await });
                },
            ))
        });
        let words = div().text_caption(&style).text_color(c.text_secondary).child(words);
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .min_h(px(44.))
            .child(div().flex().flex_none().w(px(30.)).justify_center().child(icon.size(px(20.))))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(share.label.clone()))
                    .child(words),
            )
            .children(take_back)
    });
    let lines: Vec<_> = lines.collect();
    let sees = match lines.is_empty() {
        true => quiet("Nothing shared yet."),
        false => div().flex().flex_col().children(lines),
    };
    let sees = part("Shared with them", "Shared by people in your home.".into(), sees);

    let since = div().pt(px(6.)).text_caption(&style).text_color(c.text_secondary);
    let since = since.child(format!("Connected since {}", ago(home.since)));
    let numbers = div().child(numbers(&home.name, &home.number, &all.number, cx)).child(since);
    [who, finds, sees, part("Verify connection", COMPARE.into(), numbers)]
}
