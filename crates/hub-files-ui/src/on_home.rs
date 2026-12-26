//! Puts a photo on Home, or on the desktop where that has widgets instead. Both show the same one.

use gpui_kit::{App, Global};
use hub_app::{Account, can_undo, did_not_work, online};
use hub_client::{
    Error, Session,
    protocol::front::{HomeKind, HomeWish, Wish},
};
use hub_ui::{Icon, on_desktop::has_place};
use uuid::Uuid;

/// Puts the widget with the photo on the desktop if there is none. The widgets are in a part of the app that knows this
/// one, and say so when they are there.
struct Widget(fn(&mut App));

impl Global for Widget {}

pub fn photo_widget(add: fn(&mut App), cx: &mut App) {
    cx.set_global(Widget(add));
}

/// What to call it in a menu.
pub fn offer(cx: &App) -> (Icon, &'static str) {
    if has_place(cx) { (Icon::Named("computer"), "Show on desktop") } else { (Icon::Home, "Use on Home") }
}

/// It stays there until somebody chooses another one, or lets the hub choose again. Whoever had no photo there has one
/// from now on.
pub fn show_on_home(photo: Uuid, cx: &mut App) {
    if has_place(cx)
        && let Some(add) = cx.try_global::<Widget>().map(|widget| widget.0)
    {
        add(cx);
    }
    let session = Account::session(cx);
    let change = online(cx, async move {
        let kept = session.home_photos().await?.kept;
        session.keep_on_home(Some(photo)).await?;
        let wish = HomeWish { thing: HomeKind::Photo.into(), wish: Wish { show: Some(true) } };
        Ok::<_, Error>((kept, session.want_on_home(&wish).await?))
    });
    cx.spawn(async move |cx| {
        let answer = change.await;
        cx.update(|cx| match answer {
            Ok((kept, wish)) => {
                let back = move |session: Session| async move {
                    session.want_on_home(&wish).await?;
                    session.keep_on_home(kept).await
                };
                can_undo(back, cx);
            }
            Err(error) => did_not_work("Couldn't show the photo.", &error, cx),
        });
    })
    .detach();
}
