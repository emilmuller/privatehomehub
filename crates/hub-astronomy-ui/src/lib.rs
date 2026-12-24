//! A picture of the sky as somebody sees it who goes outside: the horizon with its directions, the stars with their
//! figures, the planets and the moon. It turns towards what there is to see, and a slider moves it through the night.

mod light;
mod paint;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, FontWeight, Hsla, SharedString, Window, canvas, div, linear_color_stop, linear_gradient, px,
    relative, rgb, white,
};
use hub_astronomy::{
    Body, Direction, Lens, Place, Point, Position, Target, View, compass, figures, half_width, named_stars, stars,
    where_to_look,
};
use hub_client::protocol::sky::SkyScene;
use hub_ui::{ActiveStyle, Slider, StyledText, region};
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

/// Something with a name in the picture.
struct Label {
    words: &'static str,
    x: f64,
    y: f64,
    is_main: bool,
    /// How far it is from the middle of the thing.
    gap: f64,
    /// On the left of it instead of the right.
    is_left: bool,
}

impl Label {
    fn new(words: &'static str, (x, y): (f64, f64)) -> Self {
        Self { words, x, y, is_main: false, gap: 9., is_left: false }
    }

    /// From where to where it goes.
    fn sides(&self) -> (f64, f64) {
        let long = self.words.len() as f64 * LETTER;
        if self.is_left {
            (self.x - self.gap - long, self.x - self.gap)
        } else {
            (self.x + self.gap, self.x + self.gap + long)
        }
    }

    /// Whether all of it is in the picture, and not under the close-up.
    fn is_whole(&self, has_close_up: bool) -> bool {
        let (left, right) = self.sides();
        let close_up = f64::from(CLOSE_UP + CLOSE_UP_EDGE) + 6.;
        left > -NAMED && right < NAMED && (!has_close_up || self.y > close_up || right < NAMED - close_up)
    }

    /// Whether it goes over something bright that has a name of its own.
    fn hides(&self, (x, y): (f64, f64)) -> bool {
        let (left, right) = self.sides();
        x > left - 4. && x < right + 4. && (self.y - y).abs() < 11.
    }

    fn is_on(&self, other: &Self) -> bool {
        let ((left, right), (from, to)) = (self.sides(), other.sides());
        left < to + 8. && from < right + 8. && (self.y - other.y).abs() < 16.
    }
}

impl SkyPicture {
    pub fn new(scene: &SkyScene) -> Self {
        let zone = TimeZone::get(&scene.time_zone).unwrap_or(TimeZone::UTC);
        let place = Place { latitude: scene.latitude, longitude: scene.longitude, zone };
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

    fn picture(&self, view: &View, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let direction = |target: Target| match target {
            Target::Body(body) => view.direction(self.position(view, body).at),
            Target::Radiant(point) => view.direction(point),
        };
        let main = direction(self.shows[0]);
        let lens = Lens::on(main, GROUND);
        let sun = view.position(Body::Sun);
        let sun_at = view.direction(sun.at);
        let is_eclipse = self.shows == [Target::Body(Body::Sun)];
        let moon = view.position(Body::Moon);
        let moon_at = view.direction(moon.at);
        let light = Light::at(if is_eclipse { light::during_eclipse(sun_at.height, sun, moon) } else { sun_at.height });
        let is_in = |(x, y): &(f64, f64)| x.abs() < SIDE && *y > -20. && *y < GROUND + 20.;
        let place = |at: Direction| lens.place(at).filter(is_in);

        let mut shapes: Vec<Shape> = vec![];
        let mut labels: Vec<Label> = vec![];
        let stars = light.stars();
        if stars > 0. {
            for (_, _, lines) in &self.figures {
                for line in lines {
                    let points: Vec<_> = line.iter().map(|point| lens.place(view.direction(*point))).collect();
                    if points.iter().flatten().any(is_in) {
                        shapes.extend(points.windows(2).filter_map(|pair| {
                            Some(Shape::Line { from: pair[0]?, to: pair[1]?, color: white().opacity(0.17 * stars) })
                        }));
                    }
                }
            }
            for (point, dot) in &self.stars {
                let at = view.direction(*point);
                if at.height > -1.
                    && let Some(place) = place(at)
                {
                    // Close to the horizon there is more air in the way.
                    let clear = (0.35 + at.height as f32 / 14.).clamp(0., 1.);
                    shapes.push(Shape::Dot { at: place, dot: dot.dimmed(stars * clear) });
                }
            }
        }

        // Close together, the names of the others would only be in the way.
        let is_shown = |body| self.shows.contains(&Target::Body(body));
        let disc = Disc::moon(view, (moon, moon_at), (sun, sun_at), &lens);
        if !is_eclipse
            && moon_at.height > -1.5
            && let Some((x, y)) = place(moon_at)
        {
            shapes.push(Shape::Disc { at: (x, y), radius: 8., disc: disc });
            labels.push(Label { is_main: is_shown(Body::Moon), gap: 14., ..Label::new("Moon", (x, y)) });
        }
        for (body, _) in &self.planets {
            let position = self.position(view, *body);
            let at = view.direction(position.at);
            let shows = is_shown(*body);
            if at.height < 0. || (stars <= 0.25 && !shows) || is_behind(position, moon) {
                continue;
            }
            if let Some((x, y)) = place(at) {
                let dot = Dot::planet(*body).dimmed(if shows { 1. } else { stars });
                shapes.push(Shape::Dot { at: (x, y), dot });
                labels.push(Label { is_main: shows, ..Label::new(body.name(), (x, y)) });
            }
        }
        for target in &self.shows {
            if let Target::Radiant(point) = target
                && let Some(at) = place(view.direction(*point))
            {
                shapes.push(Shape::Shower { at, light: stars.max(0.3) });
            }
        }
        if sun_at.height > -1.5
            && let Some(at) = place(sun_at)
        {
            let disc = if is_eclipse {
                Disc::sun((sun, sun_at), (moon, moon_at), light.middle, &lens)
            } else {
                Disc::bare_sun()
            };
            shapes.push(Shape::Disc { at, radius: 13., disc });
        }
        let close_up = self.close_up(view, main, &light);
        let bright: Vec<_> = labels.iter().map(|label| (label.x, label.y)).collect();
        // What it is about always has its name, under the one before if that is in the way.
        let (mut labels, others): (Vec<_>, Vec<_>) = labels.into_iter().partition(|label| label.is_main);
        labels.sort_by(|a, b| a.y.total_cmp(&b.y));
        for at in 1..labels.len() {
            let (above, rest) = labels.split_at_mut(at);
            let (above, label) = (&above[at - 1], &mut rest[0]);
            if label.is_on(above) {
                label.y = above.y + 16.;
                label.gap = label.gap.max(above.x + above.gap - label.x);
            }
        }
        for at in (1..labels.len()).rev() {
            if labels[at].y - labels[at - 1].y < 16.5 {
                labels[at - 1].gap = labels[at].x + labels[at].gap - labels[at - 1].x;
            }
        }
        let has_close_up = close_up.is_some();
        let add = |labels: &mut Vec<Label>, label: Label| {
            let left = Label { is_left: true, ..label };
            let fits = |label: &Label| {
                label.is_whole(has_close_up)
                    && !labels.iter().any(|other| other.is_on(label))
                    && !bright.iter().any(|at| label.hides(*at))
            };
            if let Some(label) = [label, left].into_iter().find(fits) {
                labels.push(label);
            }
        };
        others.into_iter().for_each(|label| add(&mut labels, label));
        if stars > 0.5 {
            let names = self.names.iter().map(|(name, at)| (*name, *at));
            let figures = self.figures.iter().map(|(name, at, _)| (*name, *at));
            for (words, at) in names.chain(figures) {
                let at = view.direction(at);
                let Some((x, y)) = place(at).filter(|(_, y)| at.height > 4. && *y > 10.) else { continue };
                add(&mut labels, Label::new(words, (x, y)));
            }
        }

        let ground = (0..=40).filter_map(|step| {
            let azimuth = main.azimuth - 100. + 5. * f64::from(step);
            lens.place(Direction { azimuth, height: 0. })
        });
        let ground: Vec<_> = ground.collect();
        let ways = (0..8).filter_map(|step| {
            let azimuth = f64::from(step) * 45.;
            let (x, y) = lens.place(Direction { azimuth, height: 0. })?;
            let name = compass(azimuth);
            let is_whole = x.abs() + name.len() as f64 * LETTER / 2. < NAMED;
            is_whole.then_some((name, step % 2 == 0, x, y))
        });
        let ways = ways.map(|(name, is_main, x, y)| {
            let y = y.max(GROUND) as f32;
            div()
                .absolute()
                .left(relative(0.5))
                .ml(px(x as f32 - 50.))
                .top(px(y + 9.))
                .w(px(100.))
                .text_center()
                .text_caption(&style)
                .text_color(white().opacity(if is_main { 0.95 } else { 0.7 }))
                .when(is_main, |this| this.font_weight(FontWeight::SEMIBOLD))
                .child(hub_astronomy::sentence(name))
        });
        let ways: Vec<_> = ways.collect();
        let labels = labels.into_iter().map(|Label { words, x, y, is_main, gap, is_left }| {
            div()
                .absolute()
                .map(|this| match is_left {
                    true => this.right(relative(0.5)).mr(px((gap - x) as f32)),
                    false => this.left(relative(0.5)).ml(px((x + gap) as f32)),
                })
                .top(px(y as f32 - 8.))
                .text_caption(&style)
                .whitespace_nowrap()
                .text_color(white().opacity(if is_main { 1. } else { 0.62 }))
                .when(is_main, |this| this.font_weight(FontWeight::SEMIBOLD))
                .child(words)
        });
        let fade = |from: Hsla, to: Hsla| linear_gradient(180., linear_color_stop(from, 0.), linear_color_stop(to, 1.));
        let earth = light.ground;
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
                        paint::ground(bounds, &ground, earth, window);
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(labels)
            .children(ways)
            .children(close_up)
            .into_any_element()
    }

    /// The same through binoculars, for what is too small to see in the whole sky.
    fn close_up(&self, view: &View, main: Direction, light: &Light) -> Option<AnyElement> {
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
        let lens = Lens::on(main, GROUND);
        let (sun, moon) = (view.position(Body::Sun), view.position(Body::Moon));
        let (sun_at, moon_at) = (view.direction(sun.at), view.direction(moon.at));
        // How far each is from the first one, in radians.
        let places = bodies.iter().map(|(body, other)| {
            let far = position.at.apart(other.at);
            let (x, y) = if far < 1e-9 { (0., 0.) } else { paint::turned(&lens, main, view.direction(other.at)) };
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
        let is_glaring = first == Body::Sun && !is_behind(position, moon);
        let background = if is_glaring { rgb(0x07080d).into() } else { light.middle };
        let is_seen = |body: Body, at: Position| matches!(body, Body::Sun | Body::Moon) || !is_behind(at, moon);
        let seen = places.iter().zip(&bodies).filter(|(_, (body, at))| is_seen(*body, *at));
        let shapes = seen.map(|((body, (x, y), wide), _)| {
            let at = ((x - left) * scale, half + (y - up) * scale);
            let radius = wide * scale;
            match body {
                Body::Sun => {
                    Shape::Disc { at, radius, disc: Disc::sun((sun, sun_at), (moon, moon_at), background, &lens) }
                }
                Body::Moon => Shape::Disc { at, radius, disc: Disc::moon(view, (moon, moon_at), (sun, sun_at), &lens) },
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

/// Whether the moon is in front of something.
fn is_behind(position: Position, moon: Position) -> bool {
    position.distance > moon.distance && position.at.apart(moon.at) < half_width(Body::Moon, moon.distance)
}

impl Render for SkyPicture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.place.view(self.at);
        let main = match self.shows[0] {
            Target::Body(body) => view.direction(self.position(&view, body).at),
            Target::Radiant(point) => view.direction(point),
        };
        let way =
            if main.height > -0.6 { hub_astronomy::sentence(&where_to_look(main)) } else { "Below the horizon".into() };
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
