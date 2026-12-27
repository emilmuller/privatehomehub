//! Whether somebody always or never wants something where the hub chooses what to show, or leaves it to the hub.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, SharedString, px};
use hub_client::protocol::front::{HomeThing, Wish};
use hub_day_ui::Front;
use hub_ui::{ActiveStyle, Choice, Icon, Picked, row};
use hub_views::home::why;

const CHOICES: [Option<bool>; 3] = [None, Some(true), Some(false)];

/// A line of a card with that choice, and with why it is shown right now or why not.
pub fn wanted(thing: HomeThing, icon: Icon, name: impl Into<SharedString>, cx: &mut App) -> AnyElement {
    let front = Front::of(cx);
    let words = {
        let front = front.read(cx);
        let page = front.page();
        let placed = page.and_then(|page| page.things.iter().find(|placed| placed.thing == thing));
        let other = page.and_then(|page| page.others.iter().find(|other| other.thing == thing));
        match (placed, other) {
            (Some(placed), _) => format!("Shown now. {}", why(placed)),
            (None, Some(other)) => format!("Not shown now. {}", other.why),
            (None, None) => "Not shown now. There's nothing in it yet".to_owned(),
        }
    };
    let selected = CHOICES.iter().position(|choice| *choice == front.read(cx).wish(&thing).show);
    let names = ["Automatic", "Always", "Never"].map(Picked::from).to_vec();
    let id = SharedString::from(format!("wanted-{:?}-{}", thing.kind, thing.id));
    let pick = Choice::new(id, names, selected).width(px(130.)).on_pick(move |index, _, cx| {
        front.update(cx, |front, cx| {
            let wish = Wish { show: CHOICES[index], ..front.wish(&thing) };
            front.want(thing.clone(), wish, cx);
        });
    });
    let icon = icon.size(px(24.)).text_color(cx.style().colors.text_secondary);
    row(icon, name, words, vec![pick.into_any_element()], true, cx).into_any_element()
}
