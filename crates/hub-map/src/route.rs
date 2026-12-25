//! Finds the way from one place to another, on the roads of the map. Nobody has to be asked, so nobody hears of it.
//!
//! The map says how roads look, not which ones meet. So a road goes on in another where it ends on it, and where both cross
//! on the ground. All roads are known around both ends of a long way, and only the larger ones in between: that is how
//! people drive, and it keeps little to read.

use std::{
    cmp::Ordering,
    collections::{BTreeSet, BinaryHeap, HashMap},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use crate::{
    Map, Spot, Tile, World,
    lines::within_tile,
    read::{EXTENT, Feature, Form, Layer},
};

/// How somebody gets there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    Walk,
    Bike,
    Drive,
}

/// What to do where one street ends and the next one begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Turn {
    Start,
    Straight,
    Left,
    Right,
    /// Back the way they came.
    Back,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub turn: Turn,
    /// Its name or number. Empty if it has none.
    pub street: String,
    pub metres: f64,
    /// Where the step begins.
    pub at: Spot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Route {
    pub metres: f64,
    pub seconds: f64,
    pub line: Vec<Spot>,
    pub steps: Vec<Step>,
}

/// How closely the roads are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tier {
    Fine,
    Large,
    Largest,
}

impl Tier {
    const ALL: [Self; 3] = [Self::Fine, Self::Large, Self::Largest];

    fn z(self) -> u8 {
        [Tile::STREETS, 11, 8][self as usize]
    }

    /// The size of the squares that segments are looked up in, in [`UNITS`].
    fn cell(self) -> f64 {
        [128., 1024., 8192.][self as usize]
    }

    /// So far may a road end from another one that it meets, in [`UNITS`]. Lines are drawn simpler from further away.
    fn near(self) -> f64 {
        [5., 20., 130.][self as usize]
    }
}

/// The width of the world, in steps of the tiles with every street. A step is 60 cm at the equator.
const UNITS: f64 = ((1u64 << Tile::STREETS) * EXTENT as u64) as f64;

/// In metres a second.
const ON_FOOT: f64 = 1.33;

impl Way {
    /// Further than this, in a straight line and in metres, it does not look.
    fn farthest(self) -> f64 {
        match self {
            Self::Walk => 40_000.,
            Self::Bike => 150_000.,
            Self::Drive => 1_500_000.,
        }
    }

    /// So far with every street on the way, instead of only those around both ends.
    fn all_streets(self) -> f64 {
        match self {
            Self::Walk => 40_000.,
            Self::Bike => 25_000.,
            Self::Drive => 12_000.,
        }
    }

    /// How fast it goes on such a road in metres a second, and how much longer people would rather go than take it.
    /// `None` if they cannot.
    fn on(self, kind: &str, detail: &str) -> Option<(f64, f64)> {
        let road = detail.strip_suffix("_link").unwrap_or(detail);
        if kind == "ferry" {
            // With the time that people wait for it.
            return Some((3., 1.3));
        }
        if !matches!(kind, "highway" | "major_road" | "minor_road" | "path" | "other") {
            return None;
        }
        let kmh = |speed: f64, dislike: f64| Some((speed / 3.6, dislike));
        match (self, road) {
            (Self::Drive, _) if kind == "path" => None,
            (Self::Drive, "motorway") => kmh(if detail == road { 92. } else { 55. }, 1.),
            (Self::Drive, "trunk") => kmh(if detail == road { 64. } else { 42. }, 1.),
            (Self::Drive, "primary") => kmh(50., 1.),
            (Self::Drive, "secondary") => kmh(44., 1.),
            (Self::Drive, "tertiary") => kmh(38., 1.),
            (Self::Drive, "unclassified") => kmh(32., 1.05),
            (Self::Drive, "residential" | "road") => kmh(26., 1.1),
            (Self::Drive, "living_street") => kmh(12., 1.4),
            (Self::Drive, "service" | "driveway" | "alley" | "parking_aisle") => kmh(13., 1.6),
            (Self::Drive, "track") => kmh(15., 3.),
            (Self::Drive, _) => None,
            (_, "motorway") => None,
            (Self::Bike, "cycleway") => kmh(17.5, 0.9),
            (Self::Bike, "trunk") => kmh(17., 2.5),
            (Self::Bike, "primary") => kmh(17., 1.4),
            (Self::Bike, "secondary") => kmh(17., 1.2),
            (Self::Bike, "steps") => kmh(1.5, 1.5),
            (Self::Bike, "footway" | "sidewalk" | "crossing" | "pedestrian" | "corridor") => kmh(9., 1.25),
            (Self::Bike, "track" | "path" | "bridleway") => kmh(12., 1.2),
            (Self::Bike, _) => kmh(16., 1.),
            (Self::Walk, "trunk") => Some((ON_FOOT, 2.2)),
            (Self::Walk, "primary") => Some((ON_FOOT, 1.2)),
            (Self::Walk, "steps") => Some((0.6, 1.)),
            (Self::Walk, "footway" | "sidewalk" | "pedestrian" | "path") => Some((ON_FOOT, 0.95)),
            (Self::Walk, _) => Some((ON_FOOT, 1.)),
        }
    }

    /// No road is better than this, in metres a second.
    fn best(self) -> f64 {
        match self {
            Self::Walk => ON_FOOT / 0.95,
            Self::Bike => 17.5 / 3.6 / 0.9,
            Self::Drive => 92. / 3.6,
        }
    }
}

type Point = (f64, f64);

fn far(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn point(spot: Spot) -> Point {
    let world = spot.on_map();
    (world.x * UNITS, world.y * UNITS)
}

fn spot(point: Point) -> Spot {
    World { x: point.0 / UNITS, y: point.1 / UNITS }.spot()
}

/// In metres, for places that are not far apart.
fn metres(a: Point, b: Point) -> f64 {
    let middle = World { x: 0.5, y: (a.1 + b.1) / 2. / UNITS };
    far(a, b) / UNITS / middle.of_a_metre()
}

/// The tiles to read for this way, for each of the [`Tier`]s. `None` if it is too far.
fn wanted(from: Spot, to: Spot, way: Way) -> Option<Vec<(Tier, Tile)>> {
    let distance = from.distance(to);
    if distance > way.farthest() {
        return None;
    }
    // Everywhere from where it is not much longer than the straight line, or only around both ends.
    let along = |detour: f64, room: f64| move |a: f64, b: f64| a + b < distance * detour + room;
    let around = |room: f64| move |a: f64, b: f64| a.min(b) < room;
    let mut all = tiles(from, to, Tier::Fine, |a, b| match distance <= way.all_streets() {
        true => along(1.25, 2500.)(a, b),
        false => around(5000.)(a, b),
    });
    if distance > way.all_streets() {
        all.extend(tiles(from, to, Tier::Large, |a, b| match distance <= 120_000. {
            true => along(1.25, 12_000.)(a, b),
            false => around(35_000.)(a, b),
        }));
    }
    if distance > 120_000. {
        all.extend(tiles(from, to, Tier::Largest, along(1.3, 60_000.)));
    }
    Some(all)
}

/// Those whose nearest point is as far from both ends as it should be.
fn tiles(from: Spot, to: Spot, tier: Tier, is_wanted: impl Fn(f64, f64) -> bool) -> Vec<(Tier, Tile)> {
    let edge = 1u32 << tier.z();
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    // They hang together, so it is enough to go on from those that are wanted.
    let mut next = vec![Tile::at(from.on_map(), tier.z()), Tile::at(to.on_map(), tier.z())];
    while let Some(tile) = next.pop() {
        if !seen.insert(tile) {
            continue;
        }
        let (corner, size) = tile.on_map();
        let nearest = |spot: Spot| {
            let world = spot.on_map();
            let inside =
                World { x: world.x.clamp(corner.x, corner.x + size), y: world.y.clamp(corner.y, corner.y + size) };
            spot.distance(inside.spot())
        };
        if !is_wanted(nearest(from), nearest(to)) {
            continue;
        }
        found.push((tier, tile));
        let Tile { z, x, y } = tile;
        next.extend(
            [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)]
                .into_iter()
                .filter_map(|(x, y)| (x < edge && y < edge).then_some(Tile { z, x, y })),
        );
    }
    found
}

/// What has to be in the map before [`route`] can answer. `None` if nobody would go so far like that.
pub fn needed(from: Spot, to: Spot, way: Way) -> Option<BTreeSet<crate::Piece>> {
    Some(wanted(from, to, way)?.into_iter().map(|(_, tile)| crate::Piece::with(tile)).collect())
}

struct Road {
    points: Vec<Point>,
    tier: Tier,
    /// 0 is on the ground.
    level: u8,
    detail: String,
    speed: f64,
    dislike: f64,
    /// Along its points, and against them. The second is slower where only walking is allowed.
    ways: (bool, bool),
    name: Arc<str>,
}

/// A place on a road: which segment, and how far along it from 0 to 1.
#[derive(Debug, Clone, Copy)]
struct Stop {
    road: usize,
    segment: usize,
    along: f64,
    at: Point,
}

fn read(map: &Map, tiles: &[(Tier, Tile)], way: Way) -> Vec<Road> {
    let mut roads = Vec::new();
    for (tier, tile) in tiles {
        let Some(shapes) = map.shapes(*tile) else { continue };
        let Some(layer) = shapes.layer("roads") else { continue };
        for feature in layer.features.iter().filter(|feature| feature.form == Form::Line) {
            roads.extend(lines_of(layer, feature, *tier, *tile, way).into_iter().flatten());
        }
    }
    roads
}

fn lines_of(layer: &Layer, feature: &Feature, tier: Tier, tile: Tile, way: Way) -> Option<Vec<Road>> {
    let detail = layer.detail(feature);
    let (speed, dislike) = way.on(layer.kind(feature), detail)?;
    let ways = match layer.text(feature, "oneway") {
        Some("yes") if way != Way::Walk => (true, false),
        Some("-1") if way != Way::Walk => (false, true),
        _ => (true, true),
    };
    let level = match () {
        () if layer.is_true(feature, "is_bridge") => 1,
        () if layer.is_true(feature, "is_tunnel") => 2,
        () => 0,
    };
    let name: Arc<str> = layer.name(feature).or_else(|| layer.text(feature, "shield_text")).unwrap_or_default().into();
    let (corner, size) = tile.on_map();
    let step = size * UNITS / f64::from(EXTENT);
    let place = |(x, y): (f32, f32)| (corner.x * UNITS + f64::from(x) * step, corner.y * UNITS + f64::from(y) * step);
    let parts = feature.parts.iter().flat_map(|part| within_tile(part));
    let road = |line: Vec<(f32, f32)>| {
        let mut points: Vec<Point> = line.into_iter().map(place).collect();
        points.dedup();
        Road { points, tier, level, detail: detail.into(), speed, dislike, ways, name: name.clone() }
    };
    Some(parts.map(road).filter(|road| road.points.len() > 1).collect())
}

/// Finds segments by where they are.
struct Grid(HashMap<(usize, i32, i32), Vec<(u32, u32)>>);

impl Grid {
    fn new(roads: &[Road]) -> Self {
        let mut cells: HashMap<_, Vec<_>> = HashMap::new();
        for (index, road) in roads.iter().enumerate() {
            for (segment, pair) in road.points.windows(2).enumerate() {
                for cell in Self::cells(road.tier, pair[0], pair[1], road.tier.near()) {
                    cells.entry(cell).or_default().push((index as u32, segment as u32));
                }
            }
        }
        Self(cells)
    }

    /// All that a line with some room around it may touch.
    fn cells(tier: Tier, a: Point, b: Point, room: f64) -> impl Iterator<Item = (usize, i32, i32)> {
        let size = tier.cell();
        let part = |value: f64| (value / size).floor() as i32;
        let (left, right) = (part(a.0.min(b.0) - room), part(a.0.max(b.0) + room));
        let (top, bottom) = (part(a.1.min(b.1) - room), part(a.1.max(b.1) + room));
        let steps = (far(a, b) / size).ceil().max(1.);
        (left..=right).flat_map(move |x| (top..=bottom).map(move |y| (x, y))).filter_map(move |(x, y)| {
            // A long line across many squares is in few of them.
            let middle = ((f64::from(x) + 0.5) * size, (f64::from(y) + 0.5) * size);
            let is_near = steps < 3. || nearest(a, b, middle).2 < size * 0.75 + room;
            is_near.then_some((tier as usize, x, y))
        })
    }

    fn at(&self, tier: Tier, point: Point) -> &[(u32, u32)] {
        let part = |value: f64| (value / tier.cell()).floor() as i32;
        self.0.get(&(tier as usize, part(point.0), part(point.1))).map(Vec::as_slice).unwrap_or_default()
    }
}

/// The place on a line that is closest to a point: how far along it is, where, and how far away.
fn nearest(a: Point, b: Point, point: Point) -> (f64, Point, f64) {
    let (across, down) = (b.0 - a.0, b.1 - a.1);
    let length = across * across + down * down;
    let along = if length == 0. { 0. } else { ((point.0 - a.0) * across + (point.1 - a.1) * down) / length };
    let along = along.clamp(0., 1.);
    let at = (a.0 + across * along, a.1 + down * along);
    (along, at, far(at, point))
}

/// Where two segments cross, along each of them.
fn crossing(a: (Point, Point), b: (Point, Point)) -> Option<(f64, f64, Point)> {
    let (r, s) = ((a.1.0 - a.0.0, a.1.1 - a.0.1), (b.1.0 - b.0.0, b.1.1 - b.0.1));
    let turn = r.0 * s.1 - r.1 * s.0;
    if turn.abs() < 1e-9 {
        return None;
    }
    let between = (b.0.0 - a.0.0, b.0.1 - a.0.1);
    let along = (between.0 * s.1 - between.1 * s.0) / turn;
    let other = (between.0 * r.1 - between.1 * r.0) / turn;
    let is_on = |part: f64| (0. ..=1.).contains(&part);
    (is_on(along) && is_on(other)).then(|| (along, other, (a.0.0 + r.0 * along, a.0.1 + r.1 * along)))
}

/// Pairs of places where somebody gets from one road to the other.
fn joints(roads: &[Road], grid: &Grid) -> Vec<(Stop, Stop)> {
    let mut joints = Vec::new();
    for (index, road) in roads.iter().enumerate() {
        let last = road.points.len() - 1;
        for (number, &at) in road.points.iter().enumerate() {
            let is_end = number == 0 || number == last;
            let here =
                Stop { road: index, segment: number.min(last - 1), along: if number == last { 1. } else { 0. }, at };
            for &(other, segment) in grid.at(road.tier, at) {
                let (other, segment) = (other as usize, segment as usize);
                let there = &roads[other];
                let is_same = other == index && (segment == number || segment + 1 == number);
                // Both sides find each other where both have a corner.
                if is_same || (!is_end && other <= index) {
                    continue;
                }
                let (along, point, away) = nearest(there.points[segment], there.points[segment + 1], at);
                let is_their_end = (segment == 0 && along == 0.) || (segment + 2 == there.points.len() && along == 1.);
                let near = match (is_end, is_their_end, there.level == road.level) {
                    (true, true, _) | (true, _, true) => road.tier.near(),
                    // Stairs up to a bridge end exactly on it.
                    (true, false, false) => road.tier.near() * 0.3,
                    (false, _, true) => road.tier.near() * 0.2,
                    (false, _, false) => continue,
                };
                if away <= near {
                    joints.push((here, Stop { road: other, segment, along, at: point }));
                }
            }
            if is_end {
                joints.extend(to_larger(road, here, roads, grid));
            }
        }
        if road.level != 0 {
            continue;
        }
        for (segment, pair) in road.points.windows(2).enumerate() {
            let mut seen = BTreeSet::new();
            for cell in Grid::cells(road.tier, pair[0], pair[1], 0.) {
                for &(other, theirs) in grid.0.get(&cell).into_iter().flatten() {
                    let (there, theirs) = (&roads[other as usize], theirs as usize);
                    if other as usize <= index || there.level != 0 || !seen.insert((other, theirs)) {
                        continue;
                    }
                    // From further away nothing says which one is a bridge.
                    let is_fast = |road: &Road| road.detail.starts_with("motorway") || road.detail.starts_with("trunk");
                    if road.tier != Tier::Fine && (is_fast(road) || is_fast(there)) {
                        continue;
                    }
                    let other_pair = (there.points[theirs], there.points[theirs + 1]);
                    if let Some((along, along_there, at)) = crossing((pair[0], pair[1]), other_pair) {
                        joints.push((
                            Stop { road: index, segment, along, at },
                            Stop { road: other as usize, segment: theirs, along: along_there, at },
                        ));
                    }
                }
            }
        }
    }
    joints
}

/// The same road as it is drawn from further away, for the long way between both ends.
fn to_larger<'a>(road: &'a Road, here: Stop, roads: &'a [Road], grid: &'a Grid) -> Option<(Stop, Stop)> {
    let kind = |detail: &'a str| detail.strip_suffix("_link").unwrap_or(detail);
    let tier = Tier::ALL.into_iter().skip(road.tier as usize + 1);
    let mut best: Option<(f64, Stop)> = None;
    for tier in tier {
        for &(other, segment) in grid.at(tier, here.at) {
            let (other, segment) = (other as usize, segment as usize);
            if kind(&roads[other].detail) != kind(&road.detail) {
                continue;
            }
            let pair = &roads[other].points[segment..=segment + 1];
            let (along, at, away) = nearest(pair[0], pair[1], here.at);
            if away < tier.near() * 3. && best.is_none_or(|(least, _)| away < least) {
                best = Some((away, Stop { road: other, segment, along, at }));
            }
        }
    }
    best.map(|(_, there)| (here, there))
}

/// Where somebody can get onto the roads, and how far away that is in metres.
fn entrances(roads: &[Road], place: Point) -> Vec<(Stop, f64)> {
    let mut all: Vec<(Stop, f64)> = Vec::new();
    for (index, road) in roads.iter().enumerate().filter(|(_, road)| road.tier == Tier::Fine && road.level == 0) {
        let on_it = road.points.windows(2).enumerate().map(|(segment, pair)| {
            let (along, at, away) = nearest(pair[0], pair[1], place);
            (Stop { road: index, segment, along, at }, away)
        });
        all.extend(on_it.min_by(|a, b| a.1.total_cmp(&b.1)));
    }
    all.sort_by(|a, b| a.1.total_cmp(&b.1));
    for (stop, away) in &mut all {
        *away = metres(stop.at, place);
    }
    // The nearest path may lead nowhere, such as one in a garden.
    let nearest = all.first().map_or(0., |(_, away)| *away);
    all.retain(|(_, away)| *away < 1500. && *away < nearest * 1.5 + 60.);
    all.truncate(8);
    all
}

#[derive(PartialEq)]
struct Next {
    /// The cost so far, and what is left at least.
    cost: f64,
    node: u32,
}

impl Eq for Next {}

impl Ord for Next {
    fn cmp(&self, other: &Self) -> Ordering {
        // The lowest first.
        other.cost.total_cmp(&self.cost).then(other.node.cmp(&self.node))
    }
}

impl PartialOrd for Next {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The best way there. `None` if there is none, or if the map does not have it. What [`needed`] says has to be in the map.
pub fn route(map: &Map, from: Spot, to: Spot, way: Way) -> Option<Route> {
    let roads = read(map, &wanted(from, to, way)?, way);
    let grid = Grid::new(&roads);
    let joints = joints(&roads, &grid);
    let (start, goal) = (point(from), point(to));
    let (first, last) = (entrances(&roads, start), entrances(&roads, goal));

    // Every place on a road where somebody can do something else than going on, in their order along the roads.
    let mut stops: Vec<Stop> = joints.iter().flat_map(|(a, b)| [*a, *b]).collect();
    stops.extend(first.iter().chain(&last).map(|(stop, _)| *stop));
    for (index, road) in roads.iter().enumerate() {
        let end = road.points.len() - 1;
        stops.push(Stop { road: index, segment: 0, along: 0., at: road.points[0] });
        stops.push(Stop { road: index, segment: end - 1, along: 1., at: road.points[end] });
    }
    let mut order: Vec<u32> = (0..stops.len() as u32).collect();
    let place = |stop: &Stop| (stop.road, stop.segment as f64 + stop.along);
    order.sort_unstable_by(|a, b| {
        let (a, b) = (place(&stops[*a as usize]), place(&stops[*b as usize]));
        a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
    });
    let mut rank = vec![0u32; stops.len()];
    order.iter().enumerate().for_each(|(at, stop)| rank[*stop as usize] = at as u32);
    let nodes: Vec<Stop> = order.iter().map(|stop| stops[*stop as usize]).collect();
    let mut others: Vec<Vec<u32>> = vec![Vec::new(); nodes.len()];
    for number in 0..joints.len() {
        let (a, b) = (rank[number * 2], rank[number * 2 + 1]);
        others[a as usize].push(b);
        others[b as usize].push(a);
    }
    let entrance = |number: usize| rank[joints.len() * 2 + number];
    let ends: HashMap<u32, f64> =
        last.iter().enumerate().map(|(number, (_, away))| (entrance(first.len() + number), away / ON_FOOT)).collect();

    // From node to node, always on from the one that is the most promising (A*).
    let best = way.best();
    let left = |node: u32| metres(nodes[node as usize].at, goal) * 0.98 / best;
    let mut costs = vec![f64::INFINITY; nodes.len()];
    let mut came: Vec<u32> = vec![u32::MAX; nodes.len()];
    let mut open = BinaryHeap::new();
    for (number, (_, away)) in first.iter().enumerate() {
        let node = entrance(number);
        // Going across a meadow is worse than it looks on a map.
        costs[node as usize] = away / ON_FOOT * 1.5;
        open.push(Next { cost: costs[node as usize] + left(node), node });
    }
    let mut found: Option<(f64, u32)> = None;
    while let Some(Next { cost, node }) = open.pop() {
        if found.is_some_and(|(least, _)| cost >= least) {
            break;
        }
        let so_far = costs[node as usize];
        if cost > so_far + left(node) + 1e-6 {
            continue;
        }
        if let Some(rest) = ends.get(&node)
            && found.is_none_or(|(least, _)| so_far + rest * 1.5 < least)
        {
            found = Some((so_far + rest * 1.5, node));
        }
        let here = &nodes[node as usize];
        let road = &roads[here.road];
        let along = [(node.wrapping_sub(1), road.ways.1), (node + 1, road.ways.0)];
        let along = along.into_iter().filter_map(|(next, is_allowed)| {
            let there = nodes.get(next as usize).filter(|there| there.road == here.road)?;
            let length = walk(road, here, there).windows(2).map(|pair| metres(pair[0], pair[1])).sum::<f64>();
            match (is_allowed, way) {
                (true, _) => Some((next, length / road.speed * road.dislike)),
                // Next to the bike.
                (false, Way::Bike) => Some((next, length / ON_FOOT * 1.6)),
                (false, _) => None,
            }
        });
        // Nobody turns without slowing down.
        let slow = if way == Way::Drive { 1.5 } else { 0.3 };
        let change = others[node as usize].iter().map(|next| {
            let there = &roads[nodes[*next as usize].road];
            (*next, if there.name == road.name { 0. } else { slow })
        });
        for (next, more) in along.chain(change) {
            let total = so_far + more;
            if total < costs[next as usize] {
                (costs[next as usize], came[next as usize]) = (total, node);
                open.push(Next { cost: total + left(next), node: next });
            }
        }
    }
    let (_, mut node) = found?;
    let mut path = vec![node];
    while came[node as usize] != u32::MAX {
        node = came[node as usize];
        path.push(node);
    }
    path.reverse();
    let path: Vec<&Stop> = path.into_iter().map(|node| &nodes[node as usize]).collect();
    Some(describe(&roads, &path, start, goal, way))
}

/// The points of a road from one stop to another on it, both included.
fn walk(road: &Road, from: &Stop, to: &Stop) -> Vec<Point> {
    let mut points = vec![from.at];
    if from.segment <= to.segment {
        points.extend(&road.points[from.segment + 1..=to.segment]);
    } else {
        points.extend(road.points[to.segment + 1..=from.segment].iter().rev());
    }
    points.push(to.at);
    points
}

fn describe(roads: &[Road], path: &[&Stop], start: Point, goal: Point, way: Way) -> Route {
    struct Part {
        name: Arc<str>,
        points: Vec<Point>,
        metres: f64,
    }
    let mut parts: Vec<Part> = Vec::new();
    let mut line = vec![start];
    let mut seconds = (metres(start, path[0].at) + metres(path[path.len() - 1].at, goal)) / ON_FOOT;
    for pair in path.windows(2) {
        let [from, to] = pair else { continue };
        if from.road != to.road {
            continue;
        }
        let road = &roads[from.road];
        let points = walk(road, from, to);
        let length: f64 = points.windows(2).map(|pair| metres(pair[0], pair[1])).sum();
        let is_forward = (from.segment as f64 + from.along) <= (to.segment as f64 + to.along);
        let is_allowed = if is_forward { road.ways.0 } else { road.ways.1 };
        seconds += length / if is_allowed || way == Way::Drive { road.speed } else { ON_FOOT };
        line.extend(&points);
        let name = match road.name.is_empty() && way != Way::Drive {
            true => beside(roads, middle(&points)).unwrap_or_default(),
            false => road.name.clone(),
        };
        match parts.last_mut() {
            Some(part) if part.name == name => {
                part.points.extend(points);
                part.metres += length;
            }
            _ => parts.push(Part { name, points, metres: length }),
        }
    }
    line.push(goal);
    line.dedup_by(|a, b| far(*a, *b) < 0.5);

    // A crossing of two lanes is no street of its own.
    let mut whole: Vec<Part> = Vec::new();
    for part in parts {
        if let [.., before, last] = whole.as_mut_slice()
            && before.name == part.name
            && last.metres < 40.
        {
            before.points.append(&mut last.points);
            before.metres += last.metres;
            whole.pop();
        }
        let short = if part.name.is_empty() { 40. } else { 12. };
        match whole.last_mut() {
            Some(last) if last.name == part.name || part.metres < short => {
                last.points.extend(part.points);
                last.metres += part.metres;
            }
            _ => whole.push(part),
        }
    }
    let mut steps: Vec<Step> = Vec::new();
    for (number, part) in whole.iter().enumerate() {
        let turn = match number.checked_sub(1).map(|before| &whole[before]) {
            None => Turn::Start,
            Some(before) => match turn(&before.points, &part.points) {
                // From one sidewalk to the other. Nobody has to be told to turn around for that.
                Turn::Back if way != Way::Drive => Turn::Straight,
                turn => turn,
            },
        };
        let street = part.name.to_string();
        steps.push(Step { turn, street, metres: part.metres, at: spot(part.points[0]) });
    }
    let total = line.windows(2).map(|pair| metres(pair[0], pair[1])).sum();
    Route { metres: total, seconds, line: line.into_iter().map(spot).collect(), steps }
}

/// About halfway along a line.
fn middle(points: &[Point]) -> Point {
    let (a, b) = (points[(points.len() - 1) / 2], points[points.len() / 2]);
    ((a.0 + b.0) / 2., (a.1 + b.1) / 2.)
}

/// The street that a sidewalk without a name belongs to.
fn beside(roads: &[Road], place: Point) -> Option<Arc<str>> {
    let streets = roads.iter().filter(|road| !road.name.is_empty() && road.tier == Tier::Fine);
    let away = |road: &Road| {
        let on_it = road.points.windows(2).map(|pair| nearest(pair[0], pair[1], place).2);
        on_it.min_by(f64::total_cmp).unwrap_or(f64::INFINITY)
    };
    let (road, away) = streets.map(|road| (road, away(road))).min_by(|a, b| a.1.total_cmp(&b.1))?;
    let (across, down) = (place.0 + away, place.1);
    (metres(place, (across, down)) < 16.).then(|| road.name.clone())
}

/// From one line into the next.
fn turn(before: &[Point], after: &[Point]) -> Turn {
    // Over some length, because corners are drawn round.
    fn heading<'a>(mut points: impl Iterator<Item = &'a Point>) -> Option<f64> {
        let first = points.next()?;
        let next = points.find(|point| metres(*first, **point) > 12.)?;
        Some((next.1 - first.1).atan2(next.0 - first.0))
    }
    let (Some(back), Some(ahead)) = (heading(before.iter().rev()), heading(after.iter())) else {
        return Turn::Straight;
    };
    let coming = back + std::f64::consts::PI;
    let bend = (ahead - coming).sin().atan2((ahead - coming).cos()).to_degrees();
    // South is down, so to the right is more.
    match bend {
        -35.0..=35.0 => Turn::Straight,
        -155.0..-35.0 => Turn::Left,
        bend if bend > 35. && bend <= 155. => Turn::Right,
        _ => Turn::Back,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn road(name: &str, points: &[Point], ways: (bool, bool), level: u8) -> Road {
        Road {
            points: points.to_vec(),
            tier: Tier::Fine,
            level,
            detail: "residential".into(),
            speed: 10.,
            dislike: 1.,
            ways,
            name: name.into(),
        }
    }

    #[test]
    fn roads_meet_on_the_ground() {
        let both = (true, true);
        let count = |roads: &[Road]| joints(roads, &Grid::new(roads)).len();
        let across = || road("A", &[(0., 100.), (500., 100.)], both, 0);
        assert_eq!(count(&[across(), road("B", &[(100., 0.), (100., 300.)], both, 0)]), 1);
        assert_eq!(count(&[across(), road("B", &[(100., 0.), (100., 300.)], both, 1)]), 0);
        // One that ends on it, even if the tile does not say so exactly.
        assert_eq!(count(&[across(), road("B", &[(100., 103.), (100., 300.)], both, 0)]), 1);
        assert_eq!(count(&[across(), road("B", &[(100., 120.), (100., 300.)], both, 0)]), 0);
    }

    #[test]
    fn turns_are_to_the_right_side() {
        // At the equator, where a unit is largest.
        let from_the_corner = |across: f64, down: f64| {
            let corner = (100., UNITS / 2.);
            turn(&[(0., corner.1), corner], &[corner, (corner.0 + across, corner.1 + down)])
        };
        assert_eq!(from_the_corner(0., 100.), Turn::Right);
        assert_eq!(from_the_corner(0., -100.), Turn::Left);
        assert_eq!(from_the_corner(100., 20.), Turn::Straight);
        assert_eq!(from_the_corner(-100., 1.), Turn::Back);
    }

    #[test]
    fn a_long_way_reads_little() {
        let (oslo, bergen) =
            (Spot { latitude: 59.913, longitude: 10.752 }, Spot { latitude: 60.391, longitude: 5.322 });
        assert!(needed(oslo, bergen, Way::Walk).is_none());
        let pieces = needed(oslo, bergen, Way::Drive).unwrap();
        assert!(pieces.len() < 40, "{}", pieces.len());
        let near = Spot { latitude: 59.94, longitude: 10.70 };
        assert!(needed(oslo, near, Way::Walk).unwrap().iter().all(|piece| piece.level == 3));
    }
}
