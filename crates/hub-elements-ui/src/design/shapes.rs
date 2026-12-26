//! Drawings in a design.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Bounds, Pixels, SharedString, Size, div, point, px, size};
use hub_client::protocol::{design::Drawing, screens::Act};
use hub_design::Use;
use resvg::usvg;

use super::{
    Around, Artist, FRAME,
    look::{Change, GENTLE, QUICK},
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
    id: String,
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
        // The app writes in a cut of the font for each size, which a drawing does not know.
        let font = &self.draw.style.text_font;
        let font = format!("{}, Inter, sans-serif", font.split(" Variable").next().unwrap_or(font));
        let begin = format!("{path} ");
        let pointed = self.state.pointed.iter().find_map(|path| path.strip_prefix(&begin)).map(str::to_owned);
        let there = hub_design::Around {
            scheme: &self.scheme,
            on: &around.on,
            ink: same,
            font: &font,
            pointed: pointed.as_deref(),
        };
        let sides = [room.width.as_f32().round().max(1.), room.height.as_f32().round().max(1.)];
        let drawn = hub_design::svg(drawing, Some(sides), self.now, turned, &there);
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
        let spots = spots.into_iter().map(|spot| self.spot(spot, &path));
        place.children(spots.collect::<Vec<_>>()).into_any_element()
    }

    fn spot(&self, spot: Spot, path: &str) -> AnyElement {
        let id = format!("{path} {}", spot.id);
        let press = spot.press.filter(|press| !self.is_chosen(press));
        let this = div()
            .id(SharedString::from(id.clone()))
            .absolute()
            .left(spot.place.left())
            .top(spot.place.top())
            .w(spot.place.size.width)
            .h(spot.place.size.height);
        let this = match told(spot.about.as_deref(), press.as_ref()) {
            Some(words) => with_tooltip(this, words),
            None => this,
        };
        match press {
            Some(press) => this
                .role(gpui_kit::Role::Button)
                .aria_label(spot.about.unwrap_or_default())
                .cursor_pointer()
                .on_hover(self.follow(&id))
                .on_click(self.press(press, None))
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
        Some(Spot { id: id.clone(), place: place(id)?, press: shape.press.clone(), about: shape.about.clone() })
    });
    each.collect()
}
