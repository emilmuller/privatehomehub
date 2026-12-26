//! The weather on Home and as a widget on the desktop, in as much room as there is for it.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Div, FontWeight, Pixels, Size, Window, div, px, size};
use hub_app::go_to;
use hub_client::protocol::weather::{Forecast, WeatherDay, WeatherHour};
use hub_ui::{
    ActiveStyle, HomeTile, Icon, SizedIcon, StyledText, high, large_number, region, tile_figure, tile_icon, tile_name,
    tile_number, wide,
};
use hub_views::weather;
use jiff::{Timestamp, tz::TimeZone};

use crate::{WEATHER, words};

/// How wide an hour is at least.
const HOUR: f32 = 38.;
/// How high a day is.
const DAY: f32 = 31.;
/// With this much room, there are the next hours, and the next days beside them.
const HOURS: Pixels = px(190.);
const DAYS: Pixels = px(440.);
/// Between the hours and the days.
const APART: Pixels = px(28.);

/// What it is like now, in words.
struct Now {
    icon: Icon,
    warmth: String,
    said: String,
    /// The warmest and the coldest of today.
    today: Option<String>,
}

impl Now {
    fn of(forecast: &Forecast, now: Timestamp, zone: &TimeZone) -> Option<Self> {
        let hour = forecast.at(now)?;
        let coming = weather::coming(forecast, now, words::clock(zone)).unwrap_or_default();
        let coming = coming.trim_end_matches('.').to_owned();
        let degrees = |degrees: f64| region().temperature(degrees);
        let today = zone.to_datetime(now).date();
        let today = forecast.days.iter().find(|day| day.day == today);
        Some(Self {
            icon: words::icon(hour.sky, hour.night),
            warmth: degrees(hour.temperature),
            said: if coming.is_empty() { hour.sky.words().to_owned() } else { coming },
            today: today.map(|day| format!("High {}  Low {}", degrees(day.high), degrees(day.low))),
        })
    }

    fn icon(&self, size: f32, cx: &App) -> SizedIcon {
        tile_icon(self.icon, px(size), cx)
    }

    /// What the sky does, and below it how warm it gets.
    fn words(&self, cx: &App) -> Div {
        let style = cx.style();
        let said = div().text_caption(&style).font_weight(FontWeight::SEMIBOLD).text_color(style.colors.text);
        let said = said.line_clamp(2).text_ellipsis().child(self.said.clone());
        let today = self.today.clone().map(|today| div().text_caption(&style).whitespace_nowrap().child(today));
        div().flex().flex_col().child(said).children(today)
    }

    /// All of it in one line of a pane: how warm it is at the left, and the rest at the right.
    fn across(&self, cx: &App) -> Div {
        let warm = div().flex_none().child(tile_name("Weather", None, cx).mb_0());
        let warm = warm.child(large_number(self.warmth.clone(), px(44.), cx));
        let said = div().flex().flex_col().flex_1().min_w_0().items_end().text_right();
        let said = said.child(self.icon(24., cx)).child(self.words(cx).items_end().mt(px(6.)));
        div().flex().flex_none().gap(px(8.)).child(warm).child(said)
    }

    fn tile(&self) -> HomeTile {
        let go = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(WEATHER.id, cx);
        HomeTile::new("weather", format!("Weather. {}. {}", self.warmth, self.said), go)
    }
}

fn zone_of(forecast: &Forecast) -> TimeZone {
    TimeZone::get(&forecast.time_zone).unwrap_or(TimeZone::system())
}

/// None without a forecast for this moment.
pub fn on_home(forecast: &Forecast, room: Size<Pixels>, cx: &App) -> Option<AnyElement> {
    let (now, zone) = (Timestamp::now(), zone_of(forecast));
    let is = Now::of(forecast, now, &zone)?;
    let inside = HomeTile::inside(room);
    if inside.width < HOURS {
        let figure = tile_figure(is.icon(34., cx), is.warmth.clone(), is.said.clone(), cx);
        return Some(is.tile().child(tile_name("Weather", None, cx)).child(figure).into_any_element());
    }
    let has_days = inside.width >= DAYS;
    let left = if has_days { ((inside.width - APART) * 0.55).floor() } else { inside.width };
    let side = div()
        .flex()
        .flex_col()
        .flex_none()
        .w(left)
        .justify_between()
        .child(is.across(cx))
        .child(hours(forecast, now, &zone, left, cx));
    let days = has_days.then(|| {
        let room = size(inside.width - APART - left, inside.height);
        days(forecast, now, &zone, room, cx).flex_1().min_w_0()
    });
    Some(is.tile().child(div().flex().flex_1().min_h_0().gap(APART).child(side).children(days)).into_any_element())
}

/// The same as a widget on the desktop. A high one has the next days below the hours.
pub fn widget(forecast: &Forecast, room: Size<Pixels>, cx: &App) -> Option<AnyElement> {
    /// With this much room, the days fit below the hours.
    const HIGH: Pixels = px(240.);
    /// How high the hours are, and what is above them, each with the space below it, for [`high`].
    const ABOVE_DAYS: f32 = 162.;
    let (now, zone) = (Timestamp::now(), zone_of(forecast));
    let is = Now::of(forecast, now, &zone)?;
    let inside = room - HomeTile::around();
    if inside.width < HOURS {
        let top = div().flex().flex_none().justify_between().child(tile_number("Weather", is.warmth.clone(), cx));
        let top = top.child(is.icon(28., cx));
        return Some(is.tile().justified().child(top).child(is.words(cx)).into_any_element());
    }
    let hours = hours(forecast, now, &zone, inside.width, cx);
    if room.height < HIGH {
        return Some(is.tile().justified().child(is.across(cx)).child(hours).into_any_element());
    }
    let line = div().flex_none().h(px(1.)).bg(cx.style().colors.divider);
    let room = size(inside.width, inside.height - high(ABOVE_DAYS));
    let days = days(forecast, now, &zone, room, cx);
    Some(is.tile().justified().child(is.across(cx)).child(hours).child(line).child(days).into_any_element())
}

/// The next hours, side by side. None is left out, because what is said above them can be about any of them.
fn hours(forecast: &Forecast, now: Timestamp, zone: &TimeZone, width: Pixels, cx: &App) -> Div {
    let style = cx.style();
    let count = (width / wide(HOUR)).floor().clamp(3., 12.) as usize;
    let cell = |hour: &WeatherHour| {
        let clock = region().hour(zone.to_datetime(hour.from).hour());
        let warmth = region().temperature(hour.temperature);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .text_caption(&style)
            .child(clock)
            .child(tile_icon(words::icon(hour.sky, hour.night), px(22.), cx))
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(style.colors.text).child(warmth))
    };
    let cells = forecast.hours.iter().filter(|hour| hour.from > now).take(count).map(cell);
    // The first one begins where everything above it does, and the last one ends there.
    div().flex().flex_none().justify_between().children(cells.collect::<Vec<_>>())
}

/// The next days, one below the other, with how cold and how warm each of them gets.
fn days(forecast: &Forecast, now: Timestamp, zone: &TimeZone, room: Size<Pixels>, cx: &App) -> Div {
    let style = cx.style();
    let today = zone.to_datetime(now).date();
    let count = (room.height / high(DAY)).floor().max(1.) as usize;
    let days: Vec<&WeatherDay> = forecast.days.iter().filter(|day| day.day > today).take(count).collect();
    let least = days.iter().map(|day| day.low).fold(f64::INFINITY, f64::min);
    let most = days.iter().map(|day| day.high).fold(f64::NEG_INFINITY, f64::max);
    let all = (most - least).max(1.);
    let number = |degrees: f64| {
        let number = div().flex_none().w(wide(32.)).whitespace_nowrap().text_right().text_body(&style);
        number.child(region().temperature(degrees))
    };
    let rows = days.into_iter().map(|day| {
        let (from, until) = ((day.low - least) / all, (day.high - least) / all);
        // From the coldest to the warmest of all of these days.
        let span = div().relative().flex_1().h(px(4.)).rounded_full().bg(style.colors.text.opacity(0.14)).child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(gpui_kit::relative(from as f32))
                .w(gpui_kit::relative((until - from).max(0.06) as f32))
                .rounded_full()
                .bg(words::warmth((day.low + day.high) / 2., &style)),
        );
        let name = div().flex_none().w(wide(38.)).whitespace_nowrap().text_strong(&style);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(high(DAY))
            .child(name.child(day.day.strftime("%a").to_string()))
            .child(tile_icon(words::icon(day.sky, false), px(22.), cx))
            .child(number(day.low).text_color(style.colors.text_secondary))
            .child(span)
            .child(number(day.high))
    });
    div().flex().flex_col().children(rows.collect::<Vec<_>>())
}
