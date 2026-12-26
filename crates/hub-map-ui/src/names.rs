//! What people call the places on the map.

use std::slice::SliceIndex;

use gpui_kit::{App, Context, Entity, SharedString, Subscription};
use hub_app::keep;
use hub_map::{Piece, SURE, Spot, Tile, describe};

use crate::Pieces;

/// So many places are looked after. It's more than people who share where they are, and somebody who drives through a town
/// gives a new one every ten metres.
const LATEST: usize = 48;

/// In metres.
const NEAR: f64 = 300.;

/// Observe them to draw again when a name changes. Most of the map that arrives changes none, and whoever only wants to say
/// where somebody is has nothing to do with it.
pub struct Names {
    pieces: Entity<Pieces>,
    /// The one that was asked for last is at the end.
    places: Vec<Place>,
    _arrives: Subscription,
}

struct Place {
    at: Key,
    spot: Spot,
    unsure: f64,
    name: Option<SharedString>,
    /// How many parts of the map the name comes from. With more of them there may be a better one.
    seen: usize,
}

/// Spots about ten metres apart, and whether somebody is sure enough of it to say the street.
type Key = (bool, i32, i32);

impl Names {
    pub fn of(cx: &mut App) -> Entity<Self> {
        let pieces = Pieces::of(cx);
        keep(cx, |cx| {
            let arrives = cx.observe(&pieces, |this: &mut Self, _, cx| this.look(.., cx));
            Self { pieces, places: Vec::new(), _arrives: arrives }
        })
    }

    /// What people call this place, such as `Storgata, Grønland`. `None` while the map for it is on its way, and where
    /// nothing has a name. `unsure` is how many metres away from there it may be.
    pub fn name(&mut self, spot: Spot, unsure: f64, cx: &mut Context<Self>) -> Option<SharedString> {
        let at = (unsure < SURE, (spot.latitude * 8000.).round() as i32, (spot.longitude * 8000.).round() as i32);
        if let Some(index) = self.places.iter().position(|place| place.at == at) {
            self.places[index..].rotate_left(1);
            return self.places.last().and_then(|place| place.name.clone());
        }
        if self.places.len() == LATEST {
            self.places.remove(0);
        }
        // Until it is found out, somebody on the way is still where they were a moment ago.
        let near = self.places.iter().rev().find(|place| place.at.0 == at.0 && place.spot.distance(spot) < NEAR);
        let name = near.and_then(|place| place.name.clone());
        self.places.push(Place { at, spot, unsure, name: name.clone(), seen: 0 });
        self.look(self.places.len() - 1.., cx);
        name
    }

    /// Works out the names of these from what there is of the map, if that is more than the last time, and asks for the
    /// rest. All at once, so that whoever shows several of them only draws them again once.
    fn look(&mut self, which: impl SliceIndex<[Place], Output = [Place]>, cx: &mut Context<Self>) {
        let mut found: Vec<(Key, usize, Spot, f64)> = Vec::new();
        // Nobody who asks for a name has to be drawn again because of the map itself.
        let map = self.pieces.aside(cx, |pieces, cx| {
            let map = pieces.map();
            for place in &mut self.places[which] {
                let tile = Tile::at(place.spot.on_map(), Tile::STREETS);
                // Goes with `describe`.
                let around = [tile.above(8), tile.above(11), tile];
                if place.seen == around.len() {
                    continue;
                }
                pieces.want(around, cx);
                let seen = around.iter().filter(|tile| map.has(Piece::with(**tile))).count();
                if map.has(Piece::with(tile)) && seen > place.seen {
                    place.seen = seen;
                    found.push((place.at, seen, place.spot, place.unsure));
                }
            }
            map
        });
        if found.is_empty() {
            return;
        }
        let names = cx.background_executor().spawn(async move {
            let name = |(at, seen, spot, unsure)| (at, seen, describe(&map, spot, unsure).map(SharedString::from));
            found.into_iter().map(name).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let names = names.await;
            this.update(cx, |this, cx| {
                let mut is_new = false;
                for (at, seen, name) in names {
                    let place = this.places.iter_mut().find(|place| place.at == at && place.seen == seen);
                    if let Some(place) = place.filter(|place| place.name != name) {
                        place.name = name;
                        is_new = true;
                    }
                }
                if is_new {
                    cx.notify();
                }
            })
        })
        .detach();
    }
}
