//! The background of whoever is signed in as the wallpaper of this computer, if they want that. It goes with them, because
//! it can be a photo that nobody else should see. How it gets there is up to `hub-wallpaper`.

use std::{sync::Arc, time::Duration};

use futures::{StreamExt, channel::mpsc::unbounded};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Task};
use hub_app::{Account, For, HomeBackground, awaited, keep, on_awaited};
use hub_client::protocol::background::{Background, Scene};
use hub_files_ui::PhotoOfTheDay;
use hub_scenes::{Spot, extra};
use hub_ui::{
    Place, home_place, may_move, observe_effects,
    on_desktop::{look_again, set_wallpaper},
};
use hub_wallpaper::{News, Rests, Shows, Wallpaper};
use uuid::Uuid;

use crate::look;

pub use hub_wallpaper::is_possible;

/// How long the widgets wait for a picture of what is behind them. Meanwhile they show what they showed before.
const PATIENCE: Duration = Duration::from_secs(5);

/// Lets the wallpaper come with whoever signs in, and go with them.
pub fn init(cx: &mut App) {
    if !is_possible() {
        return;
    }
    cx.observe_global::<Account>(|cx| {
        if Account::is_in(cx) {
            OnDesktop::of(cx);
        }
    })
    .detach();
}

/// The wallpaper of whoever is signed in, for as long as they are.
pub struct OnDesktop {
    is_on: bool,
    photo: Entity<PhotoOfTheDay>,
    /// What it shows, or gets ready to show.
    shows: Option<What>,
    wallpaper: Option<Arc<Wallpaper>>,
    rests: Option<Rests>,
    has_failed: bool,
    _coming: Task<()>,
    _news: Task<()>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum What {
    Scene(Scene, Spot),
    Photo(Uuid),
}

impl OnDesktop {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, Self::new)
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let photo = PhotoOfTheDay::background(cx);
        cx.observe(&photo, |this, _, cx| this.follow(cx)).detach();
        cx.observe_global::<HomeBackground>(|this, cx| this.follow(cx)).detach();
        observe_effects(cx, |this, cx| {
            if let Some(wallpaper) = &this.wallpaper {
                wallpaper.may_move(may_move(cx));
            }
        })
        .detach();
        // For its words.
        on_awaited(cx);
        let mut this = Self {
            is_on: look::wants_wallpaper(cx),
            photo,
            shows: None,
            wallpaper: None,
            rests: None,
            has_failed: false,
            _coming: Task::ready(()),
            _news: Task::ready(()),
        };
        this.follow(cx);
        this
    }

    pub fn is_on(&self) -> bool {
        self.is_on
    }

    pub fn turn(&mut self, on: bool, cx: &mut Context<Self>) {
        self.is_on = on;
        look::set_wants_wallpaper(on, cx);
        self.follow(cx);
        cx.notify();
    }

    /// Shows what somebody has chosen, as soon as that is here. What was there stays until then.
    fn follow(&mut self, cx: &mut Context<Self>) {
        if !self.is_on {
            return self.end(cx);
        }
        let photo = match HomeBackground::mine(cx) {
            // The hub hasn't said yet.
            None => return,
            Some(Background::Scene(scene)) => return self.show_scene(scene, cx),
            Some(Background::PhotoOfTheDay | Background::Photo(_)) => &self.photo,
        };
        if photo.read(cx).is_empty() {
            return self.show_scene(Scene::Earth, cx);
        }
        let Some(photo) = photo.clone().update(cx, |photo, cx| photo.sharp(cx)) else { return };
        let what = What::Photo(photo.photo);
        if self.shows != Some(what) {
            self.shows = Some(what);
            self.show(Shows::Photo(Arc::new(move |size| photo.fill(size))), cx);
        }
    }

    fn show_scene(&mut self, scene: Scene, cx: &mut Context<Self>) {
        let Place { latitude, longitude } = home_place(cx).unwrap_or_else(Place::of_this_computer);
        let home = Spot { latitude, longitude };
        let what = What::Scene(scene, home);
        if self.shows == Some(what) {
            return;
        }
        self.shows = Some(what);
        self._coming = cx.spawn(async move |this, cx| {
            if let Some(extra) = extra(scene) {
                extra.get_sometime().await;
            }
            let _ = this.update(cx, |this, cx| {
                // Somebody may have turned it off or chosen something else meanwhile.
                if this.shows == Some(what) {
                    this.show(Shows::Scene { scene, home }, cx);
                }
            });
        });
    }

    fn show(&mut self, shows: Shows, cx: &mut Context<Self>) {
        self.has_failed = false;
        cx.notify();
        if let Some(wallpaper) = &self.wallpaper {
            return wallpaper.show(shows);
        }
        let (tell, mut told) = unbounded();
        let news = move |news| drop(tell.unbounded_send(news));
        let wallpaper = match Wallpaper::begin(shows, may_move(cx), news) {
            Ok(wallpaper) => Arc::new(wallpaper),
            Err(error) => return self.fail(&error, cx),
        };
        // The glass of the widgets shows what is behind them. It must not keep the wallpaper there.
        let there = Arc::downgrade(&wallpaper);
        set_wallpaper(Arc::new(move || there.upgrade()?.behind().recv_timeout(PATIENCE).ok()), cx);
        self.wallpaper = Some(wallpaper);
        self._news = cx.spawn(async move |this, cx| {
            while let Some(news) = told.next().await {
                if this.update(cx, |this, cx| this.hear(news, cx)).is_err() {
                    break;
                }
            }
        });
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Rests(rests) => self.rests = rests,
            News::Changed => look_again(cx),
            News::Failed(error) => self.fail(&error, cx),
        }
        cx.notify();
    }

    fn fail(&mut self, error: &anyhow::Error, cx: &mut Context<Self>) {
        tracing::warn!(error = format!("{error:#}"), "the wallpaper can't be shown");
        self.end(cx);
        self.has_failed = true;
        cx.notify();
    }

    /// Lets the wallpaper of the system come back.
    fn end(&mut self, cx: &mut App) {
        (self.shows, self.rests, self.has_failed) = (None, None, false);
        self._coming = Task::ready(());
        if self.wallpaper.take().is_some() {
            look_again(cx);
        }
    }

    /// What people read about it: what it does, or why it doesn't do that right now.
    pub fn words(&self, cx: &App) -> SharedString {
        if self.has_failed {
            return "Couldn't show your background on the desktop. Turn this off and on to try again.".into();
        }
        if !self.is_on {
            return "Shows this background on the desktop too. Your own wallpaper comes back when you turn it off.".into();
        }
        if let Some(What::Scene(scene, _)) = self.shows
            && let Some(awaited) = awaited(For::Background(scene), cx)
        {
            return awaited.short;
        }
        match self.rests {
            None => "Pauses when windows cover it, during games and on battery.",
            Some(Rests::Hidden | Rests::Away) => "Paused while windows cover the desktop.",
            Some(Rests::FullScreen) => "Paused while an app is in full screen.",
            Some(Rests::Battery) => "Paused to save battery.",
            Some(Rests::Remote) => "Paused while you use this computer remotely.",
            Some(Rests::NoMotion) => "Doesn't move because animations are turned off.",
            Some(Rests::TooSlow) => "Doesn't move because the graphics card is too slow or busy.",
        }
        .into()
    }
}
