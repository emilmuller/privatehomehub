//! What a window says below its page, like the status of any other program, because above the page something would be
//! hidden: that the hub doesn't answer, and what goes on right now.

use std::{cell::RefCell, collections::HashSet};

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, FontWeight, Global, Window, WindowId, div, px};
use hub_ui::{ActiveStyle, Button, Icon, Link, Reachable, StyledText, high, progress_ring, smooth};

use crate::{
    Account, HubIs, Line, Live, close_live, last_heard,
    live::{front_of, live_below},
    reveals,
    windows::last_window,
    words,
};

/// The most that are next to each other.
const MOST: usize = 3;

/// Shows what somebody can do while the hub does not answer. The app sets it.
pub struct OfflineHelp(pub fn(&mut Window, &mut App));

impl Global for OfflineHelp {}

/// The windows that say below their page what goes on, by themselves.
#[derive(Default)]
struct SayIt(RefCell<HashSet<WindowId>>);

impl Global for SayIt {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(SayIt::default());
}

/// Whether somebody uses a window that says below its page what goes on. A dialog in front of it is a part of it.
pub(crate) fn is_said_below(cx: &App) -> bool {
    cx.active_window().is_some()
        && last_window(cx).is_some_and(|window| cx.global::<SayIt>().0.borrow().contains(&window))
}

/// Everything that a window says below its page.
pub fn lines_below(window: &Window, cx: &App) -> Div {
    div().flex_none().w_full().child(connection_line(cx)).child(live_line(window, cx))
}

fn line(cx: &App) -> Div {
    let style = cx.style();
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .h(high(28.))
        .px(px(14.))
        .border_t_1()
        .border_color(style.colors.divider)
        .text_caption(&style)
}

/// Says that the hub does not answer, and from when everything is.
fn connection_line(cx: &App) -> impl IntoElement + use<> {
    let is_looking = *cx.global::<HubIs>() == HubIs::Away && Account::is_in(cx);
    let looking = is_looking.then(|| {
        line(cx)
            .child(progress_ring("looking", px(12.), cx))
            .child(div().min_w_0().truncate().child(match last_heard(cx) {
                Some(from) => format!("Can't connect to your hub. Last updated {}. Retrying…", words::at(from)),
                None => "Can't connect to your hub. Retrying…".into(),
            }))
            .children(cx.try_global::<OfflineHelp>().map(|help| {
                let show = help.0;
                Link::new("offline-help", "Help", move |_, window, cx| show(window, cx)).in_text()
            }))
    });
    smooth("hub-is-away").children(looking)
}

/// What goes on right now, see [`Live`]. Above other programs, a pill says it instead.
pub fn live_line(window: &Window, cx: &App) -> impl IntoElement + use<> {
    let here = window.window_handle().window_id();
    if let Some(say_it) = cx.try_global::<SayIt>() {
        say_it.0.borrow_mut().insert(here);
    }
    let all = live_below(here, cx);
    let all = (!all.is_empty()).then(|| line(cx).gap(px(20.)).children(all.iter().take(MOST).map(|one| said(one, cx))));
    smooth("goes-on").children(all)
}

fn said(live: &Live, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let Line { title, words } = live.says.line(reveals(cx)).clone();
    let id = &live.id;
    let open = live.open.clone();
    let deeds = live.deeds.iter().enumerate().map(|(index, deed)| {
        let then = deed.then.clone();
        deed.button(id, index).on_click(move |_, _, cx| then(cx))
    });
    let closes = id.clone();
    let close = Button::icon_only(format!("{id} close"), Icon::Close, "Dismiss").small();
    let words = div()
        .id(id.clone())
        .flex()
        .items_center()
        .gap(px(8.))
        .min_w_0()
        .h(high(22.))
        .px(px(6.))
        .mx(px(-6.))
        .rounded(style.metrics.control_radius)
        .hover(|this| this.bg(c.subtle_hover))
        .active(|this| this.bg(c.subtle_pressed))
        .as_button(format!("{title}, {words}"), cx)
        .on_click(move |_, _, cx| open(cx))
        .child(front_of(&live.front, 14., cx))
        .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(c.text).child(title))
        .when(!words.is_empty(), |this| {
            this.child(div().min_w_0().truncate().text_color(c.text_secondary).child(words))
        });
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_w_0()
        .child(words)
        .children(deeds)
        .child(close.on_click(move |_, _, cx| close_live(&closes, cx)))
}
