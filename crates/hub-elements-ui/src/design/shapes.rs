//! Drawings in a design.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Bounds, Pixels, SharedString, Size, div};
use hub_client::protocol::design::{Drawing, Shape};
use hub_design::Use;

use super::{
    Around, Artist, FRAME,
    look::{Change, GENTLE, QUICK},
    picture, told, with_tooltip,
};

/// What is known about a drawing that was drawn before.
pub struct Drawn {
    change: Change<String>,
    room: Size<Pixels>,
    pub round: u64,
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
                Drawn { change: Change::from(from, drawn.svg, lasts, round), room, round }
            }
            _ => Drawn { change: Change::still(drawn.svg, round), room, round },
        };
        let svg = match between(&known.change) {
            Some(svg) => {
                self.changes = 0;
                svg
            }
            None => known.change.to.clone(),
        };
        self.state.drawings.insert(path.clone(), known);
        let ids: Vec<_> = drawn.spots.iter().map(|(id, _)| id.as_str()).collect();
        let Some((image, places)) = self.picture(&path, svg, &ids, room) else { return place.into_any_element() };
        let spots = drawn.spots.iter().filter_map(|(id, shape)| {
            let place = *places.get(id)?;
            Some(self.spot(shape, place, format!("{path} {id}")))
        });
        let spots: Vec<_> = spots.collect();
        place.child(picture::shown(image, Default::default())).children(spots).into_any_element()
    }

    /// Where somebody can press a shape, or read what it has to say.
    fn spot(&self, shape: &Shape, place: Bounds<Pixels>, id: String) -> AnyElement {
        let press = shape.press.clone().filter(|press| !self.is_chosen(press));
        let this = div()
            .id(SharedString::from(id.clone()))
            .absolute()
            .left(place.left())
            .top(place.top())
            .w(place.size.width)
            .h(place.size.height);
        let this = match told(shape.about.as_deref(), press.as_ref()) {
            Some(words) => with_tooltip(this, words),
            None => this,
        };
        match press {
            Some(press) => this
                .role(gpui_kit::Role::Button)
                .aria_label(shape.about.clone().unwrap_or_default())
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
