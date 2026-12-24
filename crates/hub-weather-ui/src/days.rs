//! The coming days, one line each.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, div, linear_color_stop, linear_gradient, px, relative};
use hub_client::protocol::weather::{Forecast, SunDay, WeatherDay};
use hub_dates::sun_on;
use hub_ui::{ActiveStyle, Card, Icon, StyledText, region};
use jiff::{civil::Date, tz::TimeZone};

use crate::words;

pub fn draw(
    forecast: &Forecast,
    today: Date,
    zone: &TimeZone,
    (latitude, longitude): (f64, f64),
    is_narrow: bool,
    cx: &App,
) -> Option<AnyElement> {
    let days: Vec<&WeatherDay> = forecast.days.iter().filter(|day| day.day >= today).collect();
    if days.is_empty() {
        return None;
    }
    let style = cx.style();
    let low = days.iter().map(|day| day.low).fold(f64::INFINITY, f64::min);
    let high = days.iter().map(|day| day.high).fold(f64::NEG_INFINITY, f64::max);
    let rows = days.iter().enumerate().map(|(at, day)| {
        let is_dark = sun_on(day.day, zone, latitude, longitude) == SunDay::StaysDown;
        row(day, words::icon(day.sky, is_dark), today, (low, high), at == 0, is_narrow, cx)
    });
    Some(
        Card::new()
            .flush()
            .child(div().px(px(18.)).pt(px(16.)).pb(px(8.)).text_subtitle(&style).child("The coming days"))
            .child(div().flex().flex_col().pb(px(6.)).children(rows.collect::<Vec<_>>()))
            .into_any_element(),
    )
}

fn row(
    day: &WeatherDay,
    icon: Icon,
    today: Date,
    (low, high): (f64, f64),
    is_first: bool,
    is_narrow: bool,
    cx: &App,
) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let name = match day.day {
        day if day == today => "Today".into(),
        day if Some(day) == today.tomorrow().ok() => "Tomorrow".into(),
        // The same weekday comes again after a week.
        day if today.until(day).is_ok_and(|ahead| ahead.get_days() >= 7) => day.strftime("%a %-d %b").to_string(),
        day => day.strftime("%A").to_string(),
    };
    let degrees = |celsius: f64| div().flex_none().w(px(34.)).text_body(&style).child(region().temperature(celsius));
    let quiet = |icon: Icon, words: String, width: f32| -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .w(px(width))
            .gap(px(5.))
            .text_caption(&style)
            .child(icon.size(px(14.)))
            .child(words)
    };
    let falls = quiet(Icon::Named("umbrella"), words::millimetres(day.precipitation), 68.);
    let falls = if day.precipitation >= 0.1 { falls } else { div().flex_none().w(px(68.)) };
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .h(px(44.))
        .px(px(18.))
        .when(!is_first, |this| this.border_t_1().border_color(c.divider))
        .child(div().flex_none().w(px(88.)).text_strong(&style).child(name))
        .child(icon.size(px(26.)).painted())
        .when(!is_narrow, |this| {
            let words = div().w(px(148.)).flex_none().truncate().text_body(&style).text_color(c.text_secondary);
            this.child(words.child(day.sky.words()))
        })
        .child(falls)
        .child(degrees(day.low).text_right().text_color(c.text_secondary))
        .child(bar(day, low, high, cx))
        .child(degrees(day.high))
        .when(!is_narrow, |this| this.child(quiet(Icon::Named("wind"), format!("{:.0} m/s", day.wind.round()), 58.)))
}

/// From the coldest to the warmest of the day, on the same scale for all days.
fn bar(day: &WeatherDay, low: f64, high: f64, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let span = (high - low).max(1.);
    let across = |celsius: f64| ((celsius - low) / span) as f32;
    let (from, to) = (across(day.low), across(day.high));
    // Where it freezes on the bar.
    let (cold, warm) = (words::warmth(-1., &style), words::warmth(1., &style));
    let zero = (((0. - day.low) / (day.high - day.low).max(0.1)) as f32).clamp(-1., 2.);
    let shade = linear_gradient(90., linear_color_stop(cold, zero), linear_color_stop(warm, zero + 0.002));
    let width = (to - from).max(0.04);
    div().relative().flex_1().min_w(px(40.)).h(px(6.)).rounded_full().bg(style.colors.text.opacity(0.07)).child(
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(from.min(1. - width)))
            .w(relative(width))
            .rounded_full()
            .bg(shade),
    )
}
