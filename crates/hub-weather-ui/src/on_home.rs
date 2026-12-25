//! The weather on Home, in as much room as there is for it.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Div, Pixels, Window, div, px};
use hub_app::go_to;
use hub_client::protocol::{
    front::HomeSize,
    weather::{Forecast, WeatherHour},
};
use hub_ui::{ActiveStyle, StyledText, Tile, home_place, region, sign, tile_words};
use jiff::{Timestamp, civil::Date, tz::TimeZone};

use crate::{WEATHER, week, words};

/// How wide an hour is at least.
const CELL: Pixels = px(46.);
/// What is said about now, beside the days.
const NOW: Pixels = px(300.);

/// None without a forecast for this moment. `width` is how much room there is.
pub fn on_home(forecast: &Forecast, size: HomeSize, width: Pixels, cx: &App) -> Option<AnyElement> {
    let now = Timestamp::now();
    let hour = forecast.at(now)?;
    let zone = TimeZone::get(&forecast.time_zone).unwrap_or(TimeZone::system());
    let tile = tile(forecast, hour, now, &zone, cx);
    Some(match size {
        HomeSize::Medium => {
            div().flex().flex_col().child(tile).child(hours(forecast, now, &zone, width, cx)).into_any()
        }
        HomeSize::Large => {
            let room = if width < NOW * 2. { width } else { width - NOW };
            let days = days(forecast, now, &zone, room, cx);
            let is_narrow = width < NOW * 2.;
            let whole = div().flex().map(|this| if is_narrow { this.flex_col() } else { this.items_center() });
            whole.child(tile.when(!is_narrow, |this| this.w(NOW))).child(days).into_any()
        }
        _ => tile.into_any(),
    })
}

/// How it is now, and what comes.
fn tile(forecast: &Forecast, hour: &WeatherHour, now: Timestamp, zone: &TimeZone, cx: &App) -> Div {
    let sky = hour.sky.words();
    let big = format!("{}, {}", region().temperature(hour.temperature), sky.to_lowercase());
    let small = words::coming(forecast, now, zone).unwrap_or_default();
    let small = small.trim_end_matches('.').to_owned();
    let go = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(WEATHER.id, cx);
    let icon = sign(words::icon(hour.sky, hour.night).size(px(24.)).painted(), cx);
    let words = tile_words(icon, big.clone(), small.clone(), cx);
    div().flex_none().child(Tile::new("weather", format!("Weather. {big}. {small}"), go).child(words))
}

/// The next hours, side by side. None is left out, because what is said above them can be about any of them.
fn hours(forecast: &Forecast, now: Timestamp, zone: &TimeZone, width: Pixels, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let count = ((width - px(24.)) / CELL).floor().clamp(3., 12.) as usize;
    let cells = forecast.hours.iter().filter(|hour| hour.from > now).take(count).map(|hour| {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .gap(px(2.))
            .child(div().text_caption(&style).text_color(c.text_secondary).child(words::clock(hour.from, zone)))
            .child(words::icon(hour.sky, hour.night).size(px(24.)).painted())
            .child(div().text_body(&style).child(region().temperature(hour.temperature)))
    });
    div().flex().px(px(6.)).pt(px(4.)).pb(px(8.)).children(cells.collect::<Vec<_>>())
}

fn days(forecast: &Forecast, now: Timestamp, zone: &TimeZone, width: Pixels, cx: &App) -> Div {
    let place = home_place(cx).map_or((0., 0.), |place| (place.latitude, place.longitude));
    let today = zone.to_datetime(now).date();
    let go = |_: Date, _: &mut Window, cx: &mut App| go_to(WEATHER.id, cx);
    // None of them is chosen.
    let days =
        week::draw(&forecast.days, &forecast.more.warnings, (today, Date::MIN), zone, place, width.as_f32(), go, cx);
    div().flex_1().min_w_0().child(days)
}
