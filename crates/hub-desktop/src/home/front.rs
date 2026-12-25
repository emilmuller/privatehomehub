//! What is on Home right now. The hub chooses it, see `hub-front`.
//!
//! Nothing moves while somebody looks at it. What the hub chose in the meantime waits until they look away, unless it is
//! urgent, or they changed something by hand. Only what is no longer true goes at once.

use std::time::{Duration, Instant};

use gpui_kit::{App, Context, Entity, Task};
use hub_app::{Account, can_undo, did_not_work, gone, keep, on_any_change, online};
use hub_client::protocol::front::{
    ChosenBy, HomeKind, HomePage, HomePlaced, HomeSize, HomeThing, HomeWish, Wish,
};
use hub_ui::region;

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
    /// Whether a window with Home is in front.
    is_open: bool,
    touched: Instant,
    /// The answers up to this one do not know yet what somebody just changed.
    changed: u64,
    asked: u64,
    answered: u64,
    /// Where something is while somebody drags it.
    carried: Option<(HomeThing, usize)>,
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
            is_open: false,
            touched: Instant::now(),
            changed: 0,
            asked: 0,
            answered: 0,
            carried: None,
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
        let is_by_hand = std::mem::take(&mut self.changed) > 0;
        self.answered = number;
        let new = match &self.shown {
            Some(shown) if self.is_watched() && !is_by_hand => {
                let new = meanwhile(shown, &page);
                self.next = Some(page);
                new
            }
            _ => {
                self.next = None;
                page
            }
        };
        if self.shown.as_ref() != Some(&new) {
            self.shown = Some(new);
            cx.notify();
        }
    }

    fn is_watched(&self) -> bool {
        self.is_open && self.touched.elapsed() < AWAY
    }

    /// Shows what the hub chose in the meantime, if nobody is looking.
    fn turn_over(&mut self, cx: &mut Context<Self>) {
        if !self.is_watched()
            && let Some(next) = self.next.take()
        {
            self.shown = Some(next);
            cx.notify();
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

    /// What is on the page, with what somebody drags in the place where it would stay.
    pub fn things(&self) -> Vec<HomePlaced> {
        let mut things = self.shown.as_ref().map(|page| page.things.clone()).unwrap_or_default();
        if let Some((thing, place)) = &self.carried {
            put(&mut things, thing, *place);
        }
        things
    }

    /// Lets something follow the pointer, or lets go of it.
    pub fn carry(&mut self, carried: Option<(HomeThing, usize)>, cx: &mut Context<Self>) {
        if self.carried != carried {
            self.carried = carried;
            cx.notify();
        }
    }

    pub fn carried(&self) -> Option<(HomeThing, usize)> {
        self.carried.clone()
    }

    /// Changes what somebody decided about one thing. They see it before the hub has answered.
    pub fn want(&mut self, thing: HomeThing, change: impl FnOnce(&mut Wish), cx: &mut Context<Self>) {
        let before = self.wish(&thing);
        let mut wish = before;
        change(&mut wish);
        if wish == before {
            return;
        }
        let is_hidden = wish.show == Some(false);
        let name = self.name(&thing);
        if let Some(page) = &mut self.shown {
            obey(page, &thing, wish);
        }
        self.next = None;
        self.changed = self.asked;
        cx.notify();
        let (new, old) = (HomeWish { thing: thing.clone(), wish }, HomeWish { thing, wish: before });
        let session = Account::session(cx);
        let answer = online(cx, async move { session.want_on_home(&new).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let load = this.update(cx, |this, cx| {
                match answer {
                    Ok(_) => {
                        let back = move |session: hub_client::Session| async move {
                            session.want_on_home(&old).await.map(drop)
                        };
                        match is_hidden {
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

    /// Whether Home follows what is going on, or stays as it is.
    pub fn set_automatic(&mut self, automatic: bool, cx: &mut Context<Self>) {
        if let Some(page) = &mut self.shown {
            page.automatic = automatic;
        }
        self.changed = self.asked;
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

    fn wish(&self, thing: &HomeThing) -> Wish {
        let Some(page) = &self.shown else { return Wish::default() };
        let placed = page.things.iter().find(|placed| placed.thing == *thing).map(|placed| placed.wish);
        let other = || page.others.iter().find(|other| other.thing == *thing).map(|other| other.wish);
        placed.or_else(other).unwrap_or_default()
    }

    fn name(&self, thing: &HomeThing) -> String {
        let placed = self.shown.iter().flat_map(|page| &page.things).find(|placed| placed.thing == *thing);
        placed.map(|placed| placed.name.clone()).unwrap_or_default()
    }
}

/// How many are before something in the background, which is behind all of them.
fn in_front(things: &[HomePlaced]) -> usize {
    things.iter().filter(|placed| placed.size != HomeSize::Background).count()
}

fn put(things: &mut Vec<HomePlaced>, thing: &HomeThing, place: usize) {
    if let Some(at) = things.iter().position(|placed| placed.thing == *thing) {
        let placed = things.remove(at);
        things.insert(place.min(in_front(things)), placed);
    }
}

/// What somebody decided, before the hub has put it together.
fn obey(page: &mut HomePage, thing: &HomeThing, wish: Wish) {
    if let Some(other) = page.others.iter_mut().find(|other| other.thing == *thing) {
        other.wish = wish;
    }
    let Some(at) = page.things.iter().position(|placed| placed.thing == *thing) else { return };
    if wish.show == Some(false) {
        page.things.remove(at);
        return;
    }
    let placed = &mut page.things[at];
    placed.wish = wish;
    if let Some(size) = wish.size {
        placed.size = size;
        // Only one can be behind the others.
        if size == HomeSize::Background {
            page.things.retain(|other| other.thing == *thing || other.size != HomeSize::Background);
        }
    }
    if let Some(place) = wish.place {
        put(&mut page.things, thing, place as usize);
    }
}

/// What changes while somebody is looking: what is no longer there goes, and what cannot wait comes. Everything else
/// keeps its place and its size.
fn meanwhile(shown: &HomePage, new: &HomePage) -> HomePage {
    let of = |thing: &HomeThing| new.things.iter().find(|placed| placed.thing == *thing);
    let exists = |thing: &HomeThing| of(thing).is_some() || new.others.iter().any(|other| other.thing == *thing);
    let mut things: Vec<HomePlaced> = shown
        .things
        .iter()
        .filter(|placed| exists(&placed.thing))
        .map(|placed| match of(&placed.thing) {
            Some(now) => HomePlaced { size: placed.size, ..now.clone() },
            None => placed.clone(),
        })
        .collect();
    let is_new = |placed: &&HomePlaced| placed.urgent && things.iter().all(|there| there.thing != placed.thing);
    let urgent: Vec<HomePlaced> = new.things.iter().filter(is_new).cloned().collect();
    // The welcome stays at the top, and there is room beside it.
    let first = things.iter().take_while(|placed| placed.thing.kind == HomeKind::Day).count();
    things.splice(first..first, urgent);
    HomePage { things, others: new.others.clone(), automatic: new.automatic }
}

/// Who chose it, for whoever wonders why it is there.
pub fn why(placed: &HomePlaced) -> String {
    match (placed.by, placed.wish.show) {
        (_, Some(true)) => "You always show this on Home".into(),
        (ChosenBy::Person, _) => "You chose this for Home".into(),
        _ if placed.why.is_empty() => placed.name.clone(),
        _ => placed.why.clone(),
    }
}

/// Tells the hub what somebody opened, which helps it to choose.
pub fn opened(key: &str, cx: &App) {
    let Some(thing) = thing_of(key) else { return };
    let session = Account::session(cx);
    online(cx, async move { session.opened_on_home(&thing).await }).detach();
}

/// What a section or a screen is on Home, by the key of what somebody opened.
fn thing_of(key: &str) -> Option<HomeThing> {
    if let Some((hub_screens_ui::SCREEN, screen)) = key.split_once(':') {
        return Some(HomeThing::new(HomeKind::Screen, screen));
    }
    Some(
        match key {
            "calendar" => HomeKind::Upcoming,
            "weather" => HomeKind::Weather,
            "house" => HomeKind::House,
            "photos" => HomeKind::Photo,
            _ => return None,
        }
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::front::HomeOther;

    use super::*;

    fn placed(kind: HomeKind, size: HomeSize) -> HomePlaced {
        HomePlaced {
            thing: kind.into(),
            name: format!("{kind:?}"),
            size,
            sizes: vec![],
            why: String::new(),
            by: ChosenBy::Assistant,
            urgent: false,
            wish: Wish::default(),
        }
    }

    fn page(things: Vec<HomePlaced>, others: &[HomeKind]) -> HomePage {
        let other = |kind: &HomeKind| HomeOther {
            thing: (*kind).into(),
            name: String::new(),
            passing: false,
            wish: Wish::default(),
        };
        HomePage { things, others: others.iter().map(other).collect(), automatic: true }
    }

    fn kinds(page: &HomePage) -> Vec<HomeKind> {
        page.things.iter().map(|placed| placed.thing.kind).collect()
    }

    use HomeKind::{Day, House, Notice, Photo, Upcoming, Weather};
    use HomeSize::{Background, Large, Medium, Small};

    #[test]
    fn nothing_moves_while_somebody_is_looking() {
        let shown = page(
            vec![placed(Day, Large), placed(Weather, Small), placed(House, Small), placed(Photo, Background)],
            &[Upcoming],
        );
        let urgent = HomePlaced { urgent: true, ..placed(Notice, Medium) };
        let new = page(vec![placed(Upcoming, Medium), placed(Weather, Large), urgent, placed(Day, Large)], &[Photo]);
        let now = meanwhile(&shown, &new);
        // The house has nothing to show any more. The photo was not chosen again, but nothing is wrong with it.
        assert_eq!(kinds(&now), [Day, Notice, Weather, Photo]);
        assert_eq!(now.things[2].size, Small);
        // It comes once.
        assert_eq!(kinds(&meanwhile(&now, &new)), [Day, Notice, Weather, Photo]);
    }

    #[test]
    fn what_somebody_does_by_hand_happens_at_once() {
        let mut it = page(
            vec![placed(Day, Large), placed(Weather, Small), placed(House, Small), placed(Photo, Background)],
            &[],
        );
        obey(&mut it, &House.into(), Wish { place: Some(0), ..Default::default() });
        assert_eq!(kinds(&it), [House, Day, Weather, Photo]);
        obey(&mut it, &House.into(), Wish { place: Some(9), size: Some(Medium), show: None });
        assert_eq!(kinds(&it), [Day, Weather, House, Photo]);
        assert_eq!(it.things[2].size, Medium);
        obey(&mut it, &Photo.into(), Wish { show: Some(false), ..Default::default() });
        assert_eq!(kinds(&it), [Day, Weather, House]);
    }
}
