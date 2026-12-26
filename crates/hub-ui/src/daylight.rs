//! The sky through a day, as it is where the home is: when it gets light, when it gets dark, and the moon.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    f32::consts::TAU,
    ops::Range,
    rc::Rc,
};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Hsla, PathBuilder, Pixels, Rgba, SharedString, canvas, div, linear_color_stop, linear_gradient,
    point, px, relative, rgb,
};
use jiff::{
    ToSpan,
    civil::{Date, Time},
    tz::TimeZone,
};

use crate::{Place, Sky, home_place};

/// How wide the ribbon is.
const WIDTH: f32 = 6.;

/// One day of sky.
pub struct Daylight {
    /// How high the sun is at every full hour, in degrees, including the midnight at the end.
    sun: [f64; 25],
    pub rise: Option<Time>,
    pub set: Option<Time>,
    pub moon: Moon,
}

#[derive(Clone, Copy)]
pub struct Moon {
    /// 0 is new, 0.5 is full.
    phase: f64,
    /// People in the south see it the other way around.
    turned: bool,
    /// The day of a new, half or full moon.
    pub notable: bool,
}

/// Days that were looked at before. Working one out takes a moment, and a week is drawn many times a second.
#[derive(Default)]
pub struct Days {
    /// Where the home was when they were looked at.
    place: Cell<Option<Place>>,
    /// The same days somewhere else, but by the clocks at home.
    elsewhere: RefCell<HashMap<(Date, [u64; 2]), Rc<Daylight>>>,
    known: RefCell<HashMap<Date, Rc<Daylight>>>,
}

impl Days {
    pub fn on(&self, day: Date, zone: &TimeZone, cx: &App) -> Rc<Daylight> {
        let place = home_place(cx);
        let mut known = self.known.borrow_mut();
        if self.place.replace(place) != place || known.len() > 500 {
            known.clear();
        }
        known.entry(day).or_insert_with(|| Rc::new(Daylight::new(day, zone, place))).clone()
    }

    /// When it is light at `place` during a day here. `zone` is the one here.
    pub fn at(&self, place: Place, day: Date, zone: &TimeZone) -> Rc<Daylight> {
        let mut known = self.elsewhere.borrow_mut();
        if known.len() > 500 {
            known.clear();
        }
        let key = (day, [place.latitude.to_bits(), place.longitude.to_bits()]);
        known.entry(key).or_insert_with(|| Rc::new(Daylight::new(day, zone, Some(place)))).clone()
    }
}

impl Daylight {
    fn new(day: Date, zone: &TimeZone, place: Option<Place>) -> Self {
        let at = |minutes: i64| {
            let shown = day.at(0, 0, 0, 0).saturating_add(minutes.minutes());
            let moment = zone.to_timestamp(shown).unwrap_or_default();
            Sky::at(&moment.to_zoned_datetime(zone.clone()), place)
        };
        let sun: [f64; 25] = std::array::from_fn(|hour| at(hour as i64 * 60).sun_altitude);
        // The upper edge of the sun shows a little before its centre is level with the horizon.
        const EDGE: f64 = -0.83;
        let crossing = |up: bool| {
            let is_up = |altitude: f64| altitude > EDGE;
            let hour = (0..24).find(|hour| is_up(sun[*hour]) != up && is_up(sun[hour + 1]) == up)?;
            let minutes = (0..60).find(|minute| is_up(at(hour as i64 * 60 + minute).sun_altitude) == up).unwrap_or(59);
            Time::new(hour as i8, minutes as i8, 0, 0).ok()
        };
        let noon = at(12 * 60);
        let quarter = |phase: f64| (phase * 4.).floor();
        Self {
            sun,
            rise: crossing(true),
            set: crossing(false),
            moon: Moon {
                phase: noon.moon_phase,
                turned: noon.leftward,
                notable: quarter(at(0).moon_phase) != quarter(at(24 * 60).moon_phase),
            },
        }
    }

    /// 0 while the sun is up, 1 in the dark of night.
    pub fn darkness(&self, hour: usize) -> f32 {
        (1. - (self.sun[hour] + 9.) / 11.).clamp(0., 1.) as f32
    }

    /// The light of the day as a slim ribbon from midnight to midnight, as tall as whatever it is put in, with a small sun
    /// where it rises and where it sets. `told` says a time here the way it is there.
    pub fn ribbon(&self, id: usize, dark: bool, page: Hsla, told: impl Fn(Time) -> String) -> AnyElement {
        let colors: Vec<_> = self.halves(0..24).map(|sun| color(sun, dark)).collect();
        let bands: Vec<_> = colors.windows(2).map(|pair| fade(pair[0], pair[1]).flex_1()).collect();
        let turns = [("Sunrise", self.rise), ("Sunset", self.set)].into_iter().filter_map(|(name, time)| {
            let time = time?;
            let down = (f32::from(time.hour()) + f32::from(time.minute()) / 60.) / 24.;
            let words = SharedString::from(format!("{name} at {}", told(time)));
            let sun = div().size(px(9.)).rounded_full().border(px(1.5)).border_color(page).bg(rgb(if dark {
                0xffc27a
            } else {
                0xf59a4c
            }));
            Some(
                div()
                    .id((name, id))
                    .absolute()
                    .top(relative(down))
                    .left(px(-6.))
                    .mt(px(-9.))
                    .p(px(4.5))
                    .child(sun)
                    .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx)),
            )
        });
        let turns: Vec<_> = turns.collect();
        div().relative().w(px(WIDTH)).h_full().flex().flex_col().children(bands).children(turns).into_any_element()
    }

    /// How high the sun is in these hours, every half hour, because dawn is quick.
    fn halves(&self, hours: Range<usize>) -> impl Iterator<Item = f64> {
        (hours.start * 2..=hours.end * 2).map(|half| {
            let (hour, between) = (half / 2, if half.is_multiple_of(2) { 0. } else { 0.5 });
            self.sun[hour] * (1. - between) + self.sun[(hour + 1).min(24)] * between
        })
    }

    /// The light of these hours from left to right, as wide and as high as whatever it is put in.
    pub fn band(&self, hours: Range<usize>, dark: bool) -> AnyElement {
        across(self.halves(hours).map(|sun| color(sun, dark)).collect())
    }

    /// The same without colours: a line of light that is bright while the sun is up, and faint at night.
    pub fn gleam(&self, hours: Range<usize>, light: Hsla) -> AnyElement {
        const NIGHT: f32 = 0.2;
        const DAY: f32 = 0.62;
        // From the first light on, and all of it once the sun is well above the horizon.
        let share = |sun: f64| ((sun + 6.) / 12.).clamp(0., 1.) as f32;
        across(self.halves(hours).map(|sun| light.opacity(NIGHT + (DAY - NIGHT) * share(sun))).collect())
    }

    /// The night as a shadow over a day, between the same hours.
    pub fn shade(&self, night: Hsla) -> AnyElement {
        let bands: Vec<_> = (0..24)
            .map(|hour| {
                let at = |hour| night.opacity(self.darkness(hour));
                fade(at(hour), at(hour + 1)).flex_1()
            })
            .collect();
        div().absolute().inset_0().flex().flex_col().children(bands).into_any_element()
    }
}

/// Colours beside each other that go over into the next one.
fn across(colors: Vec<Hsla>) -> AnyElement {
    let fade = |from: Hsla, to: Hsla| {
        let color = linear_gradient(90., linear_color_stop(from, 0.), linear_color_stop(to, 1.));
        // A hair wider, so that nothing shines through between two of them. See-through ones would show that.
        let wider = if from.a < 1. { px(0.) } else { px(-0.5) };
        div().h_full().flex_1().mr(wider).bg(color)
    };
    let bands: Vec<_> = colors.windows(2).map(|pair| fade(pair[0], pair[1])).collect();
    div().absolute().inset_0().flex().children(bands).into_any_element()
}

fn fade(top: Hsla, bottom: Hsla) -> gpui_kit::Div {
    div().w_full().bg(linear_gradient(180., linear_color_stop(top, 0.), linear_color_stop(bottom, 1.)))
}

/// The colour of the light for a height of the sun in degrees. Soft, because it is next to what people read.
fn color(sun: f64, dark: bool) -> Hsla {
    const LIGHT: [(f64, u32); 6] =
        [(-12., 0xc3c9ee), (-6., 0xcfc0e6), (-1., 0xf6c3b4), (4., 0xfbe0b0), (14., 0xc9e4f8), (50., 0xb3dbf9)];
    const DARK: [(f64, u32); 6] =
        [(-12., 0x353d73), (-6., 0x574a83), (-1., 0xa56a6c), (4., 0xc79a66), (14., 0x6f9cc6), (50., 0x7db2e2)];
    let colors = if dark { DARK } else { LIGHT };
    let after = colors.iter().position(|(height, _)| sun < *height).unwrap_or(colors.len());
    let (Some(low), Some(high)) = (after.checked_sub(1).map(|i| colors[i]), colors.get(after)) else {
        return rgb(colors[if after == 0 { 0 } else { colors.len() - 1 }].1).into();
    };
    let amount = ((sun - low.0) / (high.0 - low.0)) as f32;
    let (a, b): (Rgba, Rgba) = (rgb(low.1), rgb(high.1));
    let part = |a: f32, b: f32| a + (b - a) * amount;
    Rgba { r: part(a.r, b.r), g: part(a.g, b.g), b: part(a.b, b.b), a: 1. }.into()
}

impl Moon {
    /// The moon as it looks that day.
    pub fn draw(self, size: Pixels, lit: Hsla, unlit: Hsla) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let radius = f32::from(size) / 2.;
                let center = bounds.center();
                let mut shape = |points: Vec<(f32, f32)>, color: Hsla| {
                    let mut path = PathBuilder::fill();
                    for (index, (x, y)) in points.into_iter().enumerate() {
                        let at = center + point(px(x * radius), px(y * radius));
                        if index == 0 { path.move_to(at) } else { path.line_to(at) }
                    }
                    path.close();
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                };
                const STEPS: usize = 40;
                let circle = (0..STEPS).map(|step| (step as f32 / STEPS as f32 * TAU).sin_cos()).collect();
                shape(circle, unlit);
                shape(self.outline(STEPS / 2), lit);
            },
        )
        .flex_none()
        .size(size)
    }

    /// The lit part, in a circle of size 1 around 0,0: down the outer edge, and up along the shadow.
    fn outline(self, steps: usize) -> Vec<(f32, f32)> {
        let side = if (self.phase < 0.5) != self.turned { 1. } else { -1. };
        let bulge = (self.phase as f32 * TAU).cos();
        let half = |step: usize| (step as f32 / steps as f32 * TAU / 2.).sin_cos();
        let outer = (0..=steps).map(&half).map(|(sin, cos)| (side * sin, -cos));
        let inner = (0..=steps).rev().map(half).map(|(sin, cos)| (side * bulge * sin, -cos));
        outer.chain(inner).collect()
    }

    pub fn name(self) -> &'static str {
        if self.notable {
            return ["New moon", "First quarter", "Full moon", "Last quarter"][(self.phase * 4.).round() as usize % 4];
        }
        ["Waxing crescent", "Waxing moon", "Waning moon", "Waning crescent"][(self.phase * 4.) as usize % 4]
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn day(day: Date, zone: &str) -> Daylight {
        Daylight::new(day, &TimeZone::get(zone).unwrap(), None)
    }

    #[test]
    fn knows_when_it_gets_light() {
        // Published for Paris: 08:41 to 16:56.
        let paris = day(date(2026, 12, 22), "Europe/Paris");
        let near = |time: Option<Time>, hour: i32, minute: i32| {
            let time = time.unwrap();
            let off = i32::from(time.hour()) * 60 + i32::from(time.minute()) - hour * 60 - minute;
            assert!(off.abs() <= 4, "{time}");
        };
        near(paris.rise, 8, 41);
        near(paris.set, 16, 56);
        assert_eq!(paris.darkness(0), 1.);
        assert_eq!(paris.darkness(12), 0.);
    }

    #[test]
    fn the_sun_can_stay_away_or_up() {
        let winter = day(date(2026, 12, 22), "Arctic/Longyearbyen");
        let summer = day(date(2026, 6, 21), "Arctic/Longyearbyen");
        assert!(winter.rise.is_none() && summer.set.is_none());
    }

    #[test]
    fn the_lit_side_depends_on_where_you_are() {
        let lit = |zone| day(date(2026, 12, 16), zone).moon.outline(8).iter().map(|(x, _)| x).sum::<f32>();
        assert!(lit("Europe/Paris") > 0. && lit("Australia/Sydney") < 0.);
    }
}
