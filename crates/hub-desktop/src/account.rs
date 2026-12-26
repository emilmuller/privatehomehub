//! What somebody can do with their account from everywhere: change their picture, let somebody else use the app, or sign
//! out.

use gpui_kit::component::Selectable;
use gpui_kit::{Anchor, App, IntoElement, Window};
use hub_app::Account;
use hub_files_ui::choose_picture;
use hub_ui::{Icon, Menu, Picked, menu};

use crate::{desk, remember::Person, share};

/// The menu that opens next to `trigger`. `known` is everybody who uses this computer. `leave` runs before anything else
/// does, for a window that is only there for a moment.
pub fn account_menu(
    known: &[Person],
    trigger: impl Selectable + IntoElement + 'static,
    anchor: Anchor,
    leave: fn(&mut Window, &mut App),
    cx: &App,
) -> Menu {
    let Account { session, me } = cx.global::<Account>().clone();
    let others: Vec<Person> = known.iter().filter(|person| !person.is(session.hub(), &me.username)).cloned().collect();
    let mut options = vec![Picked::from("Change picture").icon(Icon::Smile)];
    for (index, person) in others.iter().enumerate() {
        let elsewhere = person.hub.key != session.hub().key();
        let option = Picked::from(person.name.clone()).person(person.id);
        let option = if elsewhere { option.note(person.hub.name.clone()) } else { option };
        options.push(if index == 0 { option.divided() } else { option });
    }
    let somebody = Picked::from("Switch user").icon(Icon::PersonAdd);
    options.push(if others.is_empty() { somebody.divided() } else { somebody });
    options.push(Picked::from("Sign out").icon(Icon::SignOut).divided());
    let myself = me.person;
    menu("account-menu", trigger, anchor, options, move |index, window, cx| {
        leave(window, cx);
        let Some(index) = index.checked_sub(1) else { return choose_picture(myself.clone(), None, window, cx) };
        if let Some(person) = others.get(index) {
            desk::switch_user(Some(person.clone()), cx);
        } else if index > others.len() {
            desk::sign_out(cx);
        } else if others.is_empty() {
            to_somebody_new(window, cx);
        } else {
            desk::switch_user(None, cx);
        }
    })
}

/// The first time, it asks what should happen to the things of whoever is here.
fn to_somebody_new(window: &mut Window, cx: &mut App) {
    share::ask(|cx| desk::switch_user(None, cx), window, cx);
}
