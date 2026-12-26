//! What the page and its dialogs have in common.

use std::{collections::HashSet, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Window, div};
use hub_app::HomePeople;
use hub_client::protocol::homes::{OtherHome, Received};
use hub_ui::{ActiveStyle, Avatar, FORM_PICTURE, FormGroup, Icon, StyledText, form_item, form_row, on_off};
use hub_views::homes::{self, feature, how};
use uuid::Uuid;

/// The icon and the name of a part of the hub that homes share something of.
pub fn area(id: &str) -> (Icon, &'static str) {
    homes::area(id).map_or((Icon::Named("puzzle"), "Unknown"), |(icon, name)| (Icon::Named(icon), name))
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
) -> FormGroup {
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
            let name = format!("Visible: {}", person.name);
            on_off(("found", index_of(id)), name, on, cx, move |on, window, cx| choose(id, on, window, cx))
                .into_any_element()
        } else {
            let words = if on { "Visible" } else { "Hidden" };
            div().text_caption(&style).text_color(style.colors.text_secondary).child(words).into_any_element()
        };
        let face = Avatar::new(person.name.clone()).of(id).size(FORM_PICTURE);
        Some(form_item(face, person.name.clone(), "", cx).child(control))
    });
    FormGroup::new().children(lines.collect::<Vec<_>>())
}

/// Ids of elements are numbers or words.
pub fn index_of(id: Uuid) -> u64 {
    id.as_u64_pair().1
}

/// The numbers of both homes, for people who want to be certain that nobody sits in between.
pub fn numbers(their_name: &str, theirs: &str, ours: &str, cx: &App) -> FormGroup {
    let style = cx.style();
    let number = |label: &str, number: &str| {
        let number = div().font_family(style.mono_font.clone()).text_right().child(number.to_owned());
        form_row(label.to_owned(), number.text_color(style.colors.text_secondary), cx)
    };
    FormGroup::new().child(number(their_name, theirs)).child(number("Your home", ours))
}

pub const COMPARE: &str =
    "Compare these numbers with your friends on a call. If both apps show the same ones, the connection is secure.";
