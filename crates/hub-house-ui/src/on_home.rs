//! The house on Home, in as much room as there is for it.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Div, Pixels, Size, Window, div, px};
use hub_app::go_to;
use hub_client::protocol::house::Device;
use hub_ui::{
    ActiveStyle, Button, HomeTile, StyledText, TILE_ROW, high, region, tile_figure, tile_icon, tile_name, tile_number,
    tile_row, wide,
};
use hub_views::house::{AtHome, Note, Weight, at_home, notes};

use crate::{
    HOUSE, signs,
    state::{House, act},
};

/// With this much room, there is what to know, one below the other.
const ROWS: Pixels = px(200.);

/// Whether [`on_home`] has something to show.
pub fn has_devices(cx: &mut App) -> bool {
    House::of(cx).read(cx).loaded().ready().is_some_and(|all| !all.is_empty())
}

/// Whether there is something to know about them, such as that a door is open.
pub fn has_notes(cx: &mut App) -> bool {
    House::of(cx).read(cx).devices().is_some_and(|all| !notes(&all, region()).is_empty())
}

/// None while there are no devices. Whoever shows it needs [`follow_house`](crate::follow_house) too.
pub fn on_home(room: Size<Pixels>, cx: &mut App) -> Option<AnyElement> {
    let house = House::of(cx);
    let all = house.read(cx).devices().filter(|all| !all.is_empty())?;
    let AtHome { icon, warmth, words, is_danger } = at_home(&all, region());
    let known = notes(&all, region());
    let style = cx.style();
    let go = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(HOUSE.id, cx);
    let said = warmth.iter().map(|warmth| format!("{warmth} inside")).chain([words.replace('\n', ". ")]);
    let tile = HomeTile::new("house", format!("Smart home. {}", said.collect::<Vec<_>>().join(". ")), go);
    if HomeTile::inside(room).width >= ROWS && !known.is_empty() {
        let warmth = warmth.map(|warmth| div().flex_none().child(format!("{warmth} inside")).into_any_element());
        let most = HomeTile::rows(room);
        let rows = known.into_iter().take(most).enumerate().map(|(index, note)| told(index, note, &all, cx));
        let rows = div().flex().flex_col().children(rows.collect::<Vec<_>>());
        return Some(tile.child(tile_name("Smart home", warmth, cx)).child(rows).into_any_element());
    }
    let picture = tile_icon(signs::named(icon), px(32.), cx);
    let told = match warmth.filter(|_| !is_danger) {
        Some(warmth) => tile_figure(picture, warmth, words, cx),
        // How warm it is does not matter now, or nobody knows.
        None => {
            let color = if is_danger { style.colors.critical } else { style.colors.text };
            let words = div().text_strong(&style).text_color(color).line_clamp(3).text_ellipsis().child(words);
            div().flex().flex_col().flex_1().justify_between().child(picture).child(words)
        }
    };
    Some(tile.child(tile_name("Smart home", None, cx)).child(told).into_any_element())
}

/// The same as a widget on the desktop: how warm it is, and what there is to know.
pub fn widget(room: Size<Pixels>, cx: &mut App) -> Option<AnyElement> {
    /// How wide the temperature is beside the rest, for [`wide`].
    const WARMTH: f32 = 92.;
    let all = House::of(cx).read(cx).devices().filter(|all| !all.is_empty())?;
    let AtHome { icon, warmth, words, is_danger } = at_home(&all, region());
    let style = cx.style();
    let go = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(HOUSE.id, cx);
    let said = warmth.iter().map(|warmth| format!("{warmth} inside")).chain([words.replace('\n', ". ")]);
    let tile = HomeTile::new("house", format!("Smart home. {}", said.collect::<Vec<_>>().join(". ")), go);
    let color = if is_danger { style.colors.critical } else { style.colors.text };
    let picture = tile_icon(signs::named(icon), px(28.), cx).when(is_danger, |this| this.plain().text_color(color));
    let has_warmth = warmth.is_some();
    let number = match warmth {
        Some(warmth) => tile_number("Inside", warmth, cx),
        None => tile_name("Smart home", None, cx),
    };
    let is_wide = room.width - HomeTile::around().width >= ROWS;
    let known = notes(&all, region());
    if !is_wide || known.is_empty() {
        let top = div().flex().flex_none().justify_between().child(number).child(picture);
        let line = div().text_strong(&style).text_color(color).line_clamp(2).text_ellipsis();
        let line = line.child(known.first().map_or(words, |note| note.words.clone()));
        return Some(tile.justified().child(top).child(line).into_any_element());
    }
    let most = ((room.height - HomeTile::around().height + px(1.)) / high(TILE_ROW)).floor().max(1.) as usize;
    let rows = known.into_iter().take(most).enumerate().map(|(index, note)| told(index, note, &all, cx));
    let rows = div().flex().flex_col().flex_1().min_w_0().children(rows.collect::<Vec<_>>());
    let number = has_warmth.then(|| number.w(wide(WARMTH)));
    Some(tile.child(div().flex().flex_1().min_h_0().gap(px(12.)).children(number).child(rows)).into_any_element())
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
    let is_danger = note.weight == Weight::Danger;
    let icon = tile_icon(signs::named(note.icon), px(26.), cx);
    let icon = icon.when(is_danger, |this| this.plain().text_color(style.colors.critical));
    let button = button.map(IntoElement::into_any_element);
    tile_row(icon, note.words, "", style.colors.text_secondary, button, cx).h(high(TILE_ROW))
}
