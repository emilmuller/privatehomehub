//! All hours of the forecast as a table, for whoever wants to compare numbers.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, SharedString, UniformListScrollHandle, Window, div, px, uniform_list};
use hub_client::protocol::weather::{Forecast, WeatherHour};
use hub_ui::{ActiveStyle, StyledText, high, region, with_bar};
use hub_views::weather;
use jiff::{Timestamp, tz::TimeZone};

use crate::{front::arrow, words};

const ROW: f32 = 34.;
/// What stands over the numbers, and how wide they are.
const COLUMNS: [(&str, f32); 7] = [
    ("Temperature", 92.),
    ("Feels like", 80.),
    ("Precipitation", 100.),
    ("Chance", 70.),
    ("Wind (gusts)", 104.),
    ("Humidity", 74.),
    ("UV", 44.),
];
/// Before them: the time, the icon and the words.
const TIME: f32 = 74.;
const LEAST_WORDS: f32 = 130.;

type OnPick = Rc<dyn Fn(Timestamp, &mut Window, &mut App)>;

enum Row {
    Day(SharedString),
    Hour(WeatherHour, bool),
}

pub fn draw(
    forecast: &Forecast,
    zone: &TimeZone,
    width: f32,
    scroll: &UniformListScrollHandle,
    on_pick: impl Fn(Timestamp, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let now = Timestamp::now();
    let mut rows = Vec::new();
    let mut day = None;
    for hour in forecast.hours.iter().filter(|hour| hour.until() > now) {
        let date = zone.to_datetime(hour.from).date();
        if day != Some(date) {
            day = Some(date);
            rows.push(Row::Day(date.strftime("%A %-d %B").to_string().into()));
        }
        rows.push(Row::Hour(hour.clone(), hour.from <= now));
    }
    // In a narrow window, the last columns are left out.
    let mut room = width - 40. - TIME - 34. - LEAST_WORDS;
    let columns = COLUMNS.iter().take_while(|(_, wide)| {
        room -= wide;
        room >= 0.
    });
    let columns = columns.count();
    let head = line()
        .h(high(32.))
        .border_b_1()
        .border_color(c.divider)
        .child(div().flex_none().w(px(TIME)).text_caption(&style).child("Time"))
        .child(div().flex_1().text_caption(&style).child("Weather"))
        .children(
            COLUMNS[..columns]
                .iter()
                .map(|(name, wide)| div().flex_none().w(px(*wide)).text_right().text_caption(&style).child(*name)),
        );
    let (rows, zone, on_pick): (_, _, OnPick) = (Rc::new(rows), zone.clone(), Rc::new(on_pick));
    let count = rows.len();
    let list = uniform_list("weather-table", count, move |range, _, cx| {
        range.map(|at| row(at, &rows[at], &zone, columns, on_pick.clone(), cx)).collect::<Vec<_>>()
    });
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(head)
        .child(div().flex_1().min_h_0().child(with_bar(list.track_scroll(scroll).size_full(), scroll)))
        .into_any_element()
}

fn line() -> Div {
    div().flex().flex_none().items_center().w_full().px(px(20.))
}

fn row(at: usize, row: &Row, zone: &TimeZone, columns: usize, on_pick: OnPick, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let (hour, is_now) = match row {
        Row::Day(name) => {
            let name = div().text_strong(&style).child(name.clone());
            return line().id(at).h(high(ROW)).items_end().pb(px(5.)).child(name).into_any_element();
        }
        Row::Hour(hour, is_now) => (hour, *is_now),
    };
    let time = match (is_now, hour.hours) {
        (true, _) => "Now".into(),
        (_, 1) => words::clock(zone).time(hour.from),
        _ => weather::span(hour, words::clock(zone)),
    };
    let percent = |part: Option<f64>| part.map(|part| format!("{part:.0} %")).unwrap_or_default();
    let falls = if hour.precipitation >= 0.05 { weather::millimetres(hour.precipitation) } else { String::new() };
    let gusts = hour.gusts.map(|gusts| format!(" ({:.0})", gusts.round())).unwrap_or_default();
    let values = [
        region().temperature(hour.temperature),
        region().temperature(hour.feels_like()),
        falls,
        percent(hour.chance),
        format!("{:.0}{gusts} m/s", hour.wind.round()),
        percent(hour.humidity),
        hour.uv.filter(|uv| *uv >= 0.5).map(|uv| format!("{uv:.0}")).unwrap_or_default(),
    ];
    let cells = values.into_iter().zip(COLUMNS).take(columns).enumerate().map(|(column, (value, (_, wide)))| {
        let cell = div().flex().flex_none().items_center().justify_end().gap(px(5.)).w(px(wide)).text_body(&style);
        cell.map(|this| match column {
            0 => this.text_strong(&style).text_color(words::warmth(hour.temperature, &style)),
            1 => this.text_color(c.text_secondary),
            2 => this.text_strong(&style).text_color(words::water(&style)),
            _ => this,
        })
        .children(hour.wind_from.filter(|_| column == 4).map(|from| arrow(from, 12., c.text_secondary)))
        .child(value)
    });
    let from = hour.from;
    line()
        .id(at)
        .h(high(ROW))
        .border_t_1()
        .border_color(c.divider)
        .hover(|this| this.bg(c.subtle_hover))
        .on_click(move |_, window, cx| on_pick(from, window, cx))
        .child(div().flex_none().w(px(TIME)).text_strong(&style).child(time))
        .child(div().flex_none().w(px(34.)).child(words::icon(hour.sky, hour.night).size(px(24.)).painted()))
        .child(div().flex_1().min_w_0().truncate().text_body(&style).child(hour.sky.words()))
        .children(cells.collect::<Vec<_>>())
        .into_any_element()
}
