//! How whoever is signed in leaves on this computer: they lock it, let somebody else use the app, or sign out.

use std::rc::Rc;

use gpui_kit::{App, Window};
use hub_app::Account;
use hub_pages_ui::{Leaves, Offers};
use hub_ui::{Icon, Picked};

use crate::{
    desk,
    remember::{self, Person},
    share,
};

/// For the menu of the account. It has everybody who uses this computer now.
pub fn all() -> Leaves {
    let known = remember::people();
    Rc::new(move |cx| offers(&known, cx))
}

fn offers(known: &[Person], cx: &App) -> Offers {
    let Account { session, me } = cx.global::<Account>();
    let others: Vec<Person> = known.iter().filter(|person| !person.is(session.hub(), &me.username)).cloned().collect();
    let mut offers = Offers::new();
    if locks(known, cx) {
        offers.push((Picked::from("Lock").icon(Icon::Lock), Rc::new(|_, cx| desk::lock(cx))));
    }
    let is_only = others.is_empty();
    for (index, person) in others.into_iter().enumerate() {
        let elsewhere = person.hub.key != session.hub().key();
        let option = Picked::from(person.name.clone()).person(person.id);
        let option = if elsewhere { option.note(person.hub.name.clone()) } else { option };
        let option = if index == 0 { option.divided() } else { option };
        offers.push((option, Rc::new(move |_, cx| desk::switch_user(Some(person.clone()), cx))));
    }
    let somebody = Picked::from("Switch user").icon(Icon::PersonAdd);
    let somebody = if is_only { somebody.divided() } else { somebody };
    offers.push((somebody, Rc::new(move |window, cx| to_somebody(is_only, window, cx))));
    offers.push((Picked::from("Sign out").icon(Icon::SignOut).divided(), Rc::new(|_, cx| desk::sign_out(cx))));
    offers
}

/// Only for those who get back in quickly.
fn locks(known: &[Person], cx: &App) -> bool {
    let Account { session, me } = cx.global::<Account>();
    known.iter().any(|person| person.is(session.hub(), &me.username) && person.way_in.locks())
}

pub fn can_lock(cx: &App) -> bool {
    locks(&remember::people(), cx)
}

pub fn switch_user(window: &mut Window, cx: &mut App) {
    let Account { session, me } = cx.global::<Account>();
    let is_only = remember::people().iter().all(|person| person.is(session.hub(), &me.username));
    to_somebody(is_only, window, cx);
}

/// The first time, it asks what should happen to the things of whoever is here.
fn to_somebody(is_first: bool, window: &mut Window, cx: &mut App) {
    if is_first { share::ask(|cx| desk::switch_user(None, cx), window, cx) } else { desk::switch_user(None, cx) }
}
