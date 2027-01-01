//! Widgets as they will be on the desktop or on Home, for somebody who chooses one: each with a button that puts it there, or
//! takes it away again. [`Offer`] is one that somebody may not know of yet, and stands wherever people look for things to
//! open.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, Entity, Pixels, SharedString, Window, div, px};
use hub_client::protocol::front::Wish;
use hub_day_ui::Front;
use hub_screens_ui::Brought;
use hub_ui::{ActiveStyle, Button, Kind as Look, Reachable, StyledText, TILE_RADIUS, high, on_desktop};

use crate::{
    face::Face,
    kinds::{Extent, Kind},
    widgets::Widgets,
};

/// Whether a widget of this size is there, and what puts it there or takes it away again: on the desktop, or on Home where
/// that is what a computer has. Home always shows what needs attention, so nobody can choose that.
fn put(kind: &Kind, extent: Extent, cx: &mut App) -> Option<(bool, Rc<dyn Fn(&mut App)>)> {
    if on_desktop::has_place(cx) {
        let is_there = Widgets::of(cx).read(cx).has(kind, extent).is_some();
        let kind = kind.clone();
        let turn_over = move |cx: &mut App| {
            Widgets::of(cx).update(cx, |widgets, cx| widgets.turn_over(kind.clone(), extent, cx));
        };
        return Some((is_there, Rc::new(turn_over)));
    }
    let (thing, front, size) = (kind.thing()?, Front::of(cx), extent.on_home());
    let is_there = front.read(cx).things().iter().any(|placed| placed.thing == thing && placed.size == size);
    let turn_over = move |cx: &mut App| {
        front.update(cx, |front, cx| match is_there {
            true => front.hide(thing.clone(), cx),
            false => front.want(thing.clone(), Wish { show: Some(true), size: Some(size) }, cx),
        });
    };
    Some((is_there, Rc::new(turn_over)))
}

/// How high the line with the name is, and the room above it.
const NAME: f32 = 24.;
const ABOVE_NAME: Pixels = px(8.);

/// One of them, with `name` below it.
pub fn sample(face: &Entity<Face>, kind: &Kind, extent: Extent, name: SharedString, cx: &mut App) -> AnyElement {
    let style = cx.style();
    let room = extent.sample(cx);
    let put = put(kind, extent, cx);
    let id = |part: &str| SharedString::from(format!("{part}-{kind:?}-{extent:?}"));
    let sample =
        div().relative().w(room.width).h(room.height).rounded(TILE_RADIUS).bg(style.colors.card).child(face.clone());
    let below = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(6.))
        .h(high(NAME))
        .pl(px(4.))
        .child(div().min_w_0().truncate().text_note(&style).child(name.clone()));
    let whole = div().flex().flex_col().flex_none().w(room.width).gap(ABOVE_NAME);
    let Some((is_there, press)) = put else {
        let cover = div().absolute().inset_0().block_mouse_except_scroll();
        return whole.child(sample.child(cover)).child(below).into_any_element();
    };
    let press = move |_: &ClickEvent, _: &mut Window, cx: &mut App| press(cx);
    // It only shows how it will look, so all of it does the same as the button.
    let cover = div()
        .id(id("cover"))
        .announced(format!("{name}. {}", if is_there { "Remove" } else { "Add" }))
        .absolute()
        .inset_0()
        .block_mouse_except_scroll()
        .rounded(TILE_RADIUS)
        .hover(|this| this.bg(style.colors.subtle_hover))
        .on_click(press.clone());
    let button = match is_there {
        true => Button::new(id("remove"), "Remove").kind(Look::Subtle),
        false => Button::new(id("add"), "Add"),
    };
    whole.child(sample.child(cover)).child(below.child(button.small().on_click(press))).into_any_element()
}

/// One that is not on the desktop yet.
#[derive(Clone)]
pub struct Offer {
    pub name: SharedString,
    kind: Kind,
    extent: Extent,
    face: Entity<Face>,
}

impl Offer {
    /// As many as fit next to each other, the smallest first because there are more of them then. There are none for
    /// whoever has already chosen widgets, or does not want any. They stay the same while somebody adds one.
    pub fn some<V: 'static>(fits: impl Fn(&[Pixels]) -> bool, cx: &mut Context<V>) -> Vec<Self> {
        if !has_offers(cx) {
            return Vec::new();
        }
        let widgets = Widgets::of(cx);
        cx.observe(&widgets, |_, _, cx| cx.notify()).detach();
        let mut kinds = Kind::all(cx);
        // One list says enough about all of them, if it is one that everybody has.
        let is_brought = |kind: &Kind| matches!(kind, Kind::Brought { .. });
        let list = kinds.iter().find(|kind| is_brought(kind) && kind.is_for_all(cx)).cloned();
        // Somebody who hasn't chosen anything yet has no use for a list of all lamps, either.
        kinds.retain(|kind| !is_brought(kind) && !matches!(kind, Kind::Device(_)));
        let after_wall = kinds.iter().position(|kind| *kind == Kind::Wall).map_or(0, |at| at + 1);
        kinds.splice(after_wall..after_wall, list);
        kinds.retain(|kind| !widgets.read(cx).shows(kind));
        kinds.sort_by_key(|kind| kind.extents(cx)[0] != Extent::Small);
        let mut widths = Vec::new();
        let mut offers = Vec::new();
        for kind in kinds {
            let (extent, Some(name)) = (kind.extents(cx)[0], kind.name(cx)) else { continue };
            widths.push(extent.room().width);
            if fits(&widths) {
                let face = cx.new(|cx| Face::new(kind.clone(), extent.room(), cx));
                offers.push(Self { name, kind, extent, face });
            } else {
                widths.pop();
            }
        }
        offers
    }

    /// Runs `then` when the hub has said what programs bring, unless it has said so already. Until then, [`Self::some`]
    /// doesn't know all of them.
    pub fn when_known<V: 'static>(cx: &mut Context<V>, then: impl Fn(&mut V, &mut Context<V>) + 'static) {
        let brought = Brought::all(cx);
        if brought.read(cx).is_known() || !has_offers(cx) {
            return;
        }
        let mut is_told = false;
        cx.observe(&brought, move |this, brought, cx| {
            if !is_told && brought.read(cx).is_known() {
                is_told = true;
                then(this, cx);
            }
        })
        .detach();
    }

    pub fn width(&self) -> Pixels {
        self.extent.room().width
    }

    /// How high each of them is, with its name. The first extent of a kind is never a large one.
    pub fn height() -> Pixels {
        Extent::Small.room().height + ABOVE_NAME + high(NAME)
    }

    /// Puts it on the desktop, or takes it away again.
    pub fn press(&self, cx: &mut App) {
        Widgets::of(cx).update(cx, |widgets, cx| widgets.turn_over(self.kind.clone(), self.extent, cx));
    }

    pub fn draw(&self, cx: &mut App) -> AnyElement {
        sample(&self.face, &self.kind, self.extent, self.name.clone(), cx)
    }
}

/// Whether somebody may not know yet what there is.
pub fn has_offers(cx: &mut App) -> bool {
    on_desktop::has_place(cx) && !Widgets::of(cx).read(cx).is_known()
}

/// Shows no more offers to whoever is signed in.
pub fn offer_no_more(cx: &mut App) {
    Widgets::of(cx).update(cx, |widgets, cx| widgets.know(cx));
}
