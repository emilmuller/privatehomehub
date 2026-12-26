//! The weather on Home, in as much room as there is for it.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Div, FontWeight, Pixels, Size, Window, div, px, size};
use hub_app::go_to;
use hub_client::protocol::weather::{Forecast, WeatherDay, WeatherHour};
use hub_ui::{ActiveStyle, HomeTile, StyledText, TILE_NAME, high, large_number, region, tile_figure, tile_name, wide};
use jiff::{Timestamp, tz::TimeZone};

use crate::{WEATHER, words};

/// How wide an hour is at least.
const HOUR: Pixels = px(33.);
/// How high a day is.
const DAY: f32 = 30.;
/// With this much room, there is more beside how it is now: the hours in a low tile, the days in a high one.
const BESIDE: Pixels = px(300.);
const DAYS: Pixels = px(400.);
/// How it is now has a picture as well.
const PICTURE: Pixels = px(250.);
/// How cold and warm a day gets is drawn, too.
const SPAN: Pixels = px(188.);

/// None without a forecast for this moment.
pub fn on_home(forecast: &Forecast, room: Size<Pixels>, cx: &App) -> Option<AnyElement> {
    let now = Timestamp::now();
    let hour = forecast.at(now)?;
    let zone = TimeZone::get(&forecast.time_zone).unwrap_or(TimeZone::system());
    let inside = HomeTile::inside(room);
    let coming = words::coming(forecast, now, &zone).unwrap_or_default();
    let coming = coming.trim_end_matches('.').to_owned();
    let warmth = region().temperature(hour.temperature);
    let sky = hour.sky.words();
    let icon = |size: f32| words::icon(hour.sky, hour.night).size(px(size)).painted();
    let go = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(WEATHER.id, cx);
    let tile = HomeTile::new("weather", format!("Weather. {warmth}, {}. {coming}", sky.to_lowercase()), go);
    if !HomeTile::is_tall(room) {
        let has_hours = inside.width >= BESIDE;
        let words = if has_hours || coming.is_empty() { sky.to_owned() } else { coming };
        let now_is = tile_figure(warmth, words, icon(42.), cx);
        if !has_hours {
            return Some(tile.child(now_is).into_any_element());
        }
        let left = wide(138.);
        let hours = hours(forecast, now, &zone, inside.width - left - px(24.), cx);
        let whole = div().size_full().flex().items_center().gap(px(24.));
        return Some(tile.child(whole.child(now_is.w(left).flex_none()).child(hours.flex_1())).into_any_element());
    }
    let style = cx.style();
    let said = div()
        .flex_1()
        .min_w_0()
        .child(div().text_strong(&style).line_clamp(2).text_ellipsis().child(sky))
        .child(div().text_caption(&style).line_clamp(2).text_ellipsis().child(coming));
    let has_days = inside.width >= DAYS;
    let left = if has_days { ((inside.width - px(28.)) * 0.58).floor() } else { inside.width };
    let now_is = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .min_h(high(56.))
        .child(large_number(warmth, px(40.), cx))
        .child(said)
        .when(left >= PICTURE, |this| this.child(div().flex_none().child(icon(38.))));
    let side = div()
        .flex()
        .flex_col()
        .h_full()
        .child(now_is)
        .child(div().flex_1())
        .child(hours(forecast, now, &zone, left, cx))
        .child(div().flex_1());
    let days = has_days.then(|| {
        let room = size(inside.width - px(28.) - left, inside.height - TILE_NAME - px(8.));
        days(forecast, now, &zone, room, cx).flex_1().min_w_0()
    });
    Some(
        tile.child(tile_name(WEATHER.icon, "Weather", None, cx))
            .child(div().flex().flex_1().min_h_0().gap(px(28.)).child(side.flex_none().w(left)).children(days))
            .into_any_element(),
    )
}

/// The next hours, side by side. None is left out, because what is said above them can be about any of them.
fn hours(forecast: &Forecast, now: Timestamp, zone: &TimeZone, width: Pixels, cx: &App) -> Div {
    let style = cx.style();
    let count = (width / wide(HOUR.as_f32())).floor().clamp(3., 12.) as usize;
    let cell = |hour: &WeatherHour| {
        let clock = region().hour(zone.to_datetime(hour.from).hour());
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(3.))
            .child(div().text_caption(&style).child(clock))
            .child(words::icon(hour.sky, hour.night).size(px(24.)).painted())
            .child(div().text_strong(&style).child(region().temperature(hour.temperature)))
    };
    let cells = forecast.hours.iter().filter(|hour| hour.from > now).take(count).map(cell);
    div().flex().flex_none().min_w_0().children(cells.collect::<Vec<_>>())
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
        div()
            .flex_none()
            .w(wide(32.))
            .whitespace_nowrap()
            .text_right()
            .text_body(&style)
            .child(region().temperature(degrees))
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
        let span = if room.width >= SPAN { span } else { div().flex_1() };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(high(DAY))
            .child(
                div()
                    .flex_none()
                    .w(wide(36.))
                    .whitespace_nowrap()
                    .letters(style.metrics.body)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(day.day.strftime("%a").to_string()),
            )
            .child(words::icon(day.sky, false).size(px(24.)).painted())
            .child(number(day.low).text_color(style.colors.text_secondary))
            .child(span)
            .child(number(day.high))
    });
    div().flex().flex_col().justify_center().h_full().children(rows.collect::<Vec<_>>())
}
