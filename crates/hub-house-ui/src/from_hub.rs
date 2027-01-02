//! What a TV or speaker plays from the hub, such as the photos of an album, with the buttons for whoever watches.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Window, px};
use hub_app::{FollowPlayers, HomePeople, NowPlaying};
use hub_client::protocol::house::{ChangePlaying, Device, Playing};
use hub_ui::{Button, FormGroup, Icon, Kind, form_item};

use crate::state::House;

/// The rest of the app shows photos on TVs, and the house knows which ones there are.
pub fn follow_players(cx: &mut App) {
    cx.set_global(FollowPlayers(|cx| drop(House::of(cx))));
}

/// None while nothing of the hub is there.
pub fn now(device: &Device, cx: &mut App) -> Option<AnyElement> {
    let (id, all) = (device.id, NowPlaying::of(cx));
    let Playing { by, at, count, seconds, is_paused, .. } = all.read(cx).on(id)?.clone();
    // Whoever started it knows that.
    let who = HomePeople::who_did(by, cx).filter(|name| *name != "you");
    let words = match (count > 1, who) {
        (true, Some(name)) => format!("{} of {count}, started by {name}", at + 1),
        (true, None) => format!("{} of {count}", at + 1),
        (false, Some(name)) => format!("Started by {name}"),
        (false, None) => String::new(),
    };
    let button = |name: &'static str, icon, words, change: ChangePlaying| {
        let all = all.clone();
        let button = Button::icon_only(name, Icon::Named(icon), words).kind(Kind::Subtle);
        button.on_click(move |_, _: &mut Window, cx| all.update(cx, |all, cx| all.change(id, change, cx)))
    };
    let to = |at: u32| ChangePlaying { at: Some(at % count), ..ChangePlaying::default() };
    let others = (count > 1).then(|| {
        let pause = ChangePlaying { is_paused: Some(!is_paused), ..ChangePlaying::default() };
        let pause = match is_paused {
            true => button("go-on", "play", "Resume slideshow", pause),
            false => button("pause", "pause", "Pause slideshow", pause),
        };
        [
            Some(button("before", "skip-back", "Previous", to(at + count - 1))),
            seconds.map(|_| pause),
            Some(button("after", "skip-next", "Next", to(at + 1))),
        ]
    });
    let stop = all.clone();
    let stop = Button::icon_only("stop", Icon::Named("stop"), "Stop")
        .kind(Kind::Subtle)
        .on_click(move |_, _, cx| stop.update(cx, |all, cx| all.stop(id, cx)));
    let picture = Icon::Photos.size(px(22.));
    let item = form_item(picture, "From your hub", words, cx).children(others.into_iter().flatten().flatten());
    Some(FormGroup::new().child(item.child(stop)).into_any_element())
}
