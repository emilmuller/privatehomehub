//! What is on Home right now. The hub chooses it, see `hub-front`.
//!
//! Nothing moves while somebody looks at it. What the hub chose in the meantime waits until they look away, unless it is
//! urgent, or they decided something by hand, here or in the settings. Only what is no longer true goes at once, and comes
//! back if it is again.

use std::time::{Duration, Instant};

use gpui_kit::{App, Context, Entity, Task};
use hub_app::{Account, can_undo, did_not_work, gone, keep, on_any_change, online};
use hub_client::{
    Error, Session,
    protocol::front::{ChosenBy, HomeKind, HomePage, HomePlaced, HomeSize, HomeThing, HomeWish, Wish},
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
            gone: Vec::new(),
            is_open: false,
            touched: Instant::now(),
            changed: 0,
            anew: false,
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
        let mut new = vec![HomeWish { thing: thing.clone(), wish }];
        let mut old = vec![HomeWish { thing: thing.clone(), wish: before }];
        if let Some(mut page) = self.shown.clone() {
            obey(&mut page, &thing, wish);
            for (thing, before, wish) in moved_along(&mut page, &thing) {
                old.push(HomeWish { thing: thing.clone(), wish: before });
                new.push(HomeWish { thing, wish });
            }
            self.show(page, true, cx);
        }
        self.next = None;
        self.changed = self.asked;
        let session = Account::session(cx);
        let answer = online(cx, want_all(session, new));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let load = this.update(cx, |this, cx| {
                match answer {
                    Ok(()) => {
                        let back = move |session| want_all(session, old);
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

async fn want_all(session: Session, wishes: Vec<HomeWish>) -> Result<(), Error> {
    for wish in &wishes {
        session.want_on_home(wish).await?;
    }
    Ok(())
}

/// What somebody put in its place earlier, and what has another number there now because of this one: what they wanted
/// of it, and what they want. Without that, it would push the others around once the hub puts the page together.
fn moved_along(page: &mut HomePage, moved: &HomeThing) -> Vec<(HomeThing, Wish, Wish)> {
    let numbered = page.things.iter_mut().enumerate();
    let others = numbered
        .filter(|(at, placed)| placed.thing != *moved && placed.wish.place.is_some_and(|place| place as usize != *at));
    let change = |(at, placed): (usize, &mut HomePlaced)| {
        let before = placed.wish;
        placed.wish.place = Some(at as u32);
        (placed.thing.clone(), before, placed.wish)
    };
    others.map(change).collect()
}

/// What changes while somebody is looking: what is no longer there goes, and what cannot wait comes, or what they have just
/// asked for, or what was `gone` and is there again. Everything else keeps its place and its size, unless somebody decided
/// otherwise, such as with "Undo".
fn meanwhile(shown: &HomePage, gone: &[(usize, HomePlaced)], new: &HomePage) -> HomePage {
    let now = |placed: &HomePlaced| {
        if let Some(now) = new.things.iter().find(|now| now.thing == placed.thing) {
            let size = if now.wish == placed.wish { placed.size } else { now.size };
            return Some(HomePlaced { size, ..now.clone() });
        }
        let other = new.others.iter().find(|other| other.thing == placed.thing)?;
        (other.wish.show != Some(false)).then(|| placed.clone())
    };
    let mut things: Vec<HomePlaced> = shown.things.iter().filter_map(now).collect();
    // The last one that went knows best where it was.
    for (at, back) in gone.iter().rev().filter_map(|(at, placed)| Some((*at, now(placed)?))) {
        // Another one can be behind the others by now.
        if back.size != HomeSize::Background || in_front(&things) == things.len() {
            things.insert(at.min(things.len()), back);
        }
    }
    for (at, placed) in new.things.iter().enumerate() {
        let before = shown.things.iter().find(|before| before.thing == placed.thing);
        if before.is_some_and(|before| before.wish.place != placed.wish.place) {
            put(&mut things, &placed.thing, at);
        }
    }
    // Such as a theme that they chose in another window.
    for (at, placed) in new.things.iter().enumerate().filter(|(_, placed)| placed.wish.show == Some(true)) {
        let before = shown.others.iter().find(|other| other.thing == placed.thing);
        let is_there = things.iter().any(|there| there.thing == placed.thing);
        if is_there || before.is_none_or(|before| before.wish.show == Some(true)) {
            continue;
        }
        let last = in_front(&things);
        if placed.size == HomeSize::Background {
            things.truncate(last);
            things.push(placed.clone());
        } else {
            things.insert(at.min(last), placed.clone());
        }
    }
    let is_new = |placed: &&HomePlaced| placed.urgent && things.iter().all(|there| there.thing != placed.thing);
    // Only what is dangerous takes the whole width, above the welcome. Whatever else is urgent stands beside that.
    let (above, beside): (Vec<HomePlaced>, Vec<HomePlaced>) =
        new.things.iter().filter(is_new).cloned().partition(|placed| placed.size == HomeSize::Large);
    let is_first = |placed: &&HomePlaced| placed.thing.kind == HomeKind::Day || placed.urgent;
    let first = things.iter().take_while(is_first).count();
    things.splice(first..first, beside);
    things.splice(0..0, above);
    HomePage { things, others: new.others.clone(), automatic: new.automatic }
}

/// Why it is there, in one sentence.
pub fn why(placed: &HomePlaced) -> &str {
    match (placed.by, placed.wish.show) {
        (_, Some(true)) => "You always show this on Home",
        (ChosenBy::Person, _) => "You chose this for Home",
        _ if placed.why.is_empty() => &placed.name,
        _ => &placed.why,
    }
}

/// The same, with who chose it in a line of its own.
pub fn why_and_who(placed: &HomePlaced) -> String {
    let who = match placed.by {
        _ if placed.wish.show == Some(true) => "",
        ChosenBy::Person => "",
        ChosenBy::Assistant => "\nChosen by the assistant",
        ChosenBy::Rules => "\nChosen automatically, without AI",
    };
    format!("{}{who}", why(placed))
}

/// Tells the hub what somebody opened, which helps it to choose.
pub fn opened(key: &str, cx: &App) {
    let Some(thing) = HomeThing::of_page(key) else { return };
    let session = Account::session(cx);
    online(cx, async move { session.opened_on_home(&thing).await }).detach();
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
            why: String::new(),
            passing: false,
            wish: Wish::default(),
        };
        HomePage { things, others: others.iter().map(other).collect(), automatic: true }
    }

    fn kinds(page: &HomePage) -> Vec<HomeKind> {
        page.things.iter().map(|placed| placed.thing.kind).collect()
    }

    use HomeKind::{Day, House, Notice, Photo, Theme, Upcoming, Weather};
    use HomeSize::{Background, Large, Medium, Small};

    #[test]
    fn nothing_moves_while_somebody_is_looking() {
        let shown = page(
            vec![placed(Day, Large), placed(Weather, Small), placed(House, Small), placed(Photo, Background)],
            &[Upcoming],
        );
        let urgent = HomePlaced { urgent: true, ..placed(Notice, Medium) };
        let new = page(vec![placed(Upcoming, Medium), placed(Weather, Large), urgent, placed(Day, Large)], &[Photo]);
        let now = meanwhile(&shown, &[], &new);
        // The house has nothing to show any more. The photo was not chosen again, but nothing is wrong with it.
        assert_eq!(kinds(&now), [Day, Notice, Weather, Photo]);
        assert_eq!(now.things[2].size, Small);
        // It comes once.
        assert_eq!(kinds(&meanwhile(&now, &[], &new)), [Day, Notice, Weather, Photo]);
        let danger = HomePlaced { urgent: true, thing: HomeThing::new(Notice, "smoke"), ..placed(Notice, Large) };
        let now = meanwhile(&now, &[], &page(vec![danger.clone()], &[Day, Weather, Photo]));
        assert_eq!(kinds(&now), [Notice, Day, Weather, Photo]);
        assert_eq!(now.things[0], danger);
    }

    #[test]
    fn what_somebody_put_in_its_place_keeps_its_neighbors() {
        let mut shown = page(vec![placed(Day, Large), placed(House, Small), placed(Weather, Small)], &[]);
        shown.things[2].wish.place = Some(2);
        let wish = |place| Wish { place: Some(place), ..Wish::default() };
        obey(&mut shown, &House.into(), wish(2));
        assert_eq!(kinds(&shown), [Day, Weather, House]);
        assert_eq!(moved_along(&mut shown, &House.into()), [(Weather.into(), wish(2), wish(1))]);
        assert_eq!(moved_along(&mut shown, &House.into()), []);
    }

    #[test]
    fn undo_counts_at_once() {
        let mut shown = page(vec![placed(House, Medium), placed(Day, Large), placed(Weather, Small)], &[]);
        shown.things[0].wish = Wish { place: Some(0), size: Some(Medium), show: None };
        let new = page(vec![placed(Day, Large), placed(Weather, Medium), placed(House, Small)], &[]);
        let now = meanwhile(&shown, &[], &new);
        assert_eq!(kinds(&now), [Day, Weather, House]);
        assert_eq!((now.things[1].size, now.things[2].size), (Small, Small));
    }

    #[test]
    fn what_somebody_asks_for_elsewhere_comes_at_once() {
        let shown = page(vec![placed(Day, Large), placed(House, Small), placed(Photo, Background)], &[Theme, Weather]);
        let always =
            |kind, size| HomePlaced { wish: Wish { show: Some(true), ..Default::default() }, ..placed(kind, size) };
        let theme = always(Theme, Background);
        let new = page(vec![placed(Day, Large), theme.clone()], &[House, Photo, Weather]);
        let now = meanwhile(&shown, &[], &new);
        assert_eq!(kinds(&now), [Day, House, Theme]);
        let new = page(vec![placed(Day, Large), always(Weather, Small), theme], &[House, Photo]);
        let now = meanwhile(&now, &[(2, placed(Photo, Background))], &new);
        assert_eq!(kinds(&now), [Day, Weather, House, Theme]);
    }

    #[test]
    fn what_was_gone_comes_back_where_it_was() {
        let shown = page(vec![placed(Day, Large), placed(House, Small), placed(Photo, Background)], &[]);
        let gone = [(1, placed(Weather, Small)), (2, placed(Upcoming, Medium))];
        // It is there again, whether the hub would choose it now or not.
        let new = page(vec![placed(Day, Large), placed(Upcoming, Large)], &[House, Weather, Photo]);
        let now = meanwhile(&shown, &gone, &new);
        assert_eq!(kinds(&now), [Day, Weather, House, Upcoming, Photo]);
        assert_eq!(now.things[3].size, Medium);
        // It is not if somebody hid it.
        let mut new = page(vec![placed(Day, Large)], &[House, Weather, Photo]);
        new.others[1].wish.show = Some(false);
        assert_eq!(kinds(&meanwhile(&shown, &gone, &new)), [Day, House, Photo]);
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
