//! Somebody moves in or out. They stay the same person, with everything that is saved about them.

use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, Window};
use hub_app::{Account, did_not_work, go_to_and, gone_and, online};
use hub_client::protocol::contacts::Contact;
use hub_ui::{FormGroup, FormOption, Icon, Sure};
use hub_views::chat::first_name;
use uuid::Uuid;

use super::{Here, PEOPLE, People, show_outside};

/// The way to it on the page of somebody who doesn't live here.
pub fn in_row(contact: &Contact, cx: &App) -> FormGroup {
    let them = contact.clone();
    let ask = move |_: &ClickEvent, window: &mut Window, cx: &mut App| ask_to_move_in(&them, window, cx);
    let row = FormOption::new("move-in", "Add to your home").icon(Icon::Home, cx).on_click(ask);
    FormGroup::new().child(row.text("For someone who lives with you. After that, you can create an account for them."))
}

fn ask_to_move_in(contact: &Contact, window: &mut Window, cx: &mut App) {
    let name = first_name(&contact.name).to_owned();
    let words = format!(
        "Everyone at home will see {name}, with what you've saved, such as phone numbers and the birthday. Events and \
         photos with {name} stay as they are."
    );
    let before = contact.clone();
    let move_in = move |cx: &mut App| {
        let (session, before) = (Account::session(cx), before.clone());
        let id = before.id;
        let moved = online(cx, async move { session.set_at_home(id, true).await });
        cx.spawn(async move |cx| {
            let moved = moved.await;
            cx.update(|cx| match moved {
                Ok(()) => {
                    show_at_home(id, cx);
                    let words = format!("{} added to your home", before.name);
                    let back = async move |session: hub_client::Session| {
                        session.set_at_home(id, false).await?;
                        // Only those see them again who did before.
                        session.save_contact(&before).await
                    };
                    gone_and(words, back, move |cx| show_outside(id, cx), cx);
                }
                Err(error) => did_not_work(&format!("Couldn't add {}.", before.name), &error, cx),
            });
        })
        .detach();
    };
    Sure::ask(format!("Add {name} to your home?"), words, "Add", "Cancel", move_in, window, cx);
}

fn show_at_home(person: Uuid, cx: &mut App) {
    let show = move |window: &mut Window, cx: &mut App| {
        People::of(window, cx).update(cx, |this, cx| this.go(Here::Person(person), cx));
    };
    go_to_and(PEOPLE.id, show, cx);
}

/// What happens after somebody has said that they don't live here any more.
pub fn moved_out(person: Uuid, name: &str, cx: &mut App) {
    show_outside(person, cx);
    let back = async move |session: hub_client::Session| session.set_at_home(person, true).await;
    gone_and(format!("{name} moved to Other people"), back, move |cx| show_at_home(person, cx), cx);
}
