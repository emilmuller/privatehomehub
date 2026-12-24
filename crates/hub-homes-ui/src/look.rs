//! What the page and its dialogs have in common.

use std::{collections::HashSet, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, Pixels, SharedString, Window, div, px};
use hub_app::HomePeople;
use hub_client::protocol::homes::PEOPLE;
use hub_ui::{ActiveStyle, Avatar, Icon, StyledText, colors_of, switch};
use uuid::Uuid;

/// A home as a small sign with a house on it, in a colour of its own.
pub fn sign(name: &str, size: Pixels) -> impl IntoElement + use<> {
    let (light, deep) = colors_of(name);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(size * 0.3)
        .bg(gpui_kit::linear_gradient(
            150.,
            gpui_kit::linear_color_stop(light, 0.),
            gpui_kit::linear_color_stop(deep, 1.),
        ))
        .text_color(gpui_kit::white())
        .child(Icon::Home.size(size * 0.5).plain())
}

/// The icon and the name of a part of the hub that homes share something of.
pub fn area(id: &str) -> (Icon, &'static str) {
    match id {
        PEOPLE => (Icon::People, "People"),
        "calendar" | "calendars" => (Icon::Calendar, "Calendar"),
        "photos" => (Icon::Photos, "Photos"),
        "files" => (Icon::Folder, "Files"),
        "posts" => (Icon::Named("posts"), "Posts"),
        "chats" | "messages" => (Icon::Named("messages"), "Messages"),
        _ => (Icon::Link, "Shared"),
    }
}

/// A heading with quiet words under it that explain it.
pub fn heading(title: &'static str, words: impl Into<SharedString>, cx: &App) -> Div {
    let style = cx.style();
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(div().text_strong(&style).child(title))
        .child(div().text_caption(&style).text_color(style.colors.text_secondary).child(words.into()))
}

type Choose = Rc<dyn Fn(Uuid, bool, &mut Window, &mut App)>;

/// Who can be found from another home: a line for everybody. What `decides_for` leaves out can only be looked at,
/// because grown-ups decide that for themselves.
pub fn who_is_found(
    decides_for: &[Uuid],
    found: &HashSet<Uuid>,
    with_others: bool,
    choose: Choose,
    cx: &App,
) -> impl IntoElement + use<> {
    let style = cx.style();
    let mut people: Vec<_> = HomePeople::all(cx).iter().collect();
    people.sort_by_key(|person| !decides_for.contains(&person.id));
    let lines = people.into_iter().filter_map(|person| {
        let (id, on, mine) = (person.id, found.contains(&person.id), decides_for.contains(&person.id));
        if !mine && !with_others {
            return None;
        }
        let control: AnyElement = if mine {
            let choose = choose.clone();
            let label = if on { "Visible" } else { "Hidden" };
            let switch =
                switch(("found", index_of(id)), label, on, cx, move |on, window, cx| choose(id, on, window, cx));
            // One below the other, whatever they say.
            div().w(px(144.)).child(switch).into_any_element()
        } else {
            let words = if on { "Visible" } else { "Chose to be hidden" };
            div().text_caption(&style).text_color(style.colors.text_secondary).child(words).into_any_element()
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .min_h(px(44.))
                .child(Avatar::new(person.name.clone()).of(id).size(px(30.)))
                .child(div().flex_1().min_w_0().truncate().child(person.name.clone()))
                .child(control),
        )
    });
    div().flex().flex_col().children(lines.collect::<Vec<_>>())
}

/// Ids of elements are numbers or words.
pub fn index_of(id: Uuid) -> u64 {
    id.as_u64_pair().1
}

/// The numbers of both homes, for people who want to be certain that nobody sits in between.
pub fn numbers(their_name: &str, theirs: &str, ours: &str, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let number = |label: String, number: &str| {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(210.))
            .gap(px(2.))
            .px(px(14.))
            .py(px(10.))
            .child(div().text_caption(&style).text_color(style.colors.text_secondary).child(label))
            .child(div().font_family(style.mono_font.clone()).text_body(&style).child(number.to_owned()))
    };
    div()
        .flex()
        .flex_wrap()
        .rounded(style.metrics.control_radius + px(2.))
        .bg(style.colors.subtle_hover)
        .child(number(their_name.to_owned(), theirs))
        .child(number("Your home".into(), ours))
}

pub const COMPARE: &str =
    "Compare these numbers with your friends on a call. If both apps show the same ones, the connection is secure.";
