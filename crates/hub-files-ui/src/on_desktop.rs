//! Shows a photo on the desktop, in the photo widget.

use gpui_kit::{App, Global};
use hub_app::{Account, can_undo, did_not_work, online};
use hub_client::{
    Error, Session,
    protocol::front::{HomeKind, HomeWish, Wish},
};
use hub_ui::on_desktop::has_place;
use uuid::Uuid;

/// Puts the widget with the photo on the desktop if there is none. The widgets are in a part of the app that knows this
/// one, and say so when they are there.
struct Widget(fn(&mut App));

impl Global for Widget {}

pub fn photo_widget(add: fn(&mut App), cx: &mut App) {
    cx.set_global(Widget(add));
}

/// Whether this computer has such a widget. A tablet on the wall has none.
pub fn has_widget(cx: &App) -> bool {
    has_place(cx) && cx.has_global::<Widget>()
}

/// It stays there until somebody chooses another one, or lets the hub choose again.
pub fn show_on_desktop(photo: Uuid, cx: &mut App) {
    if let Some(add) = cx.try_global::<Widget>().map(|widget| widget.0) {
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
