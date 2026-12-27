//! Locks the app when nobody has used it for a while, or together with the computer, for those who come back with a code or
//! a passkey.

use std::time::Duration;

use gpui_kit::App;
use hub_app::{Account, all_doing, is_screen_locked, longest_pause};

use crate::{desk, remember};

pub fn init(cx: &mut App) {
    const LOOKS: Duration = Duration::from_secs(2);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(LOOKS).await;
            cx.update(look);
        }
    })
    .detach();
}

fn look(cx: &mut App) {
    let (pause, is_left) = (longest_pause(cx), is_screen_locked());
    // What is on its way still has to get there.
    if !is_left && pause < Duration::from_secs(30) || !Account::is_in(cx) || !all_doing(cx).is_empty() {
        return;
    }
    let Some(person) = remember::known(&Account::session(cx)).filter(|person| person.way_in.locks()) else { return };
    // Somebody else may be the next one to unlock a computer that several people share.
    if person.locks_after.time().is_some_and(|time| is_left || pause >= time) {
        desk::lock(cx);
    }
}
