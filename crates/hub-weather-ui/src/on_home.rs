//! The weather on Home, in as much room as there is for it.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Div, Pixels, Window, div, px};
use hub_app::go_to;
use hub_client::protocol::{
    front::HomeSize,
    weather::{Forecast, WeatherHour},
};
use hub_ui::{ActiveStyle, StyledText, Tile, front, home_place, region, two_lines};
use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};

use crate::{WEATHER, week, words};

/// So many hours are from one step to the next, which is enough to see how the day goes on.
const STEP: i64 = 2;
/// How wide a step is at least.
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
    let icon = front(words::icon(hour.sky, hour.night).size(px(34.)).painted());
    let words = two_lines(icon, big.clone(), small.clone(), false, cx);
    div().flex_none().child(Tile::new("weather", format!("Weather. {big}. {small}"), go).child(words))
}

/// The next hours, side by side.
fn hours(forecast: &Forecast, now: Timestamp, zone: &TimeZone, width: Pixels, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let count = ((width - px(24.)) / CELL).floor().clamp(3., 8.) as i64;
    let cells = (1..=count).filter_map(|step| {
        let moment = now + SignedDuration::from_hours(step * STEP);
        let hour = forecast.at(moment)?;
        // On the hour, as people think of it. A step further ahead may stand for several hours.
        let time = zone.to_datetime(moment).time().with().minute(0).second(0).subsec_nanosecond(0).build().ok()?;
        let cell = div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .gap(px(2.))
            .child(div().text_caption(&style).text_color(c.text_secondary).child(region().time(time)))
            .child(words::icon(hour.sky, hour.night).size(px(24.)).painted())
            .child(div().text_body(&style).child(region().temperature(hour.temperature)));
        Some(cell)
    });
    div().flex().px(px(6.)).pt(px(4.)).pb(px(8.)).children(cells.collect::<Vec<_>>())
}

fn days(forecast: &Forecast, now: Timestamp, zone: &TimeZone, width: Pixels, cx: &App) -> Div {
    let place = home_place(cx).map_or((0., 0.), |place| (place.latitude, place.longitude));
    let today = zone.to_datetime(now).date();
    let go = |_: Date, _: &mut Window, cx: &mut App| go_to(WEATHER.id, cx);
    // None of them is chosen.
    let days = week::draw(&forecast.days, (today, Date::MIN), zone, place, width.as_f32(), go, cx);
    div().flex_1().min_w_0().child(days)
}
