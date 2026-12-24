//! The day from midnight to midnight as one line: how light it is, what is on for whoever looks, and where it is now.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, BoxShadow, Div, Hsla, Pixels, Stateful, Window, black, div, point, px, relative, white,
};
use hub_app::Account;
use hub_calendar_ui::{Plan, open_event};
use hub_client::protocol::calendar::Look;
use hub_ui::ActiveStyle;
use jiff::ZonedDateTime;

use crate::{Today, board::about, hours::span};

/// How high the line is, and what is on it.
const LIGHT: Pixels = px(3.);
const ON: Pixels = px(7.);
/// Easier to hit than it looks.
const REACH: Pixels = px(28.);

/// As wide as whatever it is put in. A click does `on_click`, and one on something that is on opens
/// that.
pub fn day_line(today: &Today, on_click: impl Fn(&mut Window, &mut App) + 'static, cx: &App) -> Stateful<Div> {
    let light = cx.style().colors.text;
    let (now, day) = (ZonedDateTime::now(), today.date());
    let me = cx.global::<Account>().me.person.id;
    let is_mine = |plan: &&Plan| {
        !plan.is_mark && plan.occurrence.look == Look::Event && (plan.whose.is_empty() || plan.whose.contains(&me))
    };
    // Anybody in the room sees it.
    let plans = today.everybody.read(cx).on(day, cx).unwrap_or_default().into_iter().map(Plan::covered);
    let plans: Vec<_> = plans.collect();
    let on = plans.iter().filter(is_mine).enumerate().filter_map(|(index, plan)| {
        let (from, until) = span(day, plan, now.time_zone());
        // What lasts all day says nothing about when.
        (until - from < 24.).then(|| {
            let is_over = plan.occurrence.ends_at <= now.timestamp();
            let it = plan.occurrence.clone();
            div()
                .id(("on", index))
                .group("on")
                .role(gpui_kit::Role::Button)
                .aria_label(plan.title.clone())
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(from / 24.))
                .w(relative((until - from) / 24.))
                .min_w(px(8.))
                .flex()
                .items_center()
                .tooltip(about(plan, day))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    open_event(it.clone(), window, cx);
                })
                // A hair apart from what comes right after it.
                .child(
                    div().w_full().h(ON).pr(px(1.)).child(
                        div()
                            .size_full()
                            .rounded_full()
                            .bg(light.opacity(if is_over { 0.5 } else { 0.95 }))
                            .group_hover("on", |this| this.bg(light).shadow(vec![shine(light.opacity(0.6), 9.)])),
                    ),
                )
        })
    });
    let on: Vec<AnyElement> = on.map(IntoElement::into_any_element).collect();
    let is_today = day == now.date();
    let at = (f32::from(now.hour()) + f32::from(now.minute()) / 60.) / 24.;
    let gleam =
        div().absolute().inset_0().rounded_full().overflow_hidden().child(today.light(day, cx).gleam(0..24, light));
    div()
        .id("day-line")
        .relative()
        .h(REACH)
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(div().absolute().left_0().right_0().top((REACH - LIGHT) / 2.).h(LIGHT).child(gleam))
        .children(on)
        .when(is_today, |this| this.child(dot(at, REACH / 2., light)))
}

fn shine(color: Hsla, reach: f32) -> BoxShadow {
    BoxShadow { color, offset: point(px(0.), px(0.)), blur_radius: px(reach), spread_radius: px(0.), inset: false }
}

/// Where it is now, as a light. `down` is where its middle is.
fn dot(across: f32, down: Pixels, light: Hsla) -> Div {
    const SIZE: Pixels = px(11.);
    const HALO: Pixels = px(4.);
    let halo = SIZE + HALO * 2.;
    div()
        .absolute()
        .left(relative(across))
        .top(down - halo / 2.)
        .ml(-halo / 2.)
        .size(halo)
        .p(HALO)
        .rounded_full()
        .bg(light.opacity(0.2))
        .child(div().size_full().rounded_full().bg(light).shadow(vec![shine(light.opacity(0.7), 14.)]))
}

/// Says where it is now on a line with colours. `down` is where its middle is.
pub fn knob(across: f32, down: Pixels, color: Hsla) -> Div {
    const SIZE: Pixels = px(11.);
    div()
        .absolute()
        .left(relative(across))
        .top(down - SIZE / 2.)
        .ml(-SIZE / 2.)
        .size(SIZE)
        .rounded_full()
        .bg(color)
        .border(px(2.))
        .border_color(white())
        .shadow(vec![BoxShadow {
            color: black().opacity(0.35),
            offset: point(px(0.), px(1.)),
            blur_radius: px(3.),
            spread_radius: px(0.),
            inset: false,
        }])
}
