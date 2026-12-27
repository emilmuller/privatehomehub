//! Somebody has another account than the one that people shared things with. Only somebody who knows them can tell whether
//! it is them, so each of those people is asked, except for children. An administrator can make an account for anybody.

use gpui_kit::App;
use gpui_kit::prelude::*;
use hub_app::{Account, Circles, HomePeople, did_not_work, online};
use hub_client::protocol::Role;
use hub_ui::{Button, Notice, Tone};
use uuid::Uuid;

/// Asks whoever looks about this person. Nothing if there is nothing to ask.
pub fn new_account(person: Uuid, name: &str, cx: &App) -> Option<Notice> {
    let waits = Circles::all(cx).iter().any(|circle| circle.waiting.contains(&person));
    let has_account = HomePeople::with_account(cx).iter().any(|(id, _)| *id == person);
    // The hub refuses it from a child.
    let can_confirm = cx.global::<Account>().me.role != Role::Child;
    (waits && has_account).then(|| {
        let until = format!("Until then, {name} can't see what you shared with them before and isn't in your groups.");
        let notice = Notice::new(Tone::Info, format!("{name} has a new account"));
        if !can_confirm {
            return notice.text(format!("An adult in the group has to confirm that it's {name}. {until}"));
        }
        let confirm = Button::new(("confirm-account", person.as_u128() as u64), "Confirm account")
            .on_click(move |_, _, cx| confirm(person, cx));
        notice
            .text(format!("Check with {name} in person or on a call, then confirm it. {until}"))
            .child(gpui_kit::div().flex().pt(gpui_kit::px(6.)).child(confirm))
    })
}

fn confirm(person: Uuid, cx: &mut App) {
    let session = Account::session(cx);
    let answer = online(cx, async move { session.vouch_for(person).await });
    cx.spawn(async move |cx| {
        if let Err(error) = answer.await {
            cx.update(|cx| did_not_work("Couldn't confirm the account.", &error, cx));
        }
    })
    .detach();
}
