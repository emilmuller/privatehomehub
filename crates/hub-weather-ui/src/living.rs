//! The sky behind everything else. It moves for as long as somebody can see it, and costs nothing when nobody does.

use std::{cell::RefCell, rc::Rc, time::Duration};

use futures::FutureExt;
use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt, Context, Entity, Subscription, Window, div, px};
use hub_sky::{Glass, Shot, Sky, Weather};
use hub_tasks::Instant;
use hub_ui::{
    live::{Beat, Began, DRIFTING, Good, Live},
    motion::{Moves, USUAL, follow},
};
use hub_views::weather::timestamp;

use crate::look::{Look, pane};

/// While it stands still, for the sun.
const STILL: Duration = Duration::from_secs(60);
/// So many pictures one after the other make the clouds of a still one fine: the first is there soon, and each of the
/// others has so many rounds.
const TO_SETTLE: u32 = 3;
const ROUNDS: u32 = 4;
/// How many times faster than real ones clouds move, because nobody has the patience for real ones.
const HURRY: f32 = 4.;
/// How far they come while somebody goes through an hour, in kilometres for each metre in a second of wind.
const IN_AN_HOUR: f32 = 0.11;
/// How far what is said about now reaches from the left, in points.
const WORDS: f32 = 380.;

pub struct LivingSky {
    look: Look,
    shown: Rc<RefCell<Shown>>,
    live: Entity<Live<Sky>>,
    _begins: Subscription,
}

/// What is in the last picture, and where it goes from there.
struct Shown {
    look: Look,
    /// Follows the wanted one.
    weather: Weather,
    moment: f64,
    drift: [f32; 2],
    to_settle: u32,
    /// How high the glass was when the table came or went, and for how long it has been on its way since then.
    folds: Option<(f32, Duration)>,
    /// Whether a graphics card draws the pictures, and the glass in them. A processor takes too long for a new picture
    /// whenever the glass gets higher or lower, so the window has one of its own then.
    has_card: bool,
}

impl LivingSky {
    pub fn new(look: Look, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (weather, moment) = (look.weather, look.moment);
        let shown = Shown { look, weather, moment, drift: [0.; 2], to_settle: TO_SETTLE, folds: None, has_card: true };
        let shown = Rc::new(RefCell::new(shown));
        let set_up = |card: Option<String>| async move { Sky::new(card.as_deref()) }.boxed();
        let next = shown.clone();
        let direct = move |beat, _: &mut _, _: &mut _| next.borrow_mut().next(beat);
        let live = cx.new(|cx| Live::new(set_up, direct, window, cx).at_full_pace());
        let begins = cx.subscribe(&live, |_, _, _: &Began, cx| cx.notify());
        Self { look, shown, live, _begins: begins }
    }

    /// Shows something else from now on.
    pub fn look(&mut self, look: Look, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.look, look).glass != look.glass && !self.shown.borrow().has_card {
            cx.notify();
        }
        if self.shown.borrow_mut().look(look) {
            self.live.read(cx).wake();
        }
    }
}

impl Shown {
    /// Returns whether a still picture would be wrong from now on.
    fn look(&mut self, look: Look) -> bool {
        let look = if self.has_card { look } else { look.without_glass() };
        if self.look == look {
            return false;
        }
        // Another place is no journey.
        if self.look.place != look.place {
            (self.weather, self.moment) = (look.weather, look.moment);
        }
        if self.look.has_table != look.has_table && self.look.place == look.place {
            self.folds = self.look.glass.map(|(high, ..)| (high.as_f32(), Duration::ZERO));
        }
        // The weather is a little different at every moment. That may not count, or a still sky would never be done.
        let is_only_later = look.weather.looks_like(&self.look.weather)
            && Look { moment: self.look.moment, weather: self.look.weather, ..look } == self.look;
        let is_new = !(is_only_later && (look.moment - self.look.moment).abs() < 90.);
        if is_new {
            self.to_settle = TO_SETTLE;
        }
        self.look = look;
        is_new
    }

    /// What to draw next, and how long that is good for.
    fn next(&mut self, beat: Beat) -> (Shot, Good) {
        let Beat { size, scale, passed, life, moves, has_card, .. } = beat;
        if !has_card {
            self.look = self.look.without_glass();
        }
        self.has_card = has_card;
        let (width, height) = (beat.view.width.as_f32(), beat.view.height.as_f32());
        // Going to another day is one change of the weather, and not all that is in between.
        let follow = if moves { 1. - (-passed * 6.).exp() } else { 1. };
        let way = self.look.moment - self.moment;
        let way = if moves && way.abs() < 7200. { way * f64::from(1. - (-passed * 16.).exp()) } else { way };
        self.moment += way;
        let hours = (way / 3600.) as f32;
        self.weather = self.weather.towards(self.look.weather, follow);
        let mut shot = Shot {
            size,
            scale,
            place: self.look.place,
            moment: timestamp(self.moment),
            weather: self.weather,
            life,
            drift: self.drift,
            horizon: self.look.horizon,
            glass: Glass::default(),
            words: Some([(WORDS * 2. * scale / size.0 as f32).max(0.6), 0.55]),
            rounds: if moves || self.to_settle == TO_SETTLE { 1 } else { ROUNDS },
        };
        if moves {
            let wind = shot.wind();
            let far = passed * 0.001 * HURRY + hours.clamp(-3., 3.) * IN_AN_HOUR;
            self.drift = [self.drift[0] + wind[0] * far, self.drift[1] + wind[1] * far];
            shot.drift = self.drift;
        }
        if let Some((high, aside, round)) = self.look.glass {
            let (mut high, aside) = (high.as_f32(), aside.as_f32());
            self.folds = self.folds.filter(|_| moves).and_then(|(before, since)| {
                let since = since + Duration::from_secs_f32(passed);
                let share = USUAL.share(since);
                high = before + (high - before) * share;
                (share < 1.).then_some((before, since))
            });
            shot.glass = Glass {
                left: aside * scale,
                top: (height - aside - high) * scale,
                right: (width - aside) * scale,
                bottom: (height - aside) * scale,
                round: round.as_f32() * scale,
            };
        }
        let good = if !moves {
            self.to_settle = self.to_settle.saturating_sub(1);
            Good::For(if self.to_settle > 0 { Duration::ZERO } else { STILL })
        } else if self.look.moves || self.folds.is_some() || self.weather.falls() || self.weather.thunder > 0. {
            Good::Never
        } else {
            Good::Moving(DRIFTING)
        };
        (shot, good)
    }
}

impl Render for LivingSky {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let began: Option<Instant> = self.live.read(cx).began();
        let is_new = began.is_none_or(|then| then.elapsed() < Duration::from_secs(1));
        let glass = self.look.glass.filter(|_| began.is_some() && !self.shown.borrow().has_card);
        let glass =
            glass.map(|(high, aside, round)| pane(px(follow("glass", high.as_f32(), USUAL, window, cx)), aside, round));
        let before = is_new.then(|| {
            let air = self.look.drawn();
            match began {
                None => air.into_any_element(),
                Some(_) => air
                    .with_animation("sky", Animation::new(Duration::from_millis(450)), |this, t| this.opacity(1. - t))
                    .into_any_element(),
            }
        });
        div().relative().size_full().child(self.live.clone()).children(glass).children(before)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{point, px, size};

    use super::*;

    #[test]
    fn a_still_sky_is_done_although_time_goes_on() {
        let weather = Weather { low: 0.4, wind: 3., ..Weather::default() };
        let look = Look {
            place: (59.9, 10.7),
            moment: 1_798_286_400.,
            weather,
            moves: false,
            glass: None,
            horizon: 0.8,
            has_table: false,
        };
        let mut shown = Shown {
            look,
            weather,
            moment: look.moment,
            drift: [0.; 2],
            to_settle: TO_SETTLE,
            folds: None,
            has_card: true,
        };
        let beat = Beat {
            view: size(px(800.), px(600.)),
            size: (800, 600),
            scale: 1.,
            passed: 0.2,
            life: 0.,
            lean: point(0., 0.),
            shown_for: 1.,
            moves: false,
            has_card: true,
        };
        let is_later = |shown: &mut Shown, seconds: f32| {
            let weather = Weather { low: 0.4 + seconds / 10_000., ..weather };
            shown.look(Look { moment: look.moment + f64::from(seconds), weather, ..look })
        };
        let pictures = (0..100).take_while(|step| {
            assert!(!is_later(&mut shown, *step as f32 * 0.2));
            shown.next(beat).1 != Good::For(STILL)
        });
        assert_eq!(pictures.count() as u32, TO_SETTLE - 1);
        // An hour later the sun is elsewhere.
        assert!(is_later(&mut shown, 3600.));

        // Without a graphics card, the glass isn't in the picture, so it needs no new one.
        let glass = |high: f32| Look { glass: Some((px(high), px(12.), px(20.))), has_table: high > 400., ..look };
        shown.next(Beat { has_card: false, ..beat });
        shown.look(glass(300.));
        assert!(!shown.look(glass(500.)));
        shown.next(beat);
        assert!(shown.look(glass(300.)) && shown.look(glass(500.)));
    }
}
