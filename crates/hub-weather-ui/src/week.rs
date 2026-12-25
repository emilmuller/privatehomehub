//! The coming days, side by side. A click goes to one.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Window, div, px};
use hub_client::protocol::weather::{SunDay, Warning, WeatherDay};
use hub_dates::sun_on;
use hub_ui::{ActiveStyle, Icon, StyledText, high, region};
use jiff::{Timestamp, civil::Date, tz::TimeZone};

use crate::{notes, words};

pub fn height() -> f32 {
    high(74.).into()
}

/// Narrower than this nobody can read one.
const LEAST: f32 = 82.;

pub fn draw(
    days: &[WeatherDay],
    warnings: &[Warning],
    (today, shown): (Date, Date),
    zone: &TimeZone,
    (latitude, longitude): (f64, f64),
    width: f32,
    on_pick: impl Fn(Date, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let on_pick = Rc::new(on_pick);
    let days: Vec<&WeatherDay> = days.iter().filter(|day| day.day >= today).collect();
    let room = ((width / LEAST) as usize).clamp(1, days.len().max(1));
    // With too little room for all of them, the one that is shown is always there.
    let picked = days.iter().position(|day| day.day == shown);
    let first = picked.unwrap_or(0).saturating_sub(room - 1);
    let cells = days.into_iter().skip(first).take(room).map(|day| {
        let is_dark = sun_on(day.day, zone, latitude, longitude) == SunDay::StaysDown;
        let (date, on_pick) = (day.day, on_pick.clone());
        let is_on = |warning: &&Warning| {
            let until = warning.until.unwrap_or(Timestamp::MAX);
            let on = |moment| zone.to_datetime(moment).date();
            on(warning.from) <= date && date <= on(until)
        };
        // The worst comes first.
        let warning = warnings.iter().find(is_on).map(|warning| {
            let sign = Icon::Warning.size(px(14.)).text_color(notes::colour(warning.level, &style));
            div().absolute().top(px(5.)).right(px(5.)).child(sign)
        });
        div()
            .id(("day", date.day() as usize + date.month() as usize * 40))
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .rounded(style.metrics.control_radius)
            .map(|this| match date == shown {
                true => this.bg(c.control),
                false => this.hover(|this| this.bg(c.control_pressed)),
            })
            .on_click(move |_, window, cx| on_pick(date, window, cx))
            .children(warning)
            .child(div().text_strong(&style).child(name(date, today)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(words::icon(day.sky, is_dark).size(px(28.)).painted())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .text_right()
                            .child(div().text_strong(&style).child(region().temperature(day.high)))
                            .child(div().text_caption(&style).child(region().temperature(day.low))),
                    ),
            )
    });
    div().flex().gap(px(2.)).h(px(height())).children(cells.collect::<Vec<_>>()).into_any_element()
}

/// Short enough to have ten of them side by side.
fn name(day: Date, today: Date) -> String {
    if day == today {
        return "Today".into();
    }
    // The same weekday comes again after a week.
    let is_far = today.until(day).is_ok_and(|ahead| ahead.get_days() >= 7);
    day.strftime(if is_far { "%a %-d" } else { "%a" }).to_string()
}
