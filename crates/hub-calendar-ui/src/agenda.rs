use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, SharedString, Window, div, px};
use hub_client::protocol::calendar::Occurrence;
use hub_ui::{ActiveStyle, Icon, PAGE_WIDTH, Scrolls, StyledText, page_column, pt, region, wide};
use hub_views::calendar::ahead::done;
use jiff::civil::Date;

use crate::{
    layout,
    month::event,
    page::{CalendarPage, Tints},
    photos::{share, strip},
    tasks::{circle, faces},
    words,
};

/// What is coming, day by day.
pub fn draw(page: &CalendarPage, window: &mut Window, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let (from, to) = page.range();
    let tints = page.tints(cx);
    let mut days: Vec<(Date, Vec<Occurrence>)> = Vec::new();
    let mut coming: Vec<(Date, Occurrence)> = page
        .visible()
        .into_iter()
        .filter_map(|occurrence| {
            let (first, last) = layout::days(&occurrence, &page.zone);
            (last >= from && first < to).then(|| (first.max(from), occurrence))
        })
        .collect();
    coming.sort_by_key(|(day, occurrence)| (*day, done(occurrence), !layout::is_bar(occurrence), occurrence.starts_at));
    for (day, occurrence) in coming {
        match days.last_mut() {
            Some((last, list)) if *last == day => list.push(occurrence),
            _ => days.push((day, vec![occurrence])),
        }
    }
    // A day with nothing but photos is worth a look, too.
    for day in (0..(to - from).get_days()).map(|days| words::days_after(from, days)) {
        if let Err(place) = days.binary_search_by_key(&day, |(day, _)| *day)
            && page.photos(day).is_some()
        {
            days.insert(place, (day, vec![]));
        }
    }
    let empty = days.is_empty();
    div()
        .id("agenda")
        .size_full()
        .scrolls()
        .when(empty, |this| {
            this.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .pt(px(96.))
                    .child(Icon::Calendar.size(px(40.)).text_color(style.colors.text_tertiary))
                    .child(div().text_subtitle(&style).child("No events"))
                    .child(
                        div()
                            .text_body(&style)
                            .text_color(style.colors.text_secondary)
                            .child("No events in the next six weeks. Type at the top to add one."),
                    ),
            )
        })
        .child(page_column().gap(px(10.)).px(px(20.)).py(px(16.)).children(
            days.into_iter().map(|(day, list)| draw_day(page, day, list, &tints, window, cx)).collect::<Vec<_>>(),
        ))
        .into_any_element()
}

fn draw_day(
    page: &CalendarPage,
    day: Date,
    list: Vec<Occurrence>,
    tints: &Tints,
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let is_today = day == page.today;
    let distance = match (day - page.today).get_days() {
        0 => "Today".to_owned(),
        1 => "Tomorrow".to_owned(),
        days if days > 1 => format!("in {days} days"),
        _ => String::new(),
    };
    let rows = list.iter().enumerate().map(|(index, occurrence)| row(page, day, index, occurrence, tints, cx));
    let rows: Vec<AnyElement> = rows.collect();
    // Beside the date, on a page that does not get wider than people like to read.
    let size = (page.room.get().0.min(PAGE_WIDTH.as_f32()) - 160., share(page, 0.1, 84., 130.));
    let photos = strip(page, day, size, window, cx).map(|it| div().px(px(10.)).py(px(6.)).child(it));
    div()
        .flex()
        .gap(px(16.))
        .child(
            div()
                .flex()
                .flex_none()
                .w(wide(116.))
                .pt(px(8.))
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(pt(32.))
                        .rounded_full()
                        .text_subtitle(&style)
                        .when(is_today, |this| this.bg(c.today).text_color(c.on_today))
                        .child(day.day().to_string()),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .pt(px(3.))
                        .text_caption(&style)
                        .child(div().text_color(c.text).child(day.strftime("%a, %b").to_string()))
                        .child(distance),
                ),
        )
        .child(div().flex_1().min_w_0().border_t_1().border_color(c.divider).py(px(4.)).children(rows).children(photos))
        .into_any_element()
}

fn row(
    page: &CalendarPage,
    day: Date,
    index: usize,
    occurrence: &Occurrence,
    tints: &Tints,
    cx: &mut Context<CalendarPage>,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let tint = tints.of(occurrence, cx);
    let time = |moment| region().time(page.zone.to_datetime(moment).time());
    let when = if layout::is_bar(occurrence) {
        let (_, last) = layout::days(occurrence, &page.zone);
        if last > day {
            format!("until {}", last.strftime("%-d %b"))
        } else if done(occurrence).is_some() {
            "Task".into()
        } else {
            "All day".into()
        }
    } else {
        format!("{} to {}", time(occurrence.starts_at), time(occurrence.ends_at))
    };
    let calendar = page.calendar(occurrence.calendar).map(|calendar| calendar.details.name.clone());
    event(SharedString::from(format!("agenda-{day}-{index}")), page, occurrence, tint, |_| 0, cx)
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(px(32.))
        .px(px(10.))
        .rounded(style.metrics.control_radius)
        .hover(|this| this.bg(c.subtle_hover))
        .child(div().flex_none().w(px(4.)).h(px(22.)).rounded_full().bg(tint.plain))
        .child(div().flex_none().w(px(116.)).text_caption(&style).child(when))
        .child(
            div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(8.))
                .children(match done(occurrence) {
                    Some(_) => circle(occurrence, 18., tints.of(occurrence, cx), cx),
                    None => page.icon(occurrence, 20.).map(IntoElement::into_any_element),
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_body(&style)
                        .when(done(occurrence) == Some(true), |this| this.line_through().text_color(c.text_tertiary))
                        .child(occurrence.title.clone()),
                )
                .when(done(occurrence).is_some(), |this| this.children(faces(page, occurrence, 20.))),
        )
        .when(!occurrence.location.is_empty(), |this| {
            this.child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(4.))
                    .text_caption(&style)
                    .child(Icon::Place.size(px(12.)))
                    .child(div().truncate().child(occurrence.location.clone())),
            )
        })
        .child(div().flex_1())
        .children(calendar.map(|name| div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(name)))
        .into_any_element()
}
