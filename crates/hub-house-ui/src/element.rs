//! Devices between other things, such as the words of the AI or a screen that it built.

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, Context, Entity, SharedString, Window, div, px};
use hub_client::protocol::screens::Part;
use hub_elements_ui::Live;
use hub_ui::{ActiveStyle, StyledText, progress_ring};
use hub_views::house::{Asked, find};
use uuid::Uuid;

use crate::{automations::Glance, state::House, tile::Tiles};

/// Draws the parts that are about the house.
pub fn element(part: &Part, _: &mut Window, cx: &mut Context<Live>) -> Option<AnyView> {
    if let Part::Automation { id, code } = part {
        let (id, code) = (*id, *code);
        return Some(Live::with(cx, move |cx| Glance::new(id, code, cx)));
    }
    let Part::Devices { ids, room, floor, kind, title } = part.clone() else { return None };
    Some(Live::with(cx, |cx| {
        let house = House::of(cx);
        cx.observe(&house, |_, _, cx| cx.notify()).detach();
        Shown { house, ids, asked: Asked { room, floor, kind }, title: title.map(Into::into) }
    }))
}

struct Shown {
    house: Entity<House>,
    ids: Vec<Uuid>,
    asked: Asked,
    title: Option<SharedString>,
}

impl Render for Shown {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let house = self.house.read(cx);
        let found = house.devices().map(|all| find(&all, &house.layout(), &self.ids, &self.asked));
        let shown = match found {
            None => progress_ring("loading", px(24.), cx).into_any_element(),
            Some(found) if found.is_empty() => div()
                .text_body(&style)
                .text_color(style.colors.text_secondary)
                .child("No matching devices")
                .into_any_element(),
            Some(found) => Tiles::new("devices", found).into_any_element(),
        };
        let title = self.title.clone().map(|title| div().text_strong(&style).child(title));
        div().w_full().flex().flex_col().gap(px(10.)).children(title).child(shown)
    }
}
