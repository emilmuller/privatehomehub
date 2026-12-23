//! Puts a photo or an album on Home.

use gpui_kit::App;
use hub_app::{Account, can_undo, online};
use hub_client::{
    Error, Session,
    protocol::{HomeChoice, HomeShows},
};

/// Whatever was there before comes back with Ctrl+Z.
pub fn show_on_home(shows: HomeShows, cx: &mut App) {
    let session = Account::session(cx);
    let change = online(cx, async move {
        let before = session.home_photos().await?.choice;
        session.set_home_photos(&HomeChoice { shows, ..before }).await?;
        Ok::<_, Error>(before)
    });
    cx.spawn(async move |cx| {
        let answer = change.await;
        cx.update(|cx| match answer {
            Ok::<_, Error>(before) => {
                let said = if matches!(shows, HomeShows::Album(_)) { "The album is on Home" } else { "It is on Home" };
                can_undo(said, move |session: Session| async move { session.set_home_photos(&before).await }, cx);
            }
            Err(error) => tracing::warn!("Home did not change: {error}"),
        });
    })
    .detach();
}
