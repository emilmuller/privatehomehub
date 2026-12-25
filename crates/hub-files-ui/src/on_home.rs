//! Puts a photo on Home.

use gpui_kit::App;
use hub_app::{Account, can_undo, did_not_work, online};
use hub_client::{
    Error, Session,
    protocol::front::{HomeKind, HomeWish, Wish},
};
use uuid::Uuid;

/// It stays there until somebody chooses another one, or lets the hub choose again. Whoever had no photo there has one
/// from now on.
pub fn show_on_home(photo: Uuid, cx: &mut App) {
    let session = Account::session(cx);
    let change = online(cx, async move {
        let kept = session.home_photos().await?.kept;
        session.keep_on_home(Some(photo)).await?;
        let wish = HomeWish { thing: HomeKind::Photo.into(), wish: Wish { show: Some(true), ..Default::default() } };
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
            Err(error) => did_not_work("Couldn't change Home.", &error, cx),
        });
    })
    .detach();
}
