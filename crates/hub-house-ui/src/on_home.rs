//! The house on Home, in as much room as there is for it.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Div, Stateful, Window, div, px};
use hub_app::go_to;
use hub_client::protocol::{front::HomeSize, house::Device};
use hub_ui::{ActiveStyle, Button, FRONT, Icon, StyledText, Tile, front, two_lines};

use crate::{
    HOUSE,
    notes::{AtHome, Note, Weight, in_two_lines, notes, warm_inside},
    state::{House, act},
};

/// So many things to know about it, one below the other.
const ROWS: usize = 4;

/// None while there are no devices. Whoever shows it needs [`follow_house`](crate::follow_house) too.
pub fn on_home(size: HomeSize, cx: &mut App) -> Option<AnyElement> {
    let house = House::of(cx);
    let all = house.read(cx).devices().filter(|all| !all.is_empty())?;
    let known = notes(&all);
    if size == HomeSize::Small || known.is_empty() {
        let AtHome { icon, big, small } = in_two_lines(&all);
        let words = two_lines(front(icon.size(px(32.)).painted()), big.clone(), small.clone(), false, cx);
        return Some(Tile::new("house", format!("Smart home. {big}. {small}"), go).child(words).into_any_element());
    }
    let warm = warm_inside(&all).map(|words| row("warmth", Icon::Named("temperature"), words, false, cx));
    let rows = known.into_iter().take(ROWS).enumerate().map(|(index, note)| told(index, note, &all, cx));
    Some(div().flex().flex_col().children(rows.collect::<Vec<_>>()).children(warm).into_any_element())
}

fn go(_: &ClickEvent, _: &mut Window, cx: &mut App) {
    go_to(HOUSE.id, cx);
}

/// One thing to know, and what to do about it right there.
fn told(index: usize, note: Note, all: &[Device], cx: &App) -> Stateful<Div> {
    let devices: Vec<Device> = all.iter().filter(|device| note.devices.contains(&device.id)).cloned().collect();
    let button = note.act.map(|(label, command)| {
        Button::new(("do", index), label).small().on_click(move |_, window, cx| {
            cx.stop_propagation();
            for device in &devices {
                act(device, command.clone(), window, cx);
            }
        })
    });
    row(("note", index), note.icon, note.words, note.weight == Weight::Danger, cx).children(button)
}

/// As high as a button with a little around it. The words begin where they do in a [`Tile`].
fn row(
    id: impl Into<gpui_kit::ElementId>,
    icon: Icon,
    words: String,
    is_danger: bool,
    cx: &App,
) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let icon = div().flex().flex_none().justify_center().w(FRONT).child(icon.size(px(24.)).painted());
    div()
        .id(id)
        .role(gpui_kit::Role::Link)
        .aria_label(words.clone())
        .flex()
        .items_center()
        .gap(px(12.))
        .h(px(40.))
        .px(px(12.))
        .rounded(style.metrics.control_radius)
        .hover(|this| this.bg(c.subtle_hover))
        .active(|this| this.bg(c.subtle_pressed))
        .on_click(go)
        .child(icon)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_body(&style)
                .when(is_danger, |this| this.text_color(c.critical))
                .child(words),
        )
}
