//! Drawings in a design.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Bounds, Pixels, SharedString, Size, div, point, px, size};
use hub_client::protocol::{
    design::{Drawing, Tone},
    screens::Act,
};
use hub_design::Use;
use resvg::usvg;

use super::{
    Around, Artist, FRAME,
    look::{Change, GENTLE, QUICK, hsla},
    picture, told, with_tooltip,
};

/// What is known about a drawing that was drawn before.
pub struct Drawn {
    change: Change<String>,
    room: Size<Pixels>,
    spots: Vec<Spot>,
    pub round: u64,
}

/// A shape that somebody can press.
#[derive(Clone)]
struct Spot {
    place: Bounds<Pixels>,
    press: Option<Act>,
    about: Option<String>,
}

impl Artist<'_, '_, '_, '_> {
    pub(super) fn drawing(
        &mut self,
        drawing: &Drawing,
        path: &str,
        turned: f32,
        spins: bool,
        around: &Around,
    ) -> AnyElement {
        let path = format!("{path} drawing");
        let round = self.state.round;
        let place = div().relative().size_full().child(self.measured(&path));
        let Some(room) = self.size_of(&path) else {
            // It has to be known before anything can be drawn, and so that it stays known.
            return place.into_any_element();
        };
        let spins = spins && !self.draw.cx.reduce_motion();
        let turned = if spins {
            self.changes = self.changes.min(FRAME * 2);
            turned + self.now.as_millisecond().rem_euclid(1000) as f32 * 0.36
        } else {
            turned
        };
        let same = self.scheme.paint(around.words.ink(None), Use::Shape, &around.on);
        let ink = |ink: hub_client::protocol::design::Ink, is_words: bool| {
            let color = match ink.tone {
                Tone::Same => same.faded(ink.opacity),
                _ => self.scheme.paint(ink, if is_words { Use::LargeWords } else { Use::Shape }, &around.on),
            };
            color.to_string()
        };
        let sides = [room.width.as_f32().round().max(1.), room.height.as_f32().round().max(1.)];
        let drawn = hub_design::svg(drawing, Some(sides), self.now, turned, &ink);
        self.changes = self.changes.min(drawn.changes);
        let is_moving = drawn.changes != u64::MAX || spins;
        let known = self.state.drawings.remove(&path);
        let is_still = self.draw.cx.reduce_motion() || is_moving && !self.is_new;
        let known = match known {
            Some(known) if known.room == room && known.change.to == drawn.svg => Drawn { round, ..known },
            Some(known) if known.room == room && !is_still => {
                let from = between(&known.change).unwrap_or_else(|| known.change.to.clone());
                let lasts = if self.is_new { GENTLE } else { QUICK };
                let spots = spots(&drawn);
                Drawn { change: Change::from(from, drawn.svg, lasts, round), room, spots, round }
            }
            _ => {
                let spots = spots(&drawn);
                Drawn { change: Change::still(drawn.svg, round), room, spots, round }
            }
        };
        let svg = match between(&known.change) {
            Some(svg) => {
                self.changes = 0;
                svg
            }
            None => known.change.to.clone(),
        };
        let spots = known.spots.clone();
        self.state.drawings.insert(path.clone(), known);
        let image = self.picture(&path, svg, room);
        let place = place.children(image.map(|image| picture::shown(image, Default::default())));
        let spots = spots.into_iter().enumerate().map(|(index, spot)| self.spot(spot, &format!("{path} {index}")));
        place.children(spots.collect::<Vec<_>>()).into_any_element()
    }

    fn spot(&self, spot: Spot, id: &str) -> AnyElement {
        let press = spot.press.filter(|press| !self.is_chosen(press));
        let light = hsla(self.scheme.text.faded(0.08));
        let this = div()
            .id(SharedString::from(id.to_owned()))
            .absolute()
            .left(spot.place.left())
            .top(spot.place.top())
            .w(spot.place.size.width)
            .h(spot.place.size.height)
            .rounded(px(6.));
        let this = match told(spot.about.as_deref(), press.as_ref()) {
            Some(words) => with_tooltip(this, words),
            None => this,
        };
        match press {
            Some(press) => this
                .role(gpui_kit::Role::Button)
                .aria_label(spot.about.unwrap_or_default())
                .cursor_pointer()
                .hover(move |this| this.bg(light))
                .on_click(self.press(press))
                .into_any_element(),
            None => this.into_any_element(),
        }
    }
}

/// The drawing on its way from one to the next, unless it has arrived.
fn between(change: &Change<String>) -> Option<String> {
    let share = change.share();
    let (from, to) = change.ends();
    if share >= 1. { None } else { hub_design::between(from, to, share) }
}

/// Where the shapes are that can be pressed. Words have no place of their own here, because nothing is known of their font.
fn spots(drawn: &hub_design::Drawn) -> Vec<Spot> {
    if drawn.spots.is_empty() {
        return Vec::new();
    }
    let Ok(tree) = usvg::Tree::from_str(&drawn.svg, &usvg::Options::default()) else { return Vec::new() };
    let place = |id: &str| {
        let bounds = tree.node_by_id(id)?.abs_stroke_bounding_box();
        let (left, top) = (px(bounds.x()), px(bounds.y()));
        Some(Bounds::new(point(left, top), size(px(bounds.width()), px(bounds.height()))))
    };
    let each = drawn.spots.iter().filter_map(|(id, shape)| {
        Some(Spot { place: place(id)?, press: shape.press.clone(), about: shape.about.clone() })
    });
    each.collect()
}
