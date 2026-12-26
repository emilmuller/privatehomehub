//! The background of whoever is signed in as the wallpaper of this computer, if they want that. While the hub is locked it
//! stays, as long as it is one that the sign-in shows too. How it gets there is up to `hub-wallpaper`.

use std::{sync::Arc, time::Duration};

use futures::{StreamExt, channel::mpsc::unbounded};
use gpui_kit::{App, AppContext, Context, Entity, Global, SharedString, Subscription, Task};
use hub_app::{Account, For, HomeBackground, awaited, on_awaited};
use hub_client::protocol::background::{Background, Scene};
use hub_files_ui::PhotoOfTheDay;
use hub_scenes::{Spot, extra};
use hub_ui::{
    Place, home_place, may_move, observe_effects,
    on_desktop::{look_again, set_wallpaper},
};
use hub_wallpaper::{News, Rests, Shows, Wallpaper, is_possible};
use uuid::Uuid;

use crate::look;

/// How long the widgets wait for a picture of what is behind them. Meanwhile they show what they showed before.
const PATIENCE: Duration = Duration::from_secs(5);
/// Stands behind what it does right now, so that the switch stays where it is when somebody turns it on.
const COMES_BACK: &str = "Your own wallpaper comes back when you turn it off.";

/// Shows the wallpaper of whoever has just signed in.
pub fn start(cx: &mut App) {
    if !is_possible() {
        return;
    }
    if !cx.has_global::<Shared>() {
        let on_desktop = cx.new(OnDesktop::new);
        cx.set_global(Shared(on_desktop));
    }
    cx.global::<Shared>().0.clone().update(cx, OnDesktop::come);
}

/// They leave, or only lock the hub and come back.
pub fn stop(locks: bool, cx: &mut App) {
    if let Some(on_desktop) = OnDesktop::of(cx) {
        on_desktop.update(cx, |it, cx| it.leave(locks, cx));
    }
}

struct Shared(Entity<OnDesktop>);

impl Global for Shared {}

/// The wallpaper on this computer.
pub struct OnDesktop {
    is_on: bool,
    /// The account that it belongs to.
    of: Option<Uuid>,
    /// Theirs, for as long as they are signed in.
    photo: Option<(Entity<PhotoOfTheDay>, Subscription)>,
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
    /// None where no computer has a place for it.
    pub fn of(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<Shared>().map(|shared| shared.0.clone())
    }

    fn new(cx: &mut Context<Self>) -> Self {
        cx.observe_global::<HomeBackground>(|this, cx| this.follow(cx)).detach();
        observe_effects(cx, |this, cx| {
            if let Some(wallpaper) = &this.wallpaper {
                wallpaper.may_move(may_move(cx));
            }
        })
        .detach();
        // For its words.
        on_awaited(cx);
        Self {
            is_on: false,
            of: None,
            photo: None,
            shows: None,
            wallpaper: None,
            rests: None,
            has_failed: false,
            _coming: Task::ready(()),
            _news: Task::ready(()),
        }
    }

    fn come(&mut self, cx: &mut Context<Self>) {
        let me = cx.global::<Account>().me.user_id;
        // What somebody else has locked is not for them.
        if self.of.replace(me) != Some(me) {
            self.end(cx);
        }
        self.is_on = look::wants_wallpaper(cx);
        let photo = PhotoOfTheDay::background(cx);
        let changes = cx.observe(&photo, |this, _, cx| this.follow(cx));
        self.photo = Some((photo, changes));
        self.follow(cx);
        cx.notify();
    }

    fn leave(&mut self, locks: bool, cx: &mut Context<Self>) {
        self.photo = None;
        // The photo of the day is only for the family.
        let is_private =
            HomeBackground::get(cx) == Background::PhotoOfTheDay && matches!(self.shows, Some(What::Photo(_)));
        if !locks || is_private {
            self.end(cx);
        }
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
        // Nobody is signed in.
        let Some((photo, _)) = &self.photo else { return };
        if !self.is_on {
            return self.end(cx);
        }
        match HomeBackground::mine(cx) {
            // The hub hasn't said yet.
            None => return,
            Some(Background::Scene(scene)) => return self.show_scene(scene, cx),
            Some(Background::PhotoOfTheDay | Background::Photo(_)) => {}
        }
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
            return format!("Shows this background on the desktop too. {COMES_BACK}").into();
        }
        if let Some(What::Scene(scene, _)) = self.shows
            && let Some(awaited) = awaited(For::Background(scene), cx)
        {
            return awaited.short;
        }
        let does = match self.rests {
            None => "Pauses when windows cover it, during games and on battery.",
            Some(Rests::Hidden | Rests::Away) => "Paused while windows cover the desktop.",
            Some(Rests::FullScreen) => "Paused while an app is in full screen.",
            Some(Rests::Battery) => "Paused to save battery.",
            Some(Rests::Remote) => "Paused while you use this computer remotely.",
            Some(Rests::NoMotion) => "Doesn't move because animations are turned off.",
            Some(Rests::TooSlow) => "Doesn't move because the graphics card is too slow or busy.",
        };
        format!("{does} {COMES_BACK}").into()
    }
}
