//! Locks the app when nobody has used it for a while, for those who come back with a code.

use std::time::Duration;

use gpui_kit::App;
use hub_app::{Account, all_doing, longest_pause};

use crate::{
    desk,
    remember::{self, WayIn},
};

pub fn init(cx: &mut App) {
    const LOOKS: Duration = Duration::from_secs(10);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(LOOKS).await;
            cx.update(look);
        }
    })
    .detach();
}

fn look(cx: &mut App) {
    let pause = longest_pause(cx);
    // What is on its way still has to get there.
    if pause < Duration::from_secs(30) || !Account::is_in(cx) || !all_doing(cx).is_empty() {
        return;
    }
    let Some(person) = remember::known(&Account::session(cx)).filter(|person| person.way_in == WayIn::Code) else {
        return;
    };
    if person.locks_after.time().is_some_and(|time| pause >= time) {
        desk::lock(cx);
    }
}
