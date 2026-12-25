//! The parts of the map on their way from the hub to the screen.
//!
//! Like photos they are kept in memory only. Where somebody looked on a map is nobody else's business, and several people
//! may use this computer.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use gpui_kit::{App, Context, Entity, SharedString};
use hub_app::{Account, keep, online};
use hub_map::{Map, Pack, Piece, SURE, Spot, Tile, Town, describe};

/// In bytes. A large city takes about fifty million.
const ROOM: usize = 220 << 20;
/// A piece that did not come is asked for again after this.
const PATIENCE: Duration = Duration::from_secs(8);
/// At the same time, so that what is in view now does not wait for what somebody has moved past.
const LOADING: usize = 3;

pub struct Pieces {
    map: Map,
    wanted: Vec<Piece>,
    loading: HashSet<Piece>,
    failed: HashMap<Piece, Instant>,
    /// Squares whose houses were asked for, and when, if they did not come.
    towns: HashMap<Tile, Option<Instant>>,
    /// Counts what has arrived.
    arrived: usize,
    /// What places are called, for spots about ten metres apart.
    names: HashMap<(bool, i32, i32), Option<SharedString>>,
    naming: HashSet<(bool, i32, i32)>,
}

impl Pieces {
    /// The ones of whoever is signed in. Observe them to draw again when more of the map is there.
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |_| Self {
            map: Map::default(),
            wanted: Vec::new(),
            loading: HashSet::new(),
            failed: HashMap::new(),
            towns: HashMap::new(),
            arrived: 0,
            names: HashMap::new(),
            naming: HashSet::new(),
        })
    }

    pub fn map(&self) -> Map {
        self.map.clone()
    }

    pub fn arrived(&self) -> usize {
        self.arrived
    }

    /// Whether something that is asked for does not come at the moment.
    pub fn is_stuck(&self) -> bool {
        !self.failed.is_empty()
    }

    /// Fetches what these tiles are in. Where they are is already known, so the last ones are the most urgent.
    pub fn want(&mut self, tiles: impl IntoIterator<Item = Tile>, cx: &mut Context<Self>) {
        for tile in tiles {
            let piece = Piece::with(tile.above(Tile::CLOSEST));
            let is_waiting = self.failed.get(&piece).is_some_and(|at| at.elapsed() < PATIENCE);
            if self.map.has(piece) || self.loading.contains(&piece) || is_waiting {
                continue;
            }
            self.wanted.retain(|other| *other != piece);
            self.wanted.push(piece);
        }
        // Somebody who flies over a country does not want all of it.
        let extra = self.wanted.len().saturating_sub(12);
        self.wanted.drain(..extra);
        self.load(cx);
    }

    /// Fetches the houses around these tiles.
    pub fn want_towns(&mut self, tiles: impl IntoIterator<Item = Tile>, cx: &mut Context<Self>) {
        for square in tiles.into_iter().map(|tile| tile.above(Town::LEVEL)) {
            let is_waiting = |failed: &Option<Instant>| failed.is_none_or(|at| at.elapsed() < 4 * PATIENCE);
            if self.map.town(square).is_some() || self.towns.get(&square).is_some_and(is_waiting) {
                continue;
            }
            self.towns.insert(square, None);
            let session = Account::session(cx);
            let answer = online(cx, async move { session.map_town(square).await });
            cx.spawn(async move |this, cx| {
                let answer = answer.await;
                this.update(cx, |this, cx| {
                    match answer {
                        Ok(Some(town)) => {
                            this.towns.remove(&square);
                            this.map.add_town(square, town.into());
                            this.arrived += 1;
                        }
                        // Without them the map only has fewer numbers, so nobody needs to hear of it.
                        _ => drop(this.towns.insert(square, Some(Instant::now()))),
                    }
                    cx.notify();
                })
            })
            .detach();
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        while self.loading.len() < LOADING
            && let Some(piece) = self.wanted.pop()
        {
            self.loading.insert(piece);
            let session = Account::session(cx);
            let answer = online(cx, async move { session.map_piece(piece).await });
            cx.spawn(async move |this, cx| {
                let answer = answer.await;
                let pack = match answer {
                    Ok(bytes) => cx.background_executor().spawn(async move { Pack::open(bytes).ok() }).await,
                    Err(error) => {
                        tracing::debug!(%error, "a piece of the map did not arrive");
                        None
                    }
                };
                this.update(cx, |this, cx| {
                    this.loading.remove(&piece);
                    match pack {
                        Some(pack) => {
                            this.failed.remove(&piece);
                            this.map.add(piece, pack, ROOM);
                            this.arrived += 1;
                            // With more of the map there may be a better name.
                            this.names.clear();
                        }
                        None => {
                            this.failed.insert(piece, Instant::now());
                            cx.spawn(async move |this, cx| {
                                cx.background_executor().timer(PATIENCE).await;
                                this.update(cx, |_, cx| cx.notify())
                            })
                            .detach();
                        }
                    }
                    this.load(cx);
                    cx.notify();
                })
            })
            .detach();
        }
    }

    /// What people call this place, such as `Storgata, Grønland`. `None` while the map for it is on its way, and where
    /// nothing has a name. `unsure` is how many metres away from there it may be.
    pub fn name(&mut self, spot: Spot, unsure: f64, cx: &mut Context<Self>) -> Option<SharedString> {
        let key = (unsure < SURE, (spot.latitude * 8000.).round() as i32, (spot.longitude * 8000.).round() as i32);
        if let Some(name) = self.names.get(&key) {
            return name.clone();
        }
        let tile = Tile::at(spot.on_map(), Tile::STREETS);
        self.want([tile.above(8), tile.above(11), tile], cx);
        if self.map.has(Piece::with(tile)) && self.naming.insert(key) {
            let map = self.map.clone();
            let name = cx.background_executor().spawn(async move { describe(&map, spot, unsure) });
            cx.spawn(async move |this, cx| {
                let name = name.await;
                this.update(cx, |this, cx| {
                    this.naming.remove(&key);
                    this.names.insert(key, name.map(Into::into));
                    cx.notify();
                })
            })
            .detach();
        }
        None
    }
}
