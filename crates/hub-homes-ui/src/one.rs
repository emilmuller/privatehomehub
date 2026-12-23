//! One home that is connected: how it is, who is there, and what it may see.

use std::{collections::HashSet, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Role as Aria, div, px};
use hub_app::{HomePeople, words::ago};
use hub_client::protocol::homes::{HomeState, Homes, OtherHome, PEOPLE};
use hub_ui::{ActiveStyle, Avatar, Button, Card, Icon, Kind, StyledText, Sure, smooth};
use uuid::Uuid;

use crate::{
    look::{COMPARE, area, heading, index_of, numbers, sign, who_is_found},
    page::HomesPage,
};

pub fn card(
    home: &OtherHome,
    all: &Homes,
    is_owner: bool,
    is_open: bool,
    cx: &mut Context<HomesPage>,
) -> impl IntoElement + use<> {
    let has_ended = matches!(home.state, HomeState::Ended { .. });
    let details = (is_open && !has_ended).then(|| details(home, all, is_owner, cx));
    Card::new()
        .flush()
        .child(head(home, is_owner, is_open, cx))
        .child(smooth(("details", index_of(home.id))).children(details))
}

fn state(home: &OtherHome) -> String {
    match home.state {
        HomeState::Here => "Here now".into(),
        HomeState::Away { since: Some(since) } => format!("Their hub was here last {}", ago(since)),
        HomeState::Away { since: None } => "Their hub does not answer at the moment".into(),
        HomeState::Ended { at } => format!("They ended the connection {}. Nothing goes there any more", ago(at)),
    }
}

fn head(home: &OtherHome, is_owner: bool, is_open: bool, cx: &mut Context<HomesPage>) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let (id, index) = (home.id, index_of(home.id));
    let has_ended = matches!(home.state, HomeState::Ended { .. });
    let faces = home.people.iter().take(5).map(|person| {
        let face = Avatar::new(person.name.clone()).of(person.id).size(px(30.));
        div().ml(px(-8.)).rounded_full().border_2().border_color(c.card).child(face)
    });
    let dot = match home.state {
        HomeState::Here => c.accent,
        _ => c.text_tertiary,
    };
    let words = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(1.))
        .child(div().text_subtitle(&style).truncate().child(home.name.clone()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .child(div().flex_none().size(px(7.)).rounded_full().bg(dot))
                .child(div().min_w_0().text_caption(&style).text_color(c.text_secondary).child(state(home))),
        );
    let remove = (has_ended && is_owner).then(|| {
        Button::new(("remove", index), "Remove").on_click(cx.listener(move |this, _, _, cx| {
            this.run(cx, |session| async move { session.end_home(id).await });
        }))
    });
    let arrow = if is_open { Icon::ChevronUp } else { Icon::ChevronDown };
    div()
        .id(("home", index))
        .flex()
        .items_center()
        .gap(px(14.))
        .p(px(16.))
        .child(sign(&home.name, px(42.)))
        .child(words)
        .child(div().flex().flex_none().pl(px(8.)).children(faces))
        .children(remove)
        .when(!has_ended, |this| {
            this.role(Aria::Button)
                .aria_label(home.name.clone())
                .cursor_pointer()
                .child(arrow.size(px(16.)).text_color(c.text_secondary))
                .on_click(cx.listener(move |this, _, _, cx| this.turn(id, cx)))
        })
}

fn details(home: &OtherHome, all: &Homes, is_owner: bool, cx: &mut Context<HomesPage>) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let part = || div().flex().flex_col().gap(px(10.)).p(px(18.)).border_t_1().border_color(c.divider);
    let id = home.id;

    let who = part().child(heading("Who lives there", "Those who want to be found by you.", cx)).child(
        if home.people.is_empty() {
            div().text_body(&style).text_color(c.text_secondary).child("Nobody so far. They decide that at their home.")
        } else {
            div().flex().flex_wrap().gap_x(px(22.)).gap_y(px(10.)).children(home.people.iter().map(|person| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(Avatar::new(person.name.clone()).of(person.id).size(px(30.)))
                    .child(person.name.clone())
            }))
        },
    );

    let found: HashSet<Uuid> =
        home.shares.iter().filter(|share| share.area == PEOPLE).filter_map(|share| share.item.parse().ok()).collect();
    let this = cx.weak_entity();
    let choose = move |person: Uuid, on: bool, _: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
        _ = this.update(cx, |this, cx| {
            this.run(cx, |session| async move { session.let_find(id, person, on).await });
        });
    };
    let words = format!("{} can see the name and the picture. Everybody decides that for themselves.", home.name);
    let finds = part()
        .child(heading("Who can be found from there", words, cx))
        .child(who_is_found(&all.decides_for, &found, true, Rc::new(choose), cx));

    let others: Vec<_> = home.shares.iter().filter(|share| share.area != PEOPLE).collect();
    let lines = others.iter().map(|share| {
        let (icon, kind) = area(&share.area);
        let by = share.by.and_then(|by| HomePeople::name(by, cx)).map(|name| format!(", shared by {name}"));
        let share_id = share.id;
        let take_back = share.is_mine.then(|| {
            Button::new(("share", index_of(share_id)), "Take back").kind(Kind::Subtle).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.run(cx, |session| async move { session.stop_sharing_with_home(id, share_id).await });
                },
            ))
        });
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
                    .child(div().text_caption(&style).text_color(c.text_secondary).child(format!(
                        "{kind}{}, {}",
                        by.unwrap_or_default(),
                        ago(share.since)
                    ))),
            )
            .children(take_back)
    });
    let lines: Vec<_> = lines.collect();
    let sees = part()
        .child(heading("What else they can see", "What somebody here has shared with them.", cx))
        .child(if lines.is_empty() {
            div().text_body(&style).text_color(c.text_secondary).child("Nothing yet.")
        } else {
            div().flex().flex_col().children(lines)
        });

    let name = home.name.clone();
    let end = Button::new(("end", index_of(id)), "End the connection").on_click(cx.listener(move |_, _, window, cx| {
        let this = cx.weak_entity();
        let title = format!("End the connection with {name}?");
        window.defer(cx, move |window, cx| {
            Sure::ask(
                title,
                "They cannot see, find or reach anything here from that moment on, and everything you share with them is taken back. To connect again, one of you sends a new invitation.",
                "End it",
                "Keep it",
                move |cx| {
                    _ = this.update(cx, |this, cx| {
                        this.run(cx, |session| async move { session.end_home(id).await });
                    });
                },
                window,
                cx,
            );
        });
    }));
    let last = part()
        .child(heading("Is it really them?", COMPARE, cx))
        .child(numbers(&home.name, &home.number, &all.number, cx))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .pt(px(6.))
                .child(
                    div().flex_1().text_caption(&style).text_color(c.text_secondary).child(format!("Connected {}", ago(home.since))),
                )
                .children(is_owner.then_some(end)),
        );
    div().flex().flex_col().child(who).child(finds).child(sees).child(last).into_any_element()
}
