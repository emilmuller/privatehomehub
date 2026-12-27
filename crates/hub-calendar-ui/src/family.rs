//! One day of everyone at home, with a row for each of them.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Pixels, Point, SharedString, Window, div, px};
use hub_app::Account;
use hub_client::protocol::{Person, calendar::Occurrence};
use hub_ui::{ActiveStyle, Picture, Reachable as _, Scrolls, StyledText, high};
use hub_views::calendar::plans::{Plan, plans_on};
use jiff::ZonedDateTime;

use crate::{
    board::{Board, Hands, LEAST, row_high},
    marks::marks,
    page::CalendarPage,
    photos::{share, strip},
    tint::Tint,
};

/// Between the board and the edges of the page.
const EDGE: f32 = 20.;
/// Rows share the height of the window, but nobody needs one that is higher than this.
fn highest() -> f32 {
    high(104.).into()
}

/// What is above the rows: the marks of the day, the weather and the hours.
fn head_high() -> f32 {
    high(130.).into()
}

pub fn draw(page: &CalendarPage, window: &mut Window, cx: &mut Context<CalendarPage>) -> AnyElement {
    let (width, height) = page.room.get();
    let width = width - 2. * EDGE;
    if width <= 0. {
        // Nobody has measured yet.
        return div().into_any_element();
    }
    let (day, now) = (page.day, ZonedDateTime::now().with_time_zone(page.zone.clone()));
    let me = cx.global::<Account>().me.person.id;
    let plans = plans_on(day, &page.zone, &page.visible(), &page.calendars, me);
    let people = people(page, cx);
    let high = share(page, 0.1, 72., 120.);
    let photos = strip(page, day, (width, high), window, cx).map(|it| div().pb(px(10.)).child(it));
    let head = head_high() + if photos.is_some() { high + 10. } else { 0. };
    let row = (height - head) / (people.len() + 1) as f32;
    let board = Board {
        hands: hands(cx),
        day,
        now: &now,
        people: &people,
        plans: &plans,
        forecast: page.forecast.ready().and_then(Option::as_ref),
        light: page.sky.on(day, &page.zone, cx),
        width,
        row: row.clamp(row_high(), highest()),
    };
    let board = board.draw(cx);
    let about_the_day = about_the_day(page, &plans, width, cx);
    div()
        .id("family")
        .size_full()
        .scrolls()
        .px(px(EDGE))
        .py(px(12.))
        .children(about_the_day)
        .children(photos)
        .child(div().when(width >= LEAST, |this| this.pt(px(4.))).child(board))
        .into_any_element()
}

/// Whoever looks comes first.
fn people(page: &CalendarPage, cx: &App) -> Vec<Person> {
    let me = cx.global::<Account>().me.person.id;
    let mut people = page.people.as_ref().clone();
    people.sort_by_key(|person| person.id != me);
    people
}

fn hands(cx: &Context<CalendarPage>) -> Hands {
    let page = cx.entity();
    let (opens, menus, ticks, adds) = (page.clone(), page.clone(), page.clone(), page);
    Hands {
        open: Rc::new(move |it, window, cx| opens.update(cx, |page, cx| page.open(it, window, cx))),
        menu: Some(Rc::new(move |it: &Occurrence, at: Point<Pixels>, window: &mut Window, cx: &mut App| {
            menus.update(cx, |page, cx| page.event_menu(it, at, window, cx));
        })),
        tick: Rc::new(move |it, cx| ticks.update(cx, |page, cx| page.tick_off(it, cx))),
        add: Some(Rc::new(move |person, hour, window, cx| {
            adds.update(cx, |page, cx| {
                let hour = i8::try_from(hour).unwrap_or(0);
                page.new_event_with(person, page.day.at(hour, 0, 0, 0), window, cx);
            });
        })),
    }
}

/// What takes nobody's time, such as a holiday, a birthday or the weather.
fn about_the_day(
    page: &CalendarPage,
    plans: &[Plan],
    width: f32,
    cx: &mut Context<CalendarPage>,
) -> Option<AnyElement> {
    let style = cx.style();
    let c = &style.colors;
    let days = plans.iter().filter(|plan| plan.is_mark).enumerate().map(|(index, plan)| {
        let (shown, tint) = (plan.occurrence.clone(), Tint::of(&plan.color, &style));
        div()
            .id(("mark", index))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(high(24.))
            .px(px(9.))
            .rounded_full()
            .bg(tint.soft)
            .text_caption(&style)
            .text_color(c.text)
            .hover(|this| this.bg(tint.soft_hover))
            .as_button(plan.title.clone(), cx)
            .on_click(cx.listener(move |this, _, window, cx| this.open(&shown, window, cx)))
            .children(plan.icon.as_ref().map(|icon| Picture::new(icon).size(px(15.))))
            .child(SharedString::from(plan.title.clone()))
            .into_any_element()
    });
    let mut all: Vec<_> = days.collect();
    all.extend(marks(page, page.day, 16., width, false, cx));
    // A narrow window only has the month at the top.
    let name = (width < LEAST).then(|| page.day.strftime("%A %-d").to_string());
    let name = name.map(|name| div().flex_none().pr(px(4.)).text_subtitle(&style).child(name).into_any_element());
    let all: Vec<_> = name.into_iter().chain(all).collect();
    let is_empty = all.is_empty();
    let line = div().flex().flex_wrap().items_center().gap(px(8.)).pb(px(8.)).children(all);
    (!is_empty).then(|| line.into_any_element())
}
