//! The house on Home, in as much room as there is for it.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Div, Pixels, Size, Window, div, px};
use hub_app::go_to;
use hub_client::protocol::house::Device;
use hub_ui::{
    ActiveStyle, Button, HomeTile, StyledText, TILE_NAME, high, sign, tile_figure, tile_message, tile_name, wide,
};

use crate::{
    HOUSE,
    notes::{AtHome, Note, Weight, at_home, notes},
    state::{House, act},
};

/// How high one thing to know is.
const ROW: f32 = 36.;
/// With this much room in a low tile, what there is to know stands beside how warm it is.
const BESIDE: Pixels = px(300.);

/// Whether [`on_home`] has something to show.
pub fn has_devices(cx: &mut App) -> bool {
    House::of(cx).read(cx).loaded().ready().is_some_and(|all| !all.is_empty())
}

/// None while there are no devices. Whoever shows it needs [`follow_house`](crate::follow_house) too.
pub fn on_home(room: Size<Pixels>, cx: &mut App) -> Option<AnyElement> {
    let house = House::of(cx);
    let all = house.read(cx).devices().filter(|all| !all.is_empty())?;
    let AtHome { icon, warmth, words, is_danger } = at_home(&all);
    let known = notes(&all);
    let style = cx.style();
    let go = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(HOUSE.id, cx);
    let said = warmth.iter().map(|warmth| format!("{warmth} inside")).chain([words.replace('\n', ". ")]);
    let tile = HomeTile::new("house", format!("Smart home. {}", said.collect::<Vec<_>>().join(". ")), go);
    let inside = HomeTile::inside(room);
    let picture = |size: f32| icon.size(px(size)).painted();
    if !HomeTile::is_tall(room) || known.is_empty() {
        let told = match (warmth, is_danger) {
            // Everything that fits beside how warm it is, with what somebody can do about it.
            (Some(warmth), false) if inside.width >= BESIDE && !known.is_empty() => {
                let warm = tile_figure(warmth, "Inside", picture(40.), cx).w(wide(138.)).flex_none();
                let rows = known.into_iter().take(2).enumerate().map(|(index, note)| told(index, note, &all, cx));
                let rows = div().flex().flex_col().flex_1().min_w_0().children(rows.collect::<Vec<_>>());
                div().size_full().flex().items_center().gap(px(24.)).child(warm).child(rows)
            }
            // How warm it is does not matter now.
            (Some(warmth), false) => tile_figure(warmth, words, picture(40.), cx),
            (_, true) => tile_message(sign(picture(24.), cx), words, "", room, cx).text_color(style.colors.critical),
            (None, false) => tile_message(sign(picture(24.), cx), "Smart home", words, room, cx),
        };
        return Some(tile.child(told).into_any_element());
    }
    let most = ((inside.height - TILE_NAME - px(8.)) / high(ROW)).floor().max(1.) as usize;
    let warmth = warmth.map(|warmth| div().flex_none().text_strong(&style).child(warmth).into_any_element());
    let rows = known.into_iter().take(most).enumerate().map(|(index, note)| told(index, note, &all, cx));
    let rows = div().flex().flex_col().children(rows.collect::<Vec<_>>());
    Some(tile.child(tile_name(HOUSE.icon, "Smart home", warmth, cx)).child(rows).into_any_element())
}

/// One thing to know, and what to do about it right there.
fn told(index: usize, note: Note, all: &[Device], cx: &App) -> Div {
    let style = cx.style();
    let devices: Vec<Device> = all.iter().filter(|device| note.devices.contains(&device.id)).cloned().collect();
    let button = note.act.map(|(label, command)| {
        Button::new(("do", index), label).small().on_click(move |_, window, cx| {
            cx.stop_propagation();
            for device in &devices {
                act(device, command.clone(), window, cx);
            }
        })
    });
    let words = div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_body(&style)
        .when(note.weight == Weight::Danger, |this| this.text_color(style.colors.critical))
        .child(note.words);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .h(high(ROW))
        .child(note.icon.size(px(22.)).painted())
        .child(words)
        .children(button)
}
