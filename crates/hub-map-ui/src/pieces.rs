//! The parts of the map on their way from the hub to the screen.
//!
//! Like photos they are kept in memory only. Where somebody looked on a map is nobody else's business, and several people
//! may use this computer.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use gpui_kit::{App, Context, Entity};
use hub_app::{Account, AskHub, keep, online};
use hub_map::{Map, Pack, Piece, Tile, Town};
use hub_tasks::Instant;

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

    /// Fetches what these tiles are in, and says whether something of it isn't there yet. Where they are is already known,
    /// so the last ones are the most urgent.
    pub fn want(&mut self, tiles: impl IntoIterator<Item = Tile>, cx: &mut Context<Self>) -> bool {
        let mut lacks = false;
        for tile in tiles {
            let piece = Piece::with(tile.above(Tile::CLOSEST));
            if self.map.has(piece) {
                continue;
            }
            lacks = true;
            let is_waiting = self.failed.get(&piece).is_some_and(|at| at.elapsed() < PATIENCE);
            if self.loading.contains(&piece) || is_waiting {
                continue;
            }
            self.wanted.retain(|other| *other != piece);
            self.wanted.push(piece);
        }
        // Somebody who flies over a country does not want all of it.
        let extra = self.wanted.len().saturating_sub(12);
        self.wanted.drain(..extra);
        self.load(cx);
        lacks
    }

    /// Fetches the houses around these tiles, and says whether some of them are on their way.
    pub fn want_towns(&mut self, tiles: impl IntoIterator<Item = Tile>, cx: &mut Context<Self>) -> bool {
        let mut lacks = false;
        for square in tiles.into_iter().map(|tile| tile.above(Town::LEVEL)) {
            let is_waiting = |failed: &Option<Instant>| failed.is_none_or(|at| at.elapsed() < 4 * PATIENCE);
            if self.map.town(square).is_some() {
                continue;
            }
            lacks = true;
            if self.towns.get(&square).is_some_and(is_waiting) {
                continue;
            }
            self.towns.insert(square, None);
            let session = Account::session(cx);
            cx.ask(async move { session.map_town(square).await }, move |this, answer, cx| {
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
            .detach();
        }
        lacks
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
}
