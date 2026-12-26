//! The weather at one place: the sky fills the window, and in front of it are the days and the hours. Whoever drags the
//! sky or the hours, turns the wheel or uses the arrow keys goes through time, and the sky goes along.

use std::{cell::Cell, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, Bounds, Context, DispatchPhase, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollDelta,
    ScrollEvent, ScrollStrategy, Task, UniformListScrollHandle, Window, canvas, div, px,
};
use hub_client::protocol::weather::{Forecast, More, Warning, WeatherHour};
use hub_ui::{ActiveStyle, Button, Icon, Link, StyledText, high, over_photo, takes_steps, tools_height};
use hub_views::weather;
use jiff::{Timestamp, civil::Date, tz::TimeZone};

use crate::{
    every_minute, front,
    living::{ASIDE_GLASS, LivingSky, Look, UNFOLDS},
    notes, strip, table,
    time::Time,
    track::{Track, seconds, timestamp},
    week, weeks, words,
};

const YR: &str = "https://www.yr.no";
const INSIDE: f32 = 8.;
/// With less than this from side to side, only what has to be said about where the forecast is from has room.
const ROOM_FOR_UNITS: f32 = 580.;
/// What is in front of the sky, each with the room above it: the time and the weather with the temperature in small or
/// large figures, a line of warnings, and the rain of the next minutes. Larger text needs more.
const SMALL: (f32, f32) = (56., 136.);
const LARGE: (f32, f32) = (92., 176.);
const WARNINGS: f32 = 44.;
const RAIN: f32 = 84.;
/// Around all of it.
const AROUND: (f32, f32) = (14., 14.);
/// Where the horizon is when no glass covers it, from 0 to 1.
const NO_GLASS: f32 = 0.92;
/// Whoever moves less than this wants to click.
const A_CLICK: f32 = 4.;
/// For how long something keeps going that somebody lets go of while it moves, in seconds.
const SWING: f32 = 0.22;

/// The strip in somebody's hand.
struct Held {
    began: Pixels,
    at: Pixels,
    is_drag: bool,
    /// How fast it goes, in pixels a second.
    speed: f32,
    last: std::time::Instant,
}

pub struct Stage {
    place: (f64, f64),
    zone: TimeZone,
    forecast: Option<Forecast>,
    track: Track,
    time: Time,
    held: Option<Held>,
    /// It lies behind this, as a view of its own, so that a new picture of it does not draw all the words again.
    sky: Entity<LivingSky>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Where the strip is in the window.
    strip: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
    page: Page,
    scroll: UniformListScrollHandle,
    _clock: Task<()>,
}

/// What is in front of the sky.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Sky,
    /// All hours as a table.
    Table,
    /// A chart, where so much is known.
    Weeks,
}

/// It shows another page now.
pub struct Switched;

impl EventEmitter<Switched> for Stage {}

impl Stage {
    pub fn new(place: (f64, f64), window: &mut Window, cx: &mut Context<Self>) -> Self {
        let look = Look {
            place,
            moment: seconds(Timestamp::now()),
            weather: Default::default(),
            moves: false,
            glass: None,
            horizon: NO_GLASS,
            has_table: false,
        };
        Self {
            place,
            zone: TimeZone::system(),
            forecast: None,
            track: Track::default(),
            time: Time::new(),
            held: None,
            sky: cx.new(|cx| LivingSky::new(look, window, cx)),
            bounds: Rc::default(),
            strip: Rc::default(),
            focus: cx.focus_handle(),
            page: Page::Sky,
            scroll: UniformListScrollHandle::new(),
            _clock: every_minute(cx),
        }
    }

    /// Lets the keys go through the forecast, whichever button was pressed last.
    pub fn take_keys(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    pub fn sky(&self) -> Entity<LivingSky> {
        self.sky.clone()
    }

    /// Shows this place from now on. Another one is always shown as it is now.
    pub fn show(&mut self, place: (f64, f64), forecast: Option<&Forecast>, cx: &mut Context<Self>) {
        if self.place != place {
            self.place = place;
            self.time = Time::new();
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        }
        if self.forecast.as_ref() != forecast {
            self.forecast = forecast.cloned();
            self.track = forecast.map(Track::of).unwrap_or_default();
            let zone = forecast.and_then(|forecast| TimeZone::get(&forecast.time_zone).ok());
            self.zone = zone.unwrap_or(TimeZone::system());
            cx.notify();
        }
    }

    /// None before it was drawn for the first time.
    pub fn width(&self) -> Option<Pixels> {
        Some(self.bounds.get().size.width).filter(|width| *width > px(0.))
    }

    pub fn has_weeks(&self) -> bool {
        !self.track.more.weeks.is_empty()
    }

    /// Without a forecast there is only the sky.
    pub fn page(&self) -> Page {
        match self.page {
            _ if self.track.steps.is_empty() => Page::Sky,
            Page::Weeks if !self.has_weeks() => Page::Sky,
            page => page,
        }
    }

    pub fn turn_to(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        cx.emit(Switched);
        cx.notify();
    }

    /// Now, as the middle of its hour, because that is where its place on the strip is.
    fn now(&self) -> f64 {
        let now = seconds(Timestamp::now());
        self.track.step(now).map_or(now, |step| step.middle())
    }

    fn end(&self) -> f64 {
        self.track.ends().map_or(0., |(_, end)| end)
    }

    /// Shows the hour in which this moment is.
    fn go_to(&mut self, moment: Timestamp, cx: &mut Context<Self>) {
        let to = self.track.step(seconds(moment)).map(|step| step.middle());
        self.go(to, cx);
    }

    /// To this time, or to now.
    pub fn go(&mut self, to: Option<f64>, cx: &mut Context<Self>) {
        let now = self.now();
        // The hour that it is now is now.
        let to = to.filter(|to| self.track.index(*to) != self.track.index(now));
        self.time.go(to, now);
        cx.notify();
    }

    /// Goes on by so many steps of the forecast, or back.
    pub fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let at = self.track.index(self.time.aim(self.now())).saturating_add_signed(by);
        let step = self.track.steps.get(at.min(self.track.steps.len().saturating_sub(1)));
        if let Some(to) = step.map(|step| step.middle()) {
            self.go(Some(to), cx);
        }
    }

    fn go_to_day(&mut self, day: Date, cx: &mut Context<Self>) {
        let now = self.now();
        if day == self.zone.to_datetime(timestamp(now)).date() {
            return self.go(None, cx);
        }
        let Ok(noon) = self.zone.to_timestamp(day.at(13, 0, 0, 0)) else { return };
        let to = self.track.step(seconds(noon)).map(|step| step.middle());
        self.go(to, cx);
    }

    pub fn play(&mut self, cx: &mut Context<Self>) {
        if self.time.is_playing {
            let at = self.time.aim(self.now());
            self.go(self.track.step(at).map(|step| step.middle()), cx);
        } else {
            if self.time.aim(self.now()) >= self.end() - 3600. {
                self.time.hold(self.now());
            }
            self.time.play(self.now());
        }
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        if keys.modifiers.alt || keys.modifiers.platform || self.track.steps.is_empty() || self.page() != Page::Sky {
            return;
        }
        let far = keys.modifiers.control || keys.modifiers.shift;
        let day = self.zone.to_datetime(timestamp(self.time.aim(self.now()))).date();
        match keys.key.as_str() {
            "left" if far => day.yesterday().map(|day| self.go_to_day(day, cx)).unwrap_or_default(),
            "right" if far => day.tomorrow().map(|day| self.go_to_day(day, cx)).unwrap_or_default(),
            "left" => self.step(-1, cx),
            "right" => self.step(1, cx),
            "home" => self.go(None, cx),
            "escape" if !self.time.is_now() => self.go(None, cx),
            // On a button, it presses the button.
            "space" if self.focus.is_focused(window) => self.play(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        if self.track.steps.is_empty() || self.page() != Page::Sky {
            return;
        }
        cx.stop_propagation();
        match event.delta {
            // One notch of a wheel is one step, however many lines the system makes of it.
            ScrollDelta::Lines(way) | ScrollDelta::Pages(way) => {
                let much = if way.x.abs() > way.y.abs() { way.x } else { way.y };
                if much != 0. {
                    self.step(if much > 0. { -1 } else { 1 }, cx);
                }
            }
            ScrollDelta::Pixels(way) => {
                let much = if way.x.abs() > way.y.abs() { way.x } else { way.y };
                self.slide(much.as_f32());
                cx.notify();
            }
        }
    }

    /// Moves the strip along with a hand.
    fn slide(&mut self, by: f32) {
        let across = self.track.across(self.time.shown(self.now())) - by;
        self.time.hold(self.track.moment(across));
    }

    fn take(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.take_keys(window, cx);
        if self.track.steps.is_empty() || self.page() != Page::Sky {
            return;
        }
        let at = event.position.x;
        self.held = Some(Held { began: at, at, is_drag: false, speed: 0., last: std::time::Instant::now() });
        cx.notify();
    }

    fn drag(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(held) = &mut self.held else { return };
        if !held.is_drag && (at.x - held.began).abs() < px(A_CLICK) {
            return;
        }
        held.is_drag = true;
        let by = (at.x - held.at).as_f32();
        let passed = held.last.elapsed().as_secs_f32().max(0.004);
        held.speed += (by / passed - held.speed) * (passed / 0.05).min(1.);
        (held.at, held.last) = (at.x, std::time::Instant::now());
        self.slide(by);
        cx.notify();
    }

    fn let_go(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(held) = self.held.take() else { return };
        let shown = self.time.shown(self.now());
        let across = self.track.across(shown);
        if held.is_drag {
            let rests = held.last.elapsed().as_secs_f32() > 0.08;
            let across = if rests { across } else { across - held.speed * SWING };
            let to = self.track.step(self.track.moment(across)).map(|step| step.middle());
            self.go(to, cx);
        } else if self.strip.get().contains(&at) {
            let strip = self.strip.get();
            let start = strip::start(&self.track, shown, strip.size.width.as_f32());
            let across = (at.x - strip.left()).as_f32() - start;
            let to = self.track.step(self.track.moment(across)).map(|step| step.middle());
            self.go(to, cx);
        }
        cx.notify();
    }

    /// The day and the time that are shown.
    fn when(&self, at: f64, hour: &WeatherHour) -> String {
        let (now, zone) = (Timestamp::now(), &self.zone);
        let today = zone.to_datetime(now).date();
        if self.time.is_now() {
            let clock = words::clock(zone).time(now);
            let is_elsewhere = zone.to_offset(now) != TimeZone::system().to_offset(now);
            return if is_elsewhere { format!("Now, {clock} local time") } else { format!("Now, {clock}") };
        }
        let day = zone.to_datetime(timestamp(at)).date();
        let day = match today.until(day).map_or(0, |ahead| ahead.get_days()) {
            0 => "Today".into(),
            1 => "Tomorrow".into(),
            -1 => "Yesterday".into(),
            _ => day.strftime("%A %-d %B").to_string(),
        };
        let clock = match hour.hours {
            1 => words::clock(zone).time(hour.from),
            _ => format!("{} to {}", words::clock(zone).time(hour.from), words::clock(zone).time(hour.until())),
        };
        format!("{day}, {clock}")
    }

    fn front(&self, width: f32, high: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let aim = self.time.aim(self.now());
        let hour = &self.track.step(aim)?.hour;
        let (now, is_now, more) = (Timestamp::now(), self.time.is_now(), &self.track.more);
        let about = self.forecast.as_ref().filter(|_| is_now).map(|forecast| {
            let coming = weather::coming(forecast, now, words::clock(&self.zone));
            let lights = weather::lights_tonight(forecast, self.place, now, words::clock(&self.zone));
            coming.into_iter().chain(lights).collect::<Vec<_>>().join(" ")
        });
        // At another moment, only those that are in force then.
        let warnings: Vec<&Warning> = match is_now {
            true => more.warnings_from(now).collect(),
            false => more.warnings_from(hour.from).filter(|warning| warning.from < hour.until()).collect(),
        };
        let soon = more.soon.as_ref().filter(|_| is_now);
        let soon = soon.and_then(|soon| notes::soon(soon, now, &self.zone, width - 56., cx));

        // What matters most gets its room first.
        let mut room = room(high, has_room_for_days(high, cx), cx);
        let line = front::line_of_facts(cx).as_f32();
        let matters = facts_high(cx) + if warnings.is_empty() { 0. } else { with_text(WARNINGS) };
        let (size, takes) = if with_text(LARGE.1) + matters <= room { LARGE } else { SMALL };
        room -= with_text(takes);
        let mut fits = |takes: f32| {
            let fits = takes <= room;
            room -= if fits { takes } else { 0. };
            fits
        };
        let has_facts = fits(facts_high(cx));
        let warnings = (!warnings.is_empty() && fits(with_text(WARNINGS)))
            .then(|| div().pt(px(12.)).child(notes::warnings(&warnings, now, &self.zone, cx)));
        let soon = soon.filter(|_| fits(with_text(RAIN))).map(|soon| div().pt(px(12.)).child(soon));
        let lines = if fits(line + front::BETWEEN.as_f32()) { 2. } else { 1. };

        let weather = front::weather(self.when(aim, hour), hour, about.unwrap_or_default(), size, cx);
        let day = self.zone.to_datetime(timestamp(aim)).date();
        let at = if is_now { now } else { hour.from };
        let facts = has_facts.then(|| front::facts(Some(hour), (more, at), day, (&self.zone, self.place), lines, cx));
        let tools = div()
            .flex()
            .flex_none()
            .gap(px(8.))
            .children((!self.time.is_now()).then(|| {
                Button::new("to-now", "Now").on_click(cx.listener(|this, _, window, cx| {
                    this.take_keys(window, cx);
                    this.go(None, cx);
                }))
            }))
            .child(
                Button::new("time-lapse", if self.time.is_playing { "Pause" } else { "Play" })
                    .icon(if self.time.is_playing { Icon::Named("pause") } else { Icon::Play })
                    .on_click(cx.listener(|this, _, _, cx| this.play(cx))),
            );
        let lower = div()
            .flex()
            .items_end()
            .gap(px(20.))
            .child(div().flex_1().min_w_0().children(facts))
            .child(tools.occlude());
        let all = div().flex().flex_col().flex_1().min_h_0().px(px(28.)).pb(px(AROUND.1)).child(weather);
        let all = all.children(warnings).children(soon);
        Some(all.child(div().flex_1()).child(lower).into_any_element())
    }

    fn glass(&self, width: f32, has_days: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let forecast = self.forecast.as_ref()?;
        let style = cx.style();
        let now = self.now();
        let zone = &self.zone;
        let day = |at: f64| zone.to_datetime(timestamp(at)).date();
        let inside = width - ASIDE_GLASS.as_f32() * 2.;
        let this = cx.entity().downgrade();
        let pick = move |day: Date, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.take_keys(window, cx);
                this.go_to_day(day, cx);
            });
        };
        let days = has_days.then(|| {
            let shown = (day(now), day(self.time.aim(now)));
            let days = week::draw(
                &forecast.days,
                &self.track.more.warnings,
                shown,
                zone,
                self.place,
                inside - INSIDE * 2.,
                pick,
                cx,
            );
            div().occlude().px(px(INSIDE)).pb(px(6.)).child(days)
        });
        let place = self.strip.clone();
        let strip =
            strip::draw(&self.track, (seconds(Timestamp::now()), self.time.shown(now)), zone, self.place, inside, cx);
        let strip = div()
            .relative()
            .border_t_1()
            .border_color(style.colors.control_border)
            .child(canvas(move |bounds, _, _| place.set(bounds), |_, (), _, _| {}).absolute().inset_0())
            .child(strip);
        let thanks = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(thanks_high()))
            .px(px(14.))
            .text_caption(&style)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .children((width >= ROOM_FOR_UNITS).then_some("Precipitation in mm, wind in m/s")),
            )
            .child("Forecast from")
            .child(Link::new("yr", "Yr", |_, _, cx| cx.open_url(YR)))
            .child(format!("by MET Norway and NRK, updated {}", words::clock(zone).time(forecast.made_at)));
        let glass = div()
            .flex_none()
            .mx(ASIDE_GLASS)
            .mb(ASIDE_GLASS)
            .h(px(glass_height(has_days)))
            .rounded(style.metrics.card_radius)
            .overflow_hidden()
            .pt(px(if has_days { INSIDE } else { 0. }))
            .children(days)
            .child(strip)
            .child(thanks);
        Some(glass.into_any_element())
    }

    fn table(&self, width: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let this = cx.entity().downgrade();
        let pick = move |hour, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.take_keys(window, cx);
                this.turn_to(Page::Sky, cx);
                this.go_to(hour, cx);
            });
        };
        Some(table::draw(self.forecast.as_ref()?, &self.zone, width, &self.scroll, pick, cx))
    }

    fn weeks(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let pick = move |day, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.take_keys(window, cx);
                this.turn_to(Page::Sky, cx);
                this.go_to_day(day, cx);
            });
        };
        let day = |at: f64| self.zone.to_datetime(timestamp(at)).date();
        weeks::draw(&self.track.more.weeks, (day(self.now()), day(self.end() - 1.)), width, pick, cx)
    }

    /// Without a forecast, the sun is still known.
    fn without(&self, cx: &mut Context<Self>) -> AnyElement {
        let today = self.zone.to_datetime(Timestamp::now()).date();
        let unknown = More::default();
        let facts = front::facts(None, (&unknown, Timestamp::now()), today, (&self.zone, self.place), 1., cx);
        div().flex_1().flex().items_end().px(px(28.)).pb(px(24.)).child(facts).into_any_element()
    }
}

fn with_text(size: f32) -> f32 {
    high(size).into()
}

/// The line that says who made the forecast.
fn thanks_high() -> f32 {
    with_text(26.)
}

/// One line of facts, with the room above it.
fn facts_high(cx: &App) -> f32 {
    front::line_of_facts(cx).as_f32() + 12.
}

/// What is left over the glass in a window this high.
fn room(high: f32, has_days: bool, cx: &App) -> f32 {
    let around = cx.style().metrics.title_bar_height.as_f32() + AROUND.0 + AROUND.1 + ASIDE_GLASS.as_f32();
    high - around - glass_height(has_days)
}

/// The days are in the way in a low window, where they leave no room for the weather itself.
fn has_room_for_days(high: f32, cx: &App) -> bool {
    room(high, true, cx) >= with_text(SMALL.1 + WARNINGS) + facts_high(cx)
}

/// The glass with everything in it.
fn glass_height(has_days: bool) -> f32 {
    let days = if has_days { INSIDE + week::height() + 6. } else { 0. };
    days + strip::height() + thanks_high()
}

impl Focusable for Stage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Stage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        if self.time.moves() {
            self.time.go_on(self.end() - 1., cx.reduce_motion());
            window.request_animation_frame();
        }
        let bounds = self.bounds.get();
        let tabs = tools_height(window, cx) - style.metrics.title_bar_height;
        let (width, high) = (bounds.size.width.as_f32(), (bounds.size.height - tabs).as_f32());
        let has_days = has_room_for_days(high, cx);
        let has_forecast = !self.track.steps.is_empty();
        let page = self.page();
        let has_table = page != Page::Sky;
        // The table and the chart stand under the title bar and takes the rest.
        let below_title = tools_height(window, cx) + px(4.);
        let table_height = bounds.size.height - below_title - ASIDE_GLASS;
        let glass = if has_table { table_height } else { px(glass_height(has_days)) };
        let is_resting = self.time.is_now() && !self.time.moves();
        let moment = if is_resting { seconds(Timestamp::now()) } else { self.time.sky(self.now()) };
        let look = Look {
            place: self.place,
            moment,
            weather: self.track.weather(moment),
            moves: self.time.moves() || self.held.as_ref().is_some_and(|held| held.is_drag),
            glass: has_forecast.then_some((glass, ASIDE_GLASS, style.metrics.card_radius)),
            // Behind the days and hours, where it also stays when there is a table.
            horizon: match has_forecast && high >= 1. {
                true => (1. - (glass_height(has_days) * 0.55 + ASIDE_GLASS.as_f32()) / high).clamp(0.5, 1.),
                false => NO_GLASS,
            },
            has_table,
        };
        self.sky.update(cx, |sky, cx| sky.look(look, cx));

        let (measured, this) = (self.bounds.clone(), cx.entity().downgrade());
        let is_held = self.held.is_some();
        let measure = canvas(
            move |bounds, window, _| {
                if measured.replace(bounds) != bounds {
                    window.request_animation_frame();
                }
            },
            move |_, (), window, _| {
                if !is_held {
                    return;
                }
                // The hand can leave the window and still hold the strip.
                let that = this.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = that.update(cx, |this, cx| match event.pressed_button {
                            Some(MouseButton::Left) => this.drag(event.position, cx),
                            _ => this.let_go(event.position, cx),
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ = this.update(cx, |this, cx| this.let_go(event.position, cx));
                    }
                });
            },
        );
        let front = over_photo(cx, |cx| {
            let is_laid_out = width >= 1.;
            if has_table && is_laid_out {
                let inside = width - ASIDE_GLASS.as_f32() * 2.;
                let (id, table) = match page {
                    Page::Weeks => ("weeks", Some(self.weeks(inside, cx))),
                    _ => ("table", self.table(inside, cx)),
                };
                let table = div().size_full().rounded(style.metrics.card_radius).overflow_hidden().children(table);
                let table = table.with_animation(id, Animation::new(UNFOLDS), |this, t| this.opacity(t));
                return div().size_full().pt(below_title).px(ASIDE_GLASS).pb(ASIDE_GLASS).child(table);
            }
            let front = is_laid_out.then(|| self.front(width, high, cx).unwrap_or_else(|| self.without(cx)));
            let glass = is_laid_out.then(|| self.glass(width, has_days, cx)).flatten();
            let top = tools_height(window, cx) + px(AROUND.0);
            div().size_full().flex().flex_col().pt(top).children(front).children(glass)
        });
        div()
            .id("weather-sky")
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, window, cx| this.key(event, window, cx)))
            .on_scroll(cx.listener(|this, event, _, cx| this.wheel(event, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event, window, cx| this.take(event, window, cx)))
            .child(measure.absolute().inset_0().size_full())
            .child(takes_steps())
            .child(div().absolute().inset_0().child(front))
    }
}
