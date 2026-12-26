//! What somebody can do with their account from everywhere: change their picture, let somebody else use the app, or sign
//! out.

use gpui_kit::component::Selectable;
use gpui_kit::{Anchor, App, IntoElement, Window};
use hub_app::Account;
use hub_files_ui::choose_picture;
use hub_ui::{Icon, Menu, Picked, menu};

use crate::{desk, remember::Person, share};

/// What a line of the menu is for.
enum Does {
    Picture,
    Lock,
    /// To one of those who use this computer, or to somebody else.
    Switch(Option<Box<Person>>),
    /// The same for the first time.
    Ask,
    SignOut,
}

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
    // Only for those who get back in quickly.
    let locks = known.iter().any(|person| person.is(session.hub(), &me.username) && person.way_in.locks());
    let mut options = vec![(Picked::from("Change picture").icon(Icon::Smile), Does::Picture)];
    if locks {
        options.push((Picked::from("Lock").icon(Icon::Lock), Does::Lock));
    }
    for (index, person) in others.iter().enumerate() {
        let elsewhere = person.hub.key != session.hub().key();
        let option = Picked::from(person.name.clone()).person(person.id);
        let option = if elsewhere { option.note(person.hub.name.clone()) } else { option };
        let does = Does::Switch(Some(Box::new(person.clone())));
        options.push((if index == 0 { option.divided() } else { option }, does));
    }
    let somebody = Picked::from("Switch user").icon(Icon::PersonAdd);
    options.push(match others.is_empty() {
        true => (somebody.divided(), Does::Ask),
        false => (somebody, Does::Switch(None)),
    });
    options.push((Picked::from("Sign out").icon(Icon::SignOut).divided(), Does::SignOut));
    let (options, all): (Vec<_>, Vec<_>) = options.into_iter().unzip();
    let myself = me.person;
    menu("account-menu", trigger, anchor, options, move |index, window, cx| {
        leave(window, cx);
        match &all[index] {
            Does::Picture => choose_picture(myself.clone(), None, window, cx),
            Does::Lock => desk::lock(cx),
            Does::Switch(person) => desk::switch_user(person.as_deref().cloned(), cx),
            Does::Ask => to_somebody_new(window, cx),
            Does::SignOut => desk::sign_out(cx),
        }
    })
}

/// The first time, it asks what should happen to the things of whoever is here.
fn to_somebody_new(window: &mut Window, cx: &mut App) {
    share::ask(|cx| desk::switch_user(None, cx), window, cx);
}
