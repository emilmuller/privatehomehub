//! Devices between other things, such as the words of the AI or a screen that it built.

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, Context, Entity, SharedString, Window, div, px};
use hub_client::protocol::{
    house::{Device, DeviceKind},
    screens::Part,
};
use hub_elements_ui::Live;
use hub_ui::{ActiveStyle, StyledText, progress_ring};
use uuid::Uuid;

use crate::{state::House, tile::Tiles};

/// Draws the parts that are about the house.
pub fn element(part: &Part, _: &mut Window, cx: &mut Context<Live>) -> Option<AnyView> {
    let Part::Devices { ids, room, kind, title } = part.clone() else { return None };
    Some(Live::with(cx, |cx| {
        let house = House::of(cx);
        cx.observe(&house, |_, _, cx| cx.notify()).detach();
        Shown { house, ids, room, kind, title: title.map(Into::into) }
    }))
}

struct Shown {
    house: Entity<House>,
    ids: Vec<Uuid>,
    room: Option<String>,
    kind: Option<DeviceKind>,
    title: Option<SharedString>,
}

impl Shown {
    /// Those that were asked for by name, in that order. Otherwise all that fit and are worth seeing.
    fn find(&self, all: Vec<Device>) -> Vec<Device> {
        if !self.ids.is_empty() {
            return self.ids.iter().filter_map(|id| all.iter().find(|device| device.id == *id).cloned()).collect();
        }
        let fits = |device: &Device| {
            let room = device.room.as_deref().unwrap_or_default();
            self.room.as_ref().is_none_or(|wanted| wanted.eq_ignore_ascii_case(room))
                && self.kind.is_none_or(|kind| kind == device.kind)
                && !device.hidden
                && !device.minor
        };
        let mut found: Vec<Device> = all.into_iter().filter(fits).collect();
        found.sort_by_key(|device| (device.kind, device.name.to_lowercase()));
        found
    }
}

impl Render for Shown {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let found = self.house.read(cx).devices().map(|all| self.find(all));
        let shown = match found {
            None => progress_ring("loading", px(24.), cx).into_any_element(),
            Some(found) if found.is_empty() => div()
                .text_body(&style)
                .text_color(style.colors.text_secondary)
                .child("There is nothing like that in the house")
                .into_any_element(),
            Some(found) => Tiles::new("devices", found).into_any_element(),
        };
        let title = self.title.clone().map(|title| div().text_strong(&style).child(title));
        div().w_full().flex().flex_col().gap(px(10.)).children(title).child(shown)
    }
}
