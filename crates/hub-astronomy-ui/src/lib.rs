//! A picture of the sky as somebody sees it who goes outside: the horizon with its directions, the stars with their
//! figures, the planets and the moon. It turns towards what there is to see, and a slider moves it through the night.

mod light;
mod paint;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, Hsla, SharedString, Window, canvas, div, linear_color_stop, linear_gradient,
    px, relative, rgb, white,
};
use hub_astronomy::{
    Body, Direction, Lens, Named, Place, Point, Position, Room, Target, View, compass, figures, half_width,
    named_stars, stars, where_to_look,
};
use hub_client::protocol::sky::SkyScene;
use hub_ui::{ActiveStyle, Slider, Style, StyledText, region};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};

use light::Light;
use paint::{Disc, Dot, Shape};

const HEIGHT: f32 = 236.;
/// Under it is the ground.
const GROUND: f64 = 202.;
/// Farther to the side is outside of the picture, however wide it is.
const SIDE: f64 = 420.;
/// So far to each side there are names. That much of the picture there is in the smallest window.
const NAMED: f64 = 184.;
/// An average letter of the small text.
const LETTER: f64 = 6.7;
/// Fainter stars than this are only crowded in a small picture.
const FAINTEST: f64 = 4.7;
const CLOSE_UP: f32 = 96.;
const CLOSE_UP_EDGE: f32 = 10.;

pub struct SkyPicture {
    place: Place,
    shows: Vec<Target>,
    from: Timestamp,
    until: Timestamp,
    at: Timestamp,
    /// They hardly move in a night, and take a while to work out.
    planets: Vec<(Body, Position)>,
    stars: Vec<(Point, Dot)>,
    names: Vec<(&'static str, Point)>,
    figures: Vec<(&'static str, Point, Vec<Vec<Point>>)>,
    /// The colors of the night, for the slider.
    colors: Vec<Hsla>,
}

/// Everything at one moment.
struct Now<'a> {
    view: &'a View,
    lens: Lens,
    /// Where the picture turns to.
    main: Direction,
    light: Light,
    sun: (Position, Direction),
    moon: (Position, Direction),
}

impl Now<'_> {
    /// Where something is in the picture, or close enough to its edge to be seen.
    fn place(&self, at: Direction) -> Option<(f64, f64)> {
        self.lens.place(at).filter(is_in)
    }

    fn moon(&self) -> Disc {
        Disc::moon(self.view, self.moon, self.sun, &self.lens)
    }

    fn sun(&self, dark: Hsla) -> Disc {
        Disc::sun(self.sun, self.moon, dark, &self.lens)
    }
}

fn is_in((x, y): &(f64, f64)) -> bool {
    x.abs() < SIDE && *y > -20. && *y < GROUND + 20.
}

impl SkyPicture {
    pub fn new(scene: &SkyScene) -> Self {
        let zone = TimeZone::get(&scene.time_zone).unwrap_or(TimeZone::UTC);
        let place = Place { latitude: scene.latitude, longitude: scene.longitude, zone, region: region().clone() };
        // A little more on both sides, to see it come and go.
        let around = SignedDuration::from_mins(30);
        let (from, until) = (scene.from - around, scene.until + around);
        let best = place.view(scene.best);
        let now = |point| best.moment.precessed(point);
        let length = until.duration_since(from).as_secs_f64();
        let colors = (0..=24).map(|step| {
            let at = from + SignedDuration::from_secs_f64(length * f64::from(step) / 24.);
            Light::at(place.view(at).sun()).low
        });
        Self {
            shows: scene.shows.iter().copied().map(Target::from).collect(),
            from,
            until,
            at: scene.best,
            planets: Body::PLANETS.iter().map(|planet| (*planet, best.moment.position(*planet))).collect(),
            stars: stars(FAINTEST).map(|star| (now(star.at), Dot::of(star))).collect(),
            names: named_stars().iter().map(|star| (star.name, now(star.at))).collect(),
            figures: figures()
                .iter()
                .map(|figure| {
                    let lines = figure.lines.iter().map(|line| line.iter().copied().map(now).collect()).collect();
                    (figure.name, now(figure.at), lines)
                })
                .collect(),
            colors: colors.collect(),
            place,
        }
    }

    fn share(&self) -> f32 {
        let all = self.until.duration_since(self.from).as_secs_f64().max(1.);
        (self.at.duration_since(self.from).as_secs_f64() / all) as f32
    }

    fn go_to(&mut self, share: f32, cx: &mut Context<Self>) {
        let all = self.until.duration_since(self.from).as_secs_f64();
        self.at = self.from + SignedDuration::from_secs_f64(all * f64::from(share));
        cx.notify();
    }

    fn position(&self, view: &View, body: Body) -> Position {
        match self.planets.iter().find(|(planet, _)| *planet == body) {
            Some((_, position)) => view.from_here(*position),
            None => view.position(body),
        }
    }

    /// Where the first thing stands that there is to see.
    fn main(&self, view: &View) -> Direction {
        view.direction(match self.shows[0] {
            Target::Body(body) => self.position(view, body).at,
            Target::Radiant(point) => point,
        })
    }

    fn is_eclipse(&self) -> bool {
        self.shows == [Target::Body(Body::Sun)]
    }

    fn now<'a>(&self, view: &'a View) -> Now<'a> {
        let [sun, moon] = [Body::Sun, Body::Moon].map(|body| {
            let position = view.position(body);
            (position, view.direction(position.at))
        });
        let height = if self.is_eclipse() { light::during_eclipse(sun.1.height, sun.0, moon.0) } else { sun.1.height };
        let main = self.main(view);
        Now { view, lens: Lens::on(main, GROUND), main, light: Light::at(height), sun, moon }
    }

    fn picture(&self, view: &View, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let now = self.now(view);
        let mut shapes = self.stars(&now);
        let bright = self.bodies(&now, &mut shapes);
        let close_up = self.close_up(&now);
        let corner = if close_up.is_some() { f64::from(CLOSE_UP + CLOSE_UP_EDGE) + 6. } else { 0. };
        let names = Room { half: NAMED, letter: LETTER, corner }.arrange(bright, self.faint(&now));
        let horizon = |azimuth| now.lens.place(Direction { azimuth, height: 0. });
        let ground: Vec<_> =
            (0..=40).filter_map(|step| horizon(now.main.azimuth - 100. + 5. * f64::from(step))).collect();
        let ways = (0..8).filter_map(|step| {
            let azimuth = f64::from(step) * 45.;
            let ((x, y), name) = (horizon(azimuth)?, compass(azimuth));
            let is_whole = x.abs() + name.len() as f64 * LETTER / 2. < NAMED;
            is_whole.then(|| draw_way(name, step % 2 == 0, (x, y.max(GROUND)), &style))
        });
        let ways: Vec<_> = ways.collect();
        let fade = |from: Hsla, to: Hsla| linear_gradient(180., linear_color_stop(from, 0.), linear_color_stop(to, 1.));
        let light = now.light;
        div()
            .relative()
            .w_full()
            .h(px(HEIGHT))
            .rounded(style.metrics.card_radius)
            .overflow_hidden()
            .child(div().absolute().top_0().w_full().h(px(HEIGHT * 0.5)).bg(fade(light.top, light.middle)))
            .child(div().absolute().bottom_0().w_full().h(px(HEIGHT * 0.5)).bg(fade(light.middle, light.low)))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        for shape in &shapes {
                            shape.paint(bounds, window);
                        }
                        paint::ground(bounds, &ground, light.ground, window);
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(names.into_iter().map(|named| draw_name(named, &style)))
            .children(ways)
            .children(close_up)
            .into_any_element()
    }

    /// The stars, and the lines between those of a figure.
    fn stars(&self, now: &Now) -> Vec<Shape> {
        let light = now.light.stars();
        if light == 0. {
            return Vec::new();
        }
        let mut shapes = Vec::new();
        for line in self.figures.iter().flat_map(|(_, _, lines)| lines) {
            let points: Vec<_> = line.iter().map(|point| now.lens.place(now.view.direction(*point))).collect();
            if points.iter().flatten().any(is_in) {
                shapes.extend(points.windows(2).filter_map(|pair| {
                    Some(Shape::Line { from: pair[0]?, to: pair[1]?, color: white().opacity(0.17 * light) })
                }));
            }
        }
        shapes.extend(self.stars.iter().filter_map(|(point, dot)| {
            let at = now.view.direction(*point);
            // Close to the horizon there is more air in the way.
            let clear = (0.35 + at.height as f32 / 14.).clamp(0., 1.);
            let place = now.place(at).filter(|_| at.height > -1.)?;
            Some(Shape::Dot { at: place, dot: dot.dimmed(light * clear) })
        }));
        shapes
    }

    /// Draws the planets, the moon and the sun, and says what they are called.
    fn bodies(&self, now: &Now, shapes: &mut Vec<Shape>) -> Vec<Named> {
        let mut names = Vec::new();
        let stars = now.light.stars();
        let is_shown = |body| self.shows.contains(&Target::Body(body));
        // Close together, the names of the others would only be in the way.
        if !self.is_eclipse()
            && now.moon.1.height > -1.5
            && let Some(at) = now.place(now.moon.1)
        {
            shapes.push(Shape::Disc { at, radius: 8., disc: now.moon() });
            names.push(Named { is_main: is_shown(Body::Moon), gap: 14., ..Named::new("Moon", at) });
        }
        for (body, _) in &self.planets {
            let position = self.position(now.view, *body);
            let direction = now.view.direction(position.at);
            let shows = is_shown(*body);
            if direction.height < 0. || (stars <= 0.25 && !shows) || is_behind(position, now.moon.0) {
                continue;
            }
            if let Some(at) = now.place(direction) {
                shapes.push(Shape::Dot { at, dot: Dot::planet(*body).dimmed(if shows { 1. } else { stars }) });
                names.push(Named { is_main: shows, ..Named::new(body.name(), at) });
            }
        }
        for target in &self.shows {
            if let Target::Radiant(point) = target
                && let Some(at) = now.place(now.view.direction(*point))
            {
                shapes.push(Shape::Shower { at, light: stars.max(0.3) });
            }
        }
        if now.sun.1.height > -1.5
            && let Some(at) = now.place(now.sun.1)
        {
            let disc = if self.is_eclipse() { now.sun(now.light.middle) } else { Disc::bare_sun() };
            shapes.push(Shape::Disc { at, radius: 13., disc });
        }
        names
    }

    /// The names of stars and figures, once it is dark enough for them.
    fn faint(&self, now: &Now) -> Vec<Named> {
        if now.light.stars() <= 0.5 {
            return Vec::new();
        }
        let names = self.names.iter().map(|(name, at)| (*name, *at));
        let figures = self.figures.iter().map(|(name, at, _)| (*name, *at));
        let seen = names.chain(figures).filter_map(|(words, at)| {
            let at = now.view.direction(at);
            let place = now.place(at).filter(|(_, y)| at.height > 4. && *y > 10.)?;
            Some(Named::new(words, place))
        });
        seen.collect()
    }

    /// The same through binoculars, for what is too small to see in the whole sky.
    fn close_up(&self, now: &Now) -> Option<AnyElement> {
        let (view, main) = (now.view, now.main);
        let bodies = self.shows.iter().filter_map(|target| match target {
            Target::Body(body) => Some((*body, self.position(view, *body))),
            Target::Radiant(_) => None,
        });
        let bodies: Vec<_> = bodies.collect();
        let (first, position) = *bodies.first()?;
        let is_eclipse = bodies.len() == 1 && (first == Body::Sun || Disc::is_in_shadow(view));
        if main.height < 0. || (bodies.len() < 2 && !is_eclipse) {
            return None;
        }
        // How far each is from the first one, in radians.
        let places = bodies.iter().map(|(body, other)| {
            let far = position.at.apart(other.at);
            let (x, y) = if far < 1e-9 { (0., 0.) } else { paint::turned(&now.lens, main, view.direction(other.at)) };
            let wide = if *body == Body::Sun || *body == Body::Moon { half_width(*body, other.distance) } else { 0. };
            (*body, (x * far, y * far), wide)
        });
        let places: Vec<_> = places.collect();
        let middle = |of: fn(&(f64, f64)) -> f64| {
            let all = places.iter().map(|(_, at, _)| of(at));
            (all.clone().fold(f64::MAX, f64::min) + all.fold(f64::MIN, f64::max)) / 2.
        };
        let (left, up) = (middle(|at| at.0), middle(|at| at.1));
        let far = places.iter().map(|(_, (x, y), wide)| (x - left).hypot(y - up) + wide).fold(0., f64::max);
        let half = f64::from(CLOSE_UP) / 2.;
        let scale = half * if is_eclipse { 0.62 } else { 0.76 } / far.max(0.004);

        // The sun as it looks through eclipse glasses, which let nothing else through. Nobody needs them for as long as
        // the moon covers all of it.
        let is_glaring = first == Body::Sun && !is_behind(position, now.moon.0);
        let background = if is_glaring { rgb(0x07080d).into() } else { now.light.middle };
        let is_seen = |body: Body, at: Position| matches!(body, Body::Sun | Body::Moon) || !is_behind(at, now.moon.0);
        let seen = places.iter().zip(&bodies).filter(|(_, (body, at))| is_seen(*body, *at));
        let shapes = seen.map(|((body, (x, y), wide), _)| {
            let at = ((x - left) * scale, half + (y - up) * scale);
            let radius = wide * scale;
            match body {
                Body::Sun => Shape::Disc { at, radius, disc: now.sun(background) },
                Body::Moon => Shape::Disc { at, radius, disc: now.moon() },
                planet => Shape::Dot { at, dot: Dot::planet(*planet) },
            }
        });
        let shapes: Vec<_> = shapes.collect();
        Some(
            div()
                .absolute()
                .top(px(CLOSE_UP_EDGE))
                .right(px(CLOSE_UP_EDGE))
                .size(px(CLOSE_UP))
                .rounded_full()
                .overflow_hidden()
                .border_1()
                .border_color(white().opacity(0.4))
                .bg(background)
                .shadow_md()
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            for shape in &shapes {
                                shape.paint(bounds, window);
                            }
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
        )
    }
}

/// One of the directions under the horizon.
fn draw_way(name: &str, is_main: bool, (x, y): (f64, f64), style: &Style) -> Div {
    div()
        .absolute()
        .left(relative(0.5))
        .ml(px(x as f32 - 50.))
        .top(px(y as f32 + 9.))
        .w(px(100.))
        .text_center()
        .text_caption(style)
        .text_color(white().opacity(if is_main { 0.95 } else { 0.7 }))
        .when(is_main, |this| this.font_weight(FontWeight::SEMIBOLD))
        .child(hub_words::capital(name))
}

fn draw_name(named: Named, style: &Style) -> Div {
    let Named { words, x, y, is_main, gap, is_left } = named;
    div()
        .absolute()
        .map(|this| match is_left {
            true => this.right(relative(0.5)).mr(px((gap - x) as f32)),
            false => this.left(relative(0.5)).ml(px((x + gap) as f32)),
        })
        .top(px(y as f32 - 8.))
        .text_caption(style)
        .whitespace_nowrap()
        .text_color(white().opacity(if is_main { 1. } else { 0.62 }))
        .when(is_main, |this| this.font_weight(FontWeight::SEMIBOLD))
        .child(words)
}

/// Whether the moon is in front of something.
fn is_behind(position: Position, moon: Position) -> bool {
    position.distance > moon.distance && position.at.apart(moon.at) < half_width(Body::Moon, moon.distance)
}

impl Render for SkyPicture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.place.view(self.at);
        let main = self.main(&view);
        let way =
            if main.height > -0.6 { hub_words::capital(&where_to_look(main)) } else { "Below the horizon".into() };
        let time = SharedString::from(region().time(self.place.zone.to_datetime(self.at).time()));
        let this = cx.weak_entity();
        let slider = Slider::new("night", way, self.share(), move |share, _, cx| {
            let _ = this.update(cx, |this, cx| this.go_to(share, cx));
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.picture(&view, cx))
            .child(slider.words(time).between(self.colors.clone()))
    }
}
