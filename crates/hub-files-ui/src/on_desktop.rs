//! Shows a photo on the desktop, in the photo widget, or on Home where a computer has that instead.

use gpui_kit::App;
use hub_app::{Account, OnDesktop, can_undo, did_not_work, online};
use hub_client::{
    Error, Session,
    protocol::front::{HomeKind, HomeWish, Wish},
};
use hub_ui::on_desktop::has_place;
use uuid::Uuid;

/// It stays there until somebody chooses another one, or lets the hub choose again.
pub fn show_on_desktop(photo: Uuid, cx: &mut App) {
    if has_place(cx) {
        hub_app::show_on_desktop(&OnDesktop::Photo, true, cx);
    }
    let session = Account::session(cx);
    let change = online(cx, async move {
        let kept = session.home_photos().await?.kept;
        session.keep_on_home(Some(photo)).await?;
        let wish = HomeWish { thing: HomeKind::Photo.into(), wish: Wish { show: Some(true), ..Wish::default() } };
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
