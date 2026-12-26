//! What matters to somebody right now. The hub chooses it, see `hub-front`. Home shows all of it, and the widget "For you"
//! the first thing that is not on the desktop anyway.
//!
//! Nothing moves while somebody looks at it. What the hub chose in the meantime waits until they look away, unless it is
//! urgent, or they decided something themselves, here or in the settings. Only what is no longer true goes at once, and comes
//! back if it is again.

use std::time::Duration;

use gpui_kit::{App, Context, Entity, Task};
use hub_app::{Account, HomeBackground, can_undo, did_not_work, gone, keep, on_any_change, online};
use hub_client::{
    Session,
    protocol::{
        background::Background,
        front::{HomeKind, HomePage, HomePlaced, HomeSize, HomeThing, HomeWish, Wish},
    },
};
use hub_tasks::Instant;
use hub_ui::{on_desktop::has_place, region};
use hub_views::home::{meanwhile, obey};

/// Several things often change together, and they are fetched once.
const SOON: Duration = Duration::from_millis(400);
/// Time goes by, and another part of the day begins.
const TICK: Duration = Duration::from_secs(60);
const LOOK_AGAIN: u32 = 5;
/// Somebody who has not touched anything for so long is not looking. Home can be on a tablet on the wall.
const AWAY: Duration = Duration::from_secs(4 * 60);

pub struct Front {
    shown: Option<HomePage>,
    /// What the hub chose while somebody was looking.
    next: Option<HomePage>,
    /// What went away while they were looking, and where it was.
    gone: Vec<(usize, HomePlaced)>,
    /// Whether a window with Home is in front.
    is_open: bool,
    touched: Instant,
    /// The answers up to this one do not know yet what somebody just changed.
    changed: u64,
    /// Whether they want the hub to choose again.
    anew: bool,
    asked: u64,
    answered: u64,
    _clock: Task<()>,
}

impl Front {
    /// The one that all windows share.
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, Self::new)
    }

    fn new(cx: &mut Context<Self>) -> Self {
        // Everything in the hub can have something for Home, so nobody can say what it depends on.
        on_any_change(cx, |_, cx| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SOON).await;
                if let Ok(load) = this.update(cx, |this, cx| this.load(cx)) {
                    load.await;
                }
            })
        });
        let clock = cx.spawn(async move |this, cx| {
            let mut ticks = 0;
            loop {
                cx.background_executor().timer(TICK).await;
                ticks += 1;
                let there = this.update(cx, |this, cx| {
                    this.turn_over(cx);
                    if ticks % LOOK_AGAIN == 0 {
                        this.load(cx).detach();
                    }
                });
                if there.is_err() {
                    return;
                }
            }
        });
        let mut front = Self {
            shown: None,
            next: None,
            gone: Vec::new(),
            is_open: false,
            touched: Instant::now(),
            changed: 0,
            anew: false,
            asked: 0,
            answered: 0,
            _clock: clock,
        };
        front.load(cx).detach();
        front
    }

    fn load(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.asked += 1;
        let number = self.asked;
        let session = Account::session(cx);
        let clock_24 = region().clock_24;
        let answer = online(cx, async move { session.home_page(clock_24).await });
        cx.spawn(async move |this, cx| {
            // Without an answer, what was there stays. The next change or the clock asks again.
            let Ok(page) = answer.await else { return };
            let _ = this.update(cx, |this, cx| this.take(number, page, cx));
        })
    }

    fn take(&mut self, number: u64, page: HomePage, cx: &mut Context<Self>) {
        // Answers can overtake each other, and what somebody just did must not be taken back by an older one.
        if number < self.answered || number <= self.changed {
            return;
        }
        self.answered = number;
        hub_ui::mark("the hub said what is on Home");
        let is_watched = self.is_watched() && !std::mem::take(&mut self.anew);
        let new = match &self.shown {
            Some(shown) if is_watched => {
                let new = meanwhile(shown, &self.gone, &page);
                self.next = Some(page);
                new
            }
            _ => {
                self.next = None;
                page
            }
        };
        if self.shown.as_ref() != Some(&new) {
            self.show(new, is_watched, cx);
        }
    }

    fn show(&mut self, new: HomePage, is_watched: bool, cx: &mut Context<Self>) {
        let old = self.shown.replace(new).filter(|_| is_watched);
        if old.is_none() {
            self.gone.clear();
        }
        self.gone.extend(old.into_iter().flat_map(|page| page.things).enumerate());
        let shown = self.shown.iter().flat_map(|page| &page.things);
        let shown: Vec<&HomeThing> = shown.map(|placed| &placed.thing).collect();
        self.gone.retain(|(_, placed)| !shown.contains(&&placed.thing));
        cx.notify();
    }

    fn is_watched(&self) -> bool {
        self.is_open && self.touched.elapsed() < AWAY
    }

    /// Shows what the hub chose in the meantime, if nobody is looking.
    fn turn_over(&mut self, cx: &mut Context<Self>) {
        if !self.is_watched()
            && let Some(next) = self.next.take()
        {
            self.show(next, false, cx);
        }
    }

    /// Says whether Home is in front of somebody.
    pub fn is_open(&mut self, is_open: bool, cx: &mut Context<Self>) {
        self.touch();
        self.is_open = is_open;
        self.turn_over(cx);
    }

    /// Somebody is there.
    pub fn touch(&mut self) {
        self.touched = Instant::now();
    }

    pub fn page(&self) -> Option<&HomePage> {
        self.shown.as_ref()
    }

    /// What is on the page.
    pub fn things(&self) -> Vec<HomePlaced> {
        self.shown.as_ref().map(|page| page.things.clone()).unwrap_or_default()
    }

    /// Somebody never wants to see it again.
    pub fn hide(&mut self, thing: HomeThing, cx: &mut Context<Self>) {
        let wish = Wish { show: Some(false), ..self.wish(&thing) };
        self.want(thing, wish, cx);
    }

    /// Says what somebody wants of something. They see it before the hub has answered.
    pub fn want(&mut self, thing: HomeThing, wish: Wish, cx: &mut Context<Self>) {
        let before = self.wish(&thing);
        if wish == before {
            return;
        }
        let (kind, name) = (thing.kind, self.name(&thing));
        if let Some(mut page) = self.shown.clone() {
            obey(&mut page, &thing, wish);
            self.show(page, true, cx);
        }
        self.next = None;
        self.changed = self.asked;
        let session = Account::session(cx);
        let (new, old) = (HomeWish { thing: thing.clone(), wish }, HomeWish { thing, wish: before });
        let answer = online(cx, async move { session.want_on_home(&new).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let load = this.update(cx, |this, cx| {
                match answer {
                    Ok(_) => {
                        let back = move |session: Session| async move { session.want_on_home(&old).await.map(drop) };
                        match wish.show == Some(false) && before.show != wish.show {
                            true if kind == HomeKind::Background => gone("Background hidden", back, cx),
                            true if has_place(cx) => gone(format!("“{name}” won't be suggested again"), back, cx),
                            true => gone(format!("“{name}” is hidden from Home"), back, cx),
                            false => can_undo(back, cx),
                        }
                    }
                    Err(error) => did_not_work("Couldn't change Home.", &error, cx),
                }
                this.load(cx)
            });
            if let Ok(load) = load {
                load.await;
            }
        })
        .detach();
    }

    /// Whether they want no background at all. Until the hub has answered, nobody knows.
    pub fn has_no_background(&self) -> bool {
        let is_there = |page: &HomePage| page.things.iter().any(|placed| placed.size == HomeSize::Background);
        self.shown.as_ref().is_some_and(|page| !is_there(page))
    }

    /// Changes the background, and shows it to whoever had none.
    pub fn choose_background(&mut self, background: Background, cx: &mut Context<Self>) {
        if !self.has_no_background() {
            return HomeBackground::choose(background, cx);
        }
        if let Some(mut page) = self.shown.clone() {
            obey(&mut page, &HomeKind::Background.into(), Wish { show: Some(true), ..Wish::default() });
            self.show(page, true, cx);
        }
        self.next = None;
        self.changed = self.asked;
        let chosen = HomeBackground::choose_after_none(background, cx);
        cx.spawn(async move |this, cx| {
            chosen.await;
            if let Ok(load) = this.update(cx, |this, cx| this.load(cx)) {
                load.await;
            }
        })
        .detach();
    }

    /// Whether Home follows what is going on, or stays as it is.
    pub fn set_automatic(&mut self, automatic: bool, cx: &mut Context<Self>) {
        if let Some(page) = &mut self.shown {
            page.automatic = automatic;
        }
        (self.changed, self.anew) = (self.asked, true);
        cx.notify();
        let session = Account::session(cx);
        let answer = online(cx, async move { session.set_home_automatic(automatic).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let load = this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    did_not_work("Couldn't change Home.", &error, cx);
                }
                this.load(cx)
            });
            if let Ok(load) = load {
                load.await;
            }
        })
        .detach();
    }

    pub fn wish(&self, thing: &HomeThing) -> Wish {
        let Some(page) = &self.shown else { return Wish::default() };
        let placed = page.things.iter().find(|placed| placed.thing == *thing).map(|placed| placed.wish);
        let other = || page.others.iter().find(|other| other.thing == *thing).map(|other| other.wish);
        placed.or_else(other).unwrap_or_default()
    }

    fn name(&self, thing: &HomeThing) -> String {
        let Some(page) = &self.shown else { return String::new() };
        let placed = page.things.iter().find(|placed| placed.thing == *thing).map(|placed| placed.name.clone());
        let other = || page.others.iter().find(|other| other.thing == *thing).map(|other| other.name.clone());
        placed.or_else(other).unwrap_or_default()
    }
}

/// Tells the hub what somebody opened, which helps it to choose.
pub fn opened(key: &str, cx: &App) {
    let Some(thing) = HomeThing::of_page(key) else { return };
    let session = Account::session(cx);
    online(cx, async move { session.opened_on_home(&thing).await }).detach();
}
