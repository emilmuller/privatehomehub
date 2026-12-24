//! The light of the day from midnight to midnight, with what is on for whoever looks, and where it is now.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, BoxShadow, Div, Hsla, Pixels, Window, black, div, point, px, relative, white};
use hub_app::Account;
use hub_calendar_ui::{Plan, Tint};
use hub_client::protocol::calendar::Look;
use hub_ui::{ActiveStyle, motion::Fades};
use jiff::ZonedDateTime;

use crate::{Today, hours::span};

/// How high the light is, and what is on below it.
const LIGHT: Pixels = px(5.);
const ON: Pixels = px(4.);

/// Goes on the upper edge of a sheet, from side to side. A click does `on_click`. It is not `needed` while the sheet
/// itself shows the light of the day.
pub fn ribbon(today: &Today, needed: bool, on_click: impl Fn(&mut Window, &mut App) + 'static, cx: &App) -> AnyElement {
    let style = cx.style();
    let (now, day) = (ZonedDateTime::now(), today.date());
    let me = cx.global::<Account>().me.person.id;
    let is_mine = |plan: &&Plan| {
        !plan.is_mark && plan.occurrence.look == Look::Event && (plan.whose.is_empty() || plan.whose.contains(&me))
    };
    let plans = today.everybody.read(cx).on(day, cx).unwrap_or_default();
    let bars = plans.iter().filter(is_mine).filter_map(|plan| {
        let (from, until) = span(day, plan, now.time_zone());
        // What lasts all day says nothing about when.
        (until - from < 24.).then(|| {
            let tint = Tint::of(&plan.color, &style);
            let tint = if plan.occurrence.ends_at <= now.timestamp() { tint.faded(&style) } else { tint };
            div()
                .absolute()
                .left(relative(from / 24.))
                .w(relative((until - from) / 24.))
                .min_w(px(6.))
                .h_full()
                .rounded_full()
                .bg(tint.solid)
        })
    });
    let bars: Vec<_> = bars.collect();
    let is_today = day == now.date();
    let at = (f32::from(now.hour()) + f32::from(now.minute()) / 60.) / 24.;
    div()
        .id("ribbon")
        .role(gpui_kit::Role::Button)
        .aria_label("Everybody's day")
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        // Easier to hit than it looks.
        .h(px(18.))
        .when(needed, |this| this.cursor_pointer().on_click(move |_, window, cx| on_click(window, cx)))
        .child(div().relative().h(LIGHT).w_full().child(today.light(day, cx).band(0..24, style.dark)))
        .child(div().relative().mt(px(3.)).h(ON).w_full().children(bars))
        .when(is_today, |this| this.child(knob(at, LIGHT / 2., style.colors.accent)))
        .shown("ribbon-shown", needed)
        .into_any_element()
}

/// Says where it is now. `down` is where its middle is.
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
