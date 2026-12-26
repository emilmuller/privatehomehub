use gpui_kit::{App, Global, SharedString};
use hub_client::{
    Session,
    protocol::background::{Background, Scene},
};
use hub_ui::set_scene;
use uuid::Uuid;

use crate::{Account, can_undo, did_not_work, gone, online};

/// The background that whoever uses the app chose. Before somebody has signed in, it is the one of whoever was there last.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HomeBackground {
    background: Background,
    /// The account that it belongs to.
    of: Option<Uuid>,
}

impl Global for HomeBackground {}

impl HomeBackground {
    /// Begins with what the app knew the last time it ran.
    pub fn init(background: Background, of: Option<Uuid>, cx: &mut App) {
        Self { background, of }.show(cx);
    }

    pub fn get(cx: &App) -> Background {
        cx.try_global::<Self>().copied().unwrap_or_default().background
    }

    /// The account that it belongs to.
    pub fn of(cx: &App) -> Option<Uuid> {
        cx.try_global::<Self>()?.of
    }

    /// The same, but only if it is the one of whoever is signed in. Until the hub has said which one that is, there is none.
    pub fn mine(cx: &App) -> Option<Background> {
        let known = cx.try_global::<Self>()?;
        (Account::is_in(cx) && known.of == Some(cx.global::<Account>().me.user_id)).then_some(known.background)
    }

    /// The hub said something new.
    pub(crate) fn learn(background: Background, cx: &mut App) {
        let new = Self { background, of: Some(cx.global::<Account>().me.user_id) };
        if cx.try_global::<Self>() != Some(&new) {
            new.show(cx);
        }
    }

    fn show(self, cx: &mut App) {
        cx.set_global(self);
        set_scene(scene_of(self.background), cx);
    }

    /// Shows it at once, and tells the hub, which tells the other devices of this person. The hub also hears about the one
    /// that they have already, because whoever chooses that again wants to see it on Home.
    pub fn choose(background: Background, cx: &mut App) {
        Self::change(background, None, cx);
    }

    /// The same for a photo from anywhere in the app, where nobody sees the background change.
    pub fn choose_photo(photo: Uuid, cx: &mut App) {
        let words = "Background changed. Your sign-in screen shows this photo too.";
        Self::change(Background::Photo(photo), Some(words.into()), cx);
    }

    fn change(background: Background, words: Option<SharedString>, cx: &mut App) {
        let before = Self::get(cx);
        Self::learn(background, cx);
        let session = Account::session(cx);
        let answer = online(cx, async move { session.choose_background(background).await });
        cx.spawn(async move |cx| {
            let answer = answer.await;
            cx.update(|cx| match answer {
                Ok(()) => {
                    let back = move |session: Session| async move { session.choose_background(before).await };
                    match words {
                        Some(words) => gone(words, back, cx),
                        None if before != background => can_undo(back, cx),
                        None => {}
                    }
                }
                Err(error) => {
                    // Somebody may have chosen another one since.
                    if Self::get(cx) == background {
                        Self::learn(before, cx);
                    }
                    did_not_work("Couldn't change the background.", &error, cx);
                }
            });
        })
        .detach();
    }
}

/// What is there when there is no photo, or not yet.
fn scene_of(background: Background) -> Scene {
    match background {
        Background::Scene(scene) => scene,
        Background::PhotoOfTheDay | Background::Photo(_) => Scene::Earth,
    }
}
