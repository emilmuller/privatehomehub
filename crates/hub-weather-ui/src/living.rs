//! The sky behind everything else. It moves for as long as somebody can see it, and costs nothing when nobody does.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use futures::FutureExt;
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, Context, Entity, Pixels, Rgba, Subscription, Window, div, linear_color_stop,
    linear_gradient, px,
};
use hub_dates::sun_height;
use hub_sky::{Glass, Shot, Sky, Weather};
use hub_ui::live::{Beat, Began, DRIFTING, Good, Live};
use hub_views::weather::timestamp;

/// While it stands still, for the sun.
const STILL: Duration = Duration::from_secs(60);
/// So many pictures one after the other make the clouds of a still one fine.
const TO_SETTLE: u32 = 10;
/// How many times faster than real ones clouds move, because nobody has the patience for real ones.
const HURRY: f32 = 4.;
/// How far they come while somebody goes through an hour, in kilometres for each metre in a second of wind.
const IN_AN_HOUR: f32 = 0.11;

/// How long the glass takes to make room for the table.
pub const UNFOLDS: Duration = Duration::from_millis(220);
/// The distance of the glass from the sides of the sky.
pub const ASIDE_GLASS: Pixels = px(12.);

/// What to show.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub place: (f64, f64),
    /// In seconds since 1970.
    pub moment: f64,
    pub weather: Weather,
    /// Somebody goes through time.
    pub moves: bool,
    /// The height of the glass at the bottom, its distance from the sides, and how round it is.
    pub glass: Option<(Pixels, Pixels, Pixels)>,
    /// How far down the horizon is, from 0 to 1.
    pub horizon: f32,
    /// The glass holds the table, and takes nearly all of the window.
    pub has_table: bool,
}

pub struct LivingSky {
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
    /// How high the glass was when the table came or went, and for how many seconds it has been on its way since then.
    folds: Option<(f32, f32)>,
}

impl LivingSky {
    pub fn new(look: Look, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (weather, moment) = (look.weather, look.moment);
        let shown = Shown { look, weather, moment, drift: [0.; 2], to_settle: TO_SETTLE, folds: None };
        let shown = Rc::new(RefCell::new(shown));
        let set_up = |card: Option<String>| async move { Sky::new(card.as_deref()) }.boxed();
        let next = shown.clone();
        let direct = move |beat, _: &mut _, _: &mut _| next.borrow_mut().next(beat);
        let live = cx.new(|cx| Live::new(set_up, direct, window, cx).at_full_pace());
        let begins = cx.subscribe(&live, |_, _, _: &Began, cx| cx.notify());
        Self { shown, live, _begins: begins }
    }

    /// Shows something else from now on.
    pub fn look(&mut self, look: Look, cx: &Context<Self>) {
        if self.shown.borrow_mut().look(look) {
            self.live.read(cx).wake();
        }
    }
}

impl Shown {
    /// Returns whether a still picture would be wrong from now on.
    fn look(&mut self, look: Look) -> bool {
        if self.look == look {
            return false;
        }
        // Another place is no journey.
        if self.look.place != look.place {
            (self.weather, self.moment) = (look.weather, look.moment);
        }
        if self.look.has_table != look.has_table && self.look.place == look.place {
            self.folds = self.look.glass.map(|(high, ..)| (high.as_f32(), 0.));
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
        let Beat { size, scale, passed, life, moves, .. } = beat;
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
            words: Some([0.6, 0.55]),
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
                let since = since + passed;
                let far = (since / UNFOLDS.as_secs_f32()).min(1.);
                high = before + (high - before) * (1. - (1. - far).powi(3));
                (far < 1.).then_some((before, since))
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

    /// About what the sky looks like, for the moment before there is a picture and for computers that cannot draw one.
    fn air(&self) -> [Rgba; 2] {
        // The height of the sun, the top of the sky and its lower end.
        const AIR: [(f64, u32, u32); 6] = [
            (-14., 0x0a1024, 0x1d2742),
            (-6., 0x24366b, 0x55618f),
            (-1., 0x4a5b98, 0xd9a08e),
            (6., 0x4d72b0, 0xdcc3a6),
            (20., 0x4a78b8, 0xa9c8e2),
            (60., 0x4376b8, 0x9cc4e6),
        ];
        let height = sun_height(timestamp(self.look.moment), self.look.place.0, self.look.place.1);
        let at = AIR.partition_point(|(from, ..)| *from < height).clamp(1, AIR.len() - 1);
        let ((from, top, low), (to, next_top, next_low)) = (AIR[at - 1], AIR[at]);
        let far = ((height - from) / (to - from)).clamp(0., 1.) as f32;
        let closed = self.look.weather.low.max(self.look.weather.fog);
        [(top, next_top), (low, next_low)].map(|(a, b)| {
            let clear = mix(gpui_kit::rgb(a), gpui_kit::rgb(b), far);
            let light = (clear.r + clear.g + clear.b) / 3. * 0.85;
            let grey = Rgba { r: light * 0.94, g: light, b: light * 1.07, a: 1. };
            mix(clear, grey, closed.powi(2))
        })
    }
}

fn mix(a: Rgba, b: Rgba, far: f32) -> Rgba {
    let mix = |a: f32, b: f32| a + (b - a) * far;
    Rgba { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: 1. }
}

impl Render for LivingSky {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let began: Option<Instant> = self.live.read(cx).began();
        let is_new = began.is_none_or(|then| then.elapsed() < Duration::from_secs(1));
        let before = is_new.then(|| {
            let shown = self.shown.borrow();
            let ([top, low], look) = (shown.air(), shown.look);
            let air = div()
                .absolute()
                .inset_0()
                .bg(linear_gradient(180., linear_color_stop(top, 0.), linear_color_stop(low, 0.9)))
                .children(look.glass.map(|(high, aside, round)| {
                    let glass = div().absolute().left(aside).right(aside).bottom(aside).h(high).rounded(round);
                    glass.bg(gpui_kit::black().opacity(0.5))
                }));
            match began {
                None => air.into_any_element(),
                Some(_) => air
                    .with_animation("sky", Animation::new(Duration::from_millis(450)), |this, t| this.opacity(1. - t))
                    .into_any_element(),
            }
        });
        div().relative().size_full().child(self.live.clone()).children(before)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{point, size};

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
        let mut shown = Shown { look, weather, moment: look.moment, drift: [0.; 2], to_settle: TO_SETTLE, folds: None };
        let beat = Beat {
            view: size(px(800.), px(600.)),
            size: (800, 600),
            scale: 1.,
            passed: 0.2,
            life: 0.,
            lean: point(0., 0.),
            shown_for: 1.,
            moves: false,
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
    }
}
