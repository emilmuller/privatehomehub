//! What the page and its dialogs have in common.

use std::{collections::HashSet, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Window, div, px};
use hub_app::{HomePeople, access_words};
use hub_client::protocol::homes::{ALBUMS, Access, CALENDARS, FILES, Feature, OtherHome, PEOPLE, Received};
use hub_ui::{ActiveStyle, Avatar, Icon, StyledText, switch};
use uuid::Uuid;

/// What to call something that homes can do with each other. What this app has never heard of brings its own name.
pub fn feature(feature: &Feature) -> String {
    let known = || known_area(&feature.name).map(|(_, name)| name.to_owned());
    feature.title.clone().or_else(known).unwrap_or_else(|| feature.name.clone())
}

/// The icon and the name of a part of the hub that homes share something of.
pub fn area(id: &str) -> (Icon, &'static str) {
    known_area(id).unwrap_or((UNKNOWN, "Unknown"))
}

/// For what only another version of the hub has.
const UNKNOWN: Icon = Icon::Named("puzzle");

fn known_area(id: &str) -> Option<(Icon, &'static str)> {
    Some(match id {
        PEOPLE => (Icon::People, "People"),
        "talk" => (Icon::Comment, "Comments"),
        "calls" => (Icon::Named("call"), "Calls"),
        "guests" => (Icon::Link, "Meeting links"),
        "calendar" | "calendars" => (Icon::Calendar, "Calendar"),
        "photos" => (Icon::Photos, "Photos"),
        "files" => (Icon::Folder, "Files"),
        "screens" => (Icon::Named("screen"), "Page"),
        "posts" => (Icon::Named("posts"), "Posts"),
        "chats" | "messages" => (Icon::Named("messages"), "Messages"),
        _ => return None,
    })
}

/// The areas in which a home can see things, or change them too.
pub const SHARED_ANY_WAY: [&str; 3] = [CALENDARS, ALBUMS, FILES];

/// What a home can do, for the middle of a line about something that it can use.
pub fn how(area: &str, access: Access) -> String {
    match SHARED_ANY_WAY.contains(&area) {
        true => format!(", {}", access_words(access).to_lowercase()),
        false => String::new(),
    }
}

/// What it is that another home shares, and what can be done with it here.
pub fn shared_with_us(home: &OtherHome, got: &Received) -> (Icon, String) {
    let (icon, name) = area(&got.area);
    if got.is_supported {
        return (icon, format!("{name}{}", how(&got.area, got.access)));
    }
    let theirs = home.only.there.iter().find(|one| one.name == got.area).map(feature);
    (icon, format!("{}, not supported by your hub", theirs.unwrap_or_else(|| name.to_owned())))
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
            let words = if on { "Visible" } else { "Hidden" };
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
