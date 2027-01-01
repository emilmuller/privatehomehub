//! Where everyone is in the picture. Each one starts beside the next one on its way to the hub, with as much of the circle as
//! there is behind it, and they push each other away. Then the whole is turned until it fits into the room best, with every
//! name to be read and as few lines as possible over them.

use std::{collections::BTreeMap, f32::consts::TAU};

use hub_protocol::house::ThreadKind;

use super::{Map, Node};

/// Somebody in the picture, in pixels from its middle.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Place {
    pub at: Point,
    /// On which side of it its name is.
    pub name: Side,
    /// A line goes through its name all the same.
    pub is_crossed: bool,
}

/// Along each axis, 0 is in the middle, −1 is left or above, and 1 is right or below.
pub type Side = [i8; 2];

pub type Point = [f32; 2];

/// The widest that a name can be, and how high it is with two lines.
pub const NAME: [f32; 2] = [112., 32.];
/// Between somebody and their name.
const GAP: f32 = 4.;
/// Names above or below somebody, and on one side of them, begin so far from their middle. A line has room there.
pub const CORNER: f32 = 6.;
/// The hub has a glow around it.
pub const GLOW: f32 = 9.;
/// Most names are below. The numbers say how much worse the other sides look.
const SIDES: [(Side, f32); 8] = [
    ([0, 1], 0.),
    ([0, -1], 0.3),
    ([1, 1], 0.5),
    ([-1, 1], 0.5),
    ([1, 0], 0.5),
    ([-1, 0], 0.5),
    ([1, -1], 0.7),
    ([-1, -1], 0.7),
];
/// What one of them needs with its name below it.
const BESIDE: [f32; 2] = [NAME[0] + 6., 88.];
/// A name has so many letters in one line, and each of them is about so wide.
const LETTERS: usize = 17;
const LETTER: f32 = 6.4;
/// What is free around all of them.
const MARGIN: [f32; 2] = [64., 46.];
/// From one router to the next, and from a router to a device that depends on it.
const TO_A_ROUTER: f32 = 172.;
const TO_A_DEVICE: f32 = 122.;
/// The picture grows into the room, and along one side of it more than along the other.
const LARGEST: f32 = 1.3;
const STRETCH: f32 = 1.7;
/// Everything behind a router is on the far side of it, and doesn't come back around the hub.
const WIDEST: f32 = TAU * 0.46;
const STEPS: usize = 260;
/// In the end, they only make room for each other.
const LAST_STEPS: usize = 60;
/// How many ways to turn the whole are tried.
const TURNS: usize = 24;
/// For so many of them, the best ones, every name is tried on every side.
const NAMED: usize = 6;

/// Where each of them is in a room of this size. `before` is where they were, if somebody has seen them: then they stay
/// near that, so that the picture doesn't spin around because of one new device. The number is 1 where every name has its
/// room, and less where there are too many for that.
pub fn arrange(map: &Map, room: [f32; 2], before: &[Option<Point>]) -> (Vec<Place>, f32) {
    let shape = relax(map);
    let turned = (0..TURNS).map(|turn| {
        let (sin, cos) = (TAU * turn as f32 / TURNS as f32).sin_cos();
        let (points, size) = fit(shape.iter().map(|[x, y]| [x * cos - y * sin, x * sin + y * cos]).collect(), room);
        let moves: Vec<f32> = points
            .iter()
            .zip(before)
            .filter_map(|(now, before)| before.map(|before| (now[0] - before[0]).hypot(now[1] - before[1])))
            .collect();
        let moves = moves.iter().sum::<f32>() / moves.len().max(1) as f32 / room[0].hypot(room[1]).max(1.);
        // What can't be read is the worst, and then what is hard to follow.
        ((1. - size) * 40. + tangle(map, &points) + moves * 25., points, size)
    });
    let mut turned: Vec<_> = turned.collect();
    turned.sort_by(|(one, ..), (other, ..)| one.total_cmp(other));
    turned.truncate(NAMED);
    let named = turned.into_iter().map(|(bad, points, size)| {
        let (places, clutter) = name(map, &points, room);
        (bad + clutter, (places, size))
    });
    named.min_by(|(one, _), (other, _)| one.total_cmp(other)).map(|(_, best)| best).unwrap_or_default()
}

/// Their shape without regard to any room.
fn relax(map: &Map) -> Vec<Point> {
    let mut points = begin(map);
    let pulls: Vec<(usize, usize, f32)> = map
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(one, node)| {
            let (next, _) = node.next.as_ref()?;
            let is_router = node.is_router() || node.is_hub();
            Some((one, *next, if is_router { TO_A_ROUTER } else { TO_A_DEVICE }))
        })
        .collect();
    for step in 0..STEPS {
        let mut moves = vec![[0_f32; 2]; points.len()];
        for (one, other, length) in &pulls {
            let (away, distance) = away(points[*one], points[*other], *one);
            let by = (length - distance) * 0.12;
            add(&mut moves[*one], away, by);
            add(&mut moves[*other], away, -by);
        }
        for one in 0..points.len() {
            for other in one + 1..points.len() {
                let (away, distance) = away(points[one], points[other], one);
                let by = (9_000. / distance.max(40.).powi(2)) * 1.4;
                add(&mut moves[one], away, by);
                add(&mut moves[other], away, -by);
            }
        }
        for (point, by) in points.iter_mut().zip(moves) {
            add(point, by, 1. - step as f32 / STEPS as f32);
        }
    }
    points
}

/// The middle of all of them, and how large they are together.
fn extent(points: &[Point]) -> (Point, Point) {
    let ends = |axis: usize| {
        let all = points.iter().map(|point| point[axis]);
        all.fold((f32::MAX, f32::MIN), |(low, high), one| (low.min(one), high.max(one)))
    };
    let [(left, right), (top, bottom)] = [ends(0), ends(1)];
    ([(left + right) / 2., (top + bottom) / 2.], [(right - left).max(1.), (bottom - top).max(1.)])
}

/// Makes the lines as long as there is room for. If that isn't enough for all names, everything gets smaller, and the
/// second number says how much.
fn fit(mut points: Vec<Point>, room: [f32; 2]) -> (Vec<Point>, f32) {
    let free = [0, 1].map(|axis| (room[axis] - 2. * MARGIN[axis]).max(40.));
    let (_, large) = extent(&points);
    let whole = [free[0] / large[0], free[1] / large[1]];
    let least = whole[0].min(whole[1]).min(LARGEST);
    let scale = whole.map(|whole| whole.min(least * STRETCH).min(LARGEST));
    points.iter_mut().for_each(|point| *point = [point[0] * scale[0], point[1] * scale[1]]);
    (0..LAST_STEPS).for_each(|_| make_room(&mut points));
    let (middle, large) = extent(&points);
    let size = (free[0] / large[0]).min(free[1] / large[1]).min(1.);
    (points.into_iter().map(|[x, y]| [(x - middle[0]) * size, (y - middle[1]) * size]).collect(), size)
}

/// Moves both apart where one would cover the other.
fn make_room(points: &mut [Point]) {
    for one in 0..points.len() {
        for other in one + 1..points.len() {
            let between = [points[other][0] - points[one][0], points[other][1] - points[one][1]];
            let missing = [BESIDE[0] - between[0].abs(), BESIDE[1] - between[1].abs()];
            if missing[0] <= 0. || missing[1] <= 0. {
                continue;
            }
            // The shorter way, as a part of the room that it needs.
            let axis = usize::from(missing[1] / BESIDE[1] < missing[0] / BESIDE[0]);
            let side = if between[axis] < 0. { -1. } else { 1. };
            let by = missing[axis] * side * 0.5;
            points[one][axis] -= by;
            points[other][axis] += by;
        }
    }
}

/// From the upper left to the lower right.
type Box = [Point; 2];

/// From the middle of somebody to their edge.
pub fn reach(node: &Node) -> f32 {
    match node.kind {
        _ if node.is_hub() => 27.,
        ThreadKind::Router => 22.,
        _ => 17.,
    }
}

/// From the middle of somebody to their name, if that is above, below or beside them. They may be smaller than usual.
pub fn to_name(node: &Node, size: f32) -> f32 {
    (reach(node) + if node.is_hub() { GLOW } else { 0. }) * size + GAP
}

/// Where a name is, as far as one can tell without drawing it.
fn name_box(node: &Node, at: Point, side: Side) -> Box {
    let letters = node.name.chars().count();
    let wide = (letters as f32 * LETTER).min(NAME[0]);
    let high = if letters > LETTERS { NAME[1] } else { NAME[1] / 2. };
    let away = to_name(node, 1.);
    let beside = if side[1] == 0 { away + GAP } else { CORNER };
    let left = match side[0] {
        0 => -wide / 2.,
        1 => beside,
        _ => -wide - beside,
    };
    let top = match side[1] {
        0 => -high / 2.,
        1 => away,
        _ => -away - high,
    };
    let [left, top] = [at[0] + left, at[1] + top];
    [[left, top], [left + wide, top + high]]
}

/// Where a line between two routers bends to if no messages go over it, so that it goes around the hub and not through it.
pub fn bend(one: Point, other: Point, hub: Point) -> Point {
    let middle = [(one[0] + other[0]) / 2., (one[1] + other[1]) / 2.];
    let (x, y) = (other[0] - one[0], other[1] - one[1]);
    let side = if (middle[1] - hub[1]) * x - (middle[0] - hub[0]) * y < 0. { -1. } else { 1. };
    [middle[0] - y * side * 0.2, middle[1] + x * side * 0.2]
}

/// The pieces of each line, and whether messages go over it.
fn pieces(map: &Map, points: &[Point]) -> Vec<(bool, Vec<Point>)> {
    const PIECES: usize = 6;
    let pieces = |ends: [usize; 2]| {
        let [from, to] = ends.map(|end| points[end]);
        let over = bend(from, to, points[0]);
        let at = |share: f32, axis: usize| {
            let left = 1. - share;
            left * left * from[axis] + 2. * left * share * over[axis] + share * share * to[axis]
        };
        (0..=PIECES).map(|piece| [0, 1].map(|axis| at(piece as f32 / PIECES as f32, axis))).collect()
    };
    let line = |line: &super::Line| match line.is_way {
        true => (true, line.ends.map(|end| points[end]).to_vec()),
        false => (false, pieces(line.ends)),
    };
    map.lines.iter().map(line).collect()
}

/// Puts each name where there is room for it, and says how hard the whole is to read.
fn name(map: &Map, points: &[Point], room: [f32; 2]) -> (Vec<Place>, f32) {
    let lines = pieces(map, points);
    let crossed = |name: Box, is_way: bool| {
        let of_kind = lines.iter().filter(|(one, _)| *one == is_way);
        of_kind.filter(|(_, line)| line.windows(2).any(|ends| crosses(ends[0], ends[1], name))).count()
    };
    let discs: Vec<Box> = points
        .iter()
        .zip(&map.nodes)
        .map(|([x, y], node)| {
            let reach = to_name(node, 1.);
            [[x - reach, y - reach], [x + reach, y + reach]]
        })
        .collect();
    let usual = |at: &Point| Place { at: *at, name: SIDES[0].0, is_crossed: false };
    let mut places: Vec<Place> = points.iter().map(usual).collect();
    let mut names: Vec<Box> =
        places.iter().zip(&map.nodes).map(|(place, node)| name_box(node, place.at, place.name)).collect();
    let mut clutter = 0.;
    // The second time, each of them knows where the others want to be.
    for _ in 0..2 {
        clutter = 0.;
        for (one, place) in places.iter_mut().enumerate() {
            let bad = |(side, bad): (Side, f32)| {
                let name = name_box(&map.nodes[one], place.at, side);
                let others = (0..names.len()).filter(|other| *other != one);
                let covers =
                    others.filter(|other| overlap(name, discs[*other]) || overlap(name, names[*other])).count();
                let is_outside = (0..2).any(|axis| name[0][axis] < -room[axis] / 2. || name[1][axis] > room[axis] / 2.);
                let ways = crossed(name, true);
                let all = bad
                    + covers as f32 * 10.
                    + f32::from(u8::from(is_outside)) * 6.
                    + ways as f32 * 2.
                    + crossed(name, false) as f32 * 0.8;
                (all, side, ways > 0, name)
            };
            let Some((bad, side, is_crossed, name)) =
                SIDES.into_iter().map(bad).min_by(|one, other| one.0.total_cmp(&other.0))
            else {
                continue;
            };
            (place.name, place.is_crossed, names[one]) = (side, is_crossed, name);
            clutter += bad;
        }
    }
    (places, clutter)
}

fn overlap(one: Box, other: Box) -> bool {
    (0..2).all(|axis| one[0][axis] < other[1][axis] && other[0][axis] < one[1][axis])
}

/// Whether the line goes through the box.
fn crosses(from: Point, to: Point, through: Box) -> bool {
    let (mut begins, mut ends) = (0_f32, 1_f32);
    for axis in 0..2 {
        let along = to[axis] - from[axis];
        let [low, high] = [through[0][axis] - from[axis], through[1][axis] - from[axis]];
        if along.abs() < 0.001 {
            if low > 0. || high < 0. {
                return false;
            }
            continue;
        }
        let (one, other) = (low / along, high / along);
        (begins, ends) = (begins.max(one.min(other)), ends.min(one.max(other)));
    }
    begins < ends
}

/// How many lines go over each other or through somebody else.
fn tangle(map: &Map, points: &[Point]) -> f32 {
    let ways: Vec<[usize; 2]> = map.lines.iter().filter(|line| line.is_way).map(|line| line.ends).collect();
    let mut bad = 0.;
    for (index, ends) in ways.iter().enumerate() {
        let [from, to] = ends.map(|end| points[end]);
        let through = points.iter().enumerate().filter(|(one, [x, y])| {
            let disc = [[x - 20., y - 20.], [x + 20., y + 20.]];
            !ends.contains(one) && crosses(from, to, disc)
        });
        bad += through.count() as f32 * 4.;
        let side = |from: Point, to: Point, point: Point| {
            (to[0] - from[0]) * (point[1] - from[1]) - (to[1] - from[1]) * (point[0] - from[0])
        };
        let over = ways[index + 1..].iter().filter(|other| {
            let [start, end] = other.map(|end| points[end]);
            !other.iter().any(|end| ends.contains(end))
                && side(from, to, start) * side(from, to, end) < 0.
                && side(start, end, from) * side(start, end, to) < 0.
        });
        bad += over.count() as f32 * 3.;
    }
    bad
}

/// In which direction the one is from the other, and how far.
fn away(one: Point, other: Point, number: usize) -> (Point, f32) {
    let (x, y) = (one[0] - other[0], one[1] - other[1]);
    let distance = x.hypot(y);
    if distance < 0.5 {
        // In the same place, any direction is as good as another.
        let (sin, cos) = (number as f32 * 2.4).sin_cos();
        return ([cos, sin], 0.5);
    }
    ([x / distance, y / distance], distance)
}

fn add(point: &mut Point, direction: Point, by: f32) {
    point[0] += direction[0] * by;
    point[1] += direction[1] * by;
}

fn begin(map: &Map) -> Vec<Point> {
    let mut behind: BTreeMap<Option<usize>, Vec<usize>> = BTreeMap::new();
    for (one, node) in map.nodes.iter().enumerate().skip(1) {
        behind.entry(node.next.as_ref().map(|(next, _)| *next)).or_default().push(one);
    }
    // Nobody knows yet how these are connected.
    let lost = behind.remove(&None).unwrap_or_default();
    behind.entry(Some(0)).or_default().extend(lost);
    let mut points = vec![[0.; 2]; map.nodes.len()];
    spread(0, -TAU / 4., TAU, &behind, &mut points);
    points
}

/// How much of the circle somebody needs with everyone behind them.
fn weight(one: usize, behind: &BTreeMap<Option<usize>, Vec<usize>>) -> f32 {
    let all: f32 = behind.get(&Some(one)).into_iter().flatten().map(|next| weight(*next, behind)).sum();
    all.max(1.)
}

fn spread(one: usize, direction: f32, width: f32, behind: &BTreeMap<Option<usize>, Vec<usize>>, points: &mut [Point]) {
    let Some(all) = behind.get(&Some(one)) else { return };
    let whole: f32 = all.iter().map(|next| weight(*next, behind)).sum();
    let mut from = direction - width / 2.;
    for next in all {
        let part = width * weight(*next, behind) / whole;
        let middle = from + part / 2.;
        from += part;
        let length = if behind.contains_key(&Some(*next)) { TO_A_ROUTER } else { TO_A_DEVICE };
        let (sin, cos) = middle.sin_cos();
        points[*next] = [points[one][0] + cos * length, points[one][1] + sin * length];
        // Whoever is alone behind somebody is straight behind them, and many have a fan.
        let many = behind.get(&Some(*next)).map_or(0, Vec::len) as f32;
        spread(*next, middle, (many * 0.55).min(WIDEST).max(part.min(WIDEST)), behind, points);
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::house::{ThreadKind, ThreadMember, ThreadNetwork};

    use super::{
        super::tests::{home, link, member},
        *,
    };

    const ROOM: [f32; 2] = [560., 660.];

    /// How many names are over somebody else or their name.
    fn covered(map: &Map, places: &[Place]) -> usize {
        let name = |one: usize| name_box(&map.nodes[one], places[one].at, places[one].name);
        let pairs = (0..places.len()).flat_map(|one| (0..places.len()).map(move |other| (one, other)));
        let is_over = |(one, other): &(usize, usize)| {
            let [x, y] = places[*other].at;
            let disc = [[x - 20., y - 20.], [x + 20., y + 20.]];
            one != other && (overlap(name(*one), disc) || overlap(name(*one), name(*other)))
        };
        pairs.filter(is_over).count()
    }

    #[test]
    fn every_name_can_be_read() {
        let (network, all) = home();
        let map = Map::new(&network, &all);
        for room in [ROOM, [1400., 700.], [420., 420.]] {
            let (places, _) = arrange(&map, room, &[]);
            assert_eq!(covered(&map, &places), 0, "{room:?}: {places:?}");
            assert!(!places.iter().any(|place| place.is_crossed), "{room:?}: {places:?}");
            let is_inside = |place: &Place| (0..2).all(|axis| place.at[axis].abs() <= room[axis] / 2. - 30.);
            assert!(places.iter().all(is_inside), "{room:?}: {places:?}");
            assert_eq!(places, arrange(&map, room, &[]).0, "it always looks the same");
        }
        let (places, _) = arrange(&map, ROOM, &[]);
        let points: Vec<Point> = places.iter().map(|place| place.at).collect();
        let (_, [wide, high]) = extent(&points);
        assert!(wide > ROOM[0] * 0.55 && high > ROOM[1] * 0.55, "it uses the room: {wide} x {high}");
    }

    #[test]
    fn a_new_device_changes_little() {
        let (mut network, all) = home();
        let before = Map::new(&network, &all);
        let (places, _) = arrange(&before, ROOM, &[]);
        network.members.push(member(0x0C07, ThreadKind::Sleeping, vec![link(network.members[1].address, 3)]));
        let map = Map::new(&network, &all);
        let was = |node: &crate::house::network::Node| before.nodes.iter().position(|one| one.is_same(node));
        let known: Vec<Option<Point>> = map.nodes.iter().map(|node| was(node).map(|place| places[place].at)).collect();
        let (now, _) = arrange(&map, ROOM, &known);
        let moved = now
            .iter()
            .zip(&known)
            .filter_map(|(now, before)| before.map(|before| (now.at[0] - before[0]).hypot(now.at[1] - before[1])));
        let furthest = moved.fold(0., f32::max);
        assert!(furthest < 200., "{furthest}");
    }

    #[test]
    fn a_large_home_is_ready_at_once() {
        // 12 routers in a chain of three rings, with 5 devices each.
        let routers: Vec<u16> = (1..=12).map(|number| number << 10).collect();
        let hub = ThreadMember {
            is_hub: true,
            ..member(0, ThreadKind::Router, routers[..4].iter().map(|one| link(*one, 3)).collect())
        };
        let mut members = vec![hub];
        for (index, router) in routers.iter().enumerate() {
            let links = index.checked_sub(4).map(|before| link(routers[before], 2)).into_iter().collect();
            members.push(member(*router, ThreadKind::Router, links));
            members.extend((1..=5).map(|child| member(router | child, ThreadKind::Sleeping, vec![link(*router, 2)])));
        }
        let map = Map::new(&ThreadNetwork { members, ..ThreadNetwork::default() }, &[]);
        let begun = std::time::Instant::now();
        let (places, _) = arrange(&map, [1100., 900.], &[]);
        let took = begun.elapsed();
        let (_, size) = extent(&places.iter().map(|place| place.at).collect::<Vec<_>>());
        assert!(places.len() == 73 && size[0] < 1100. && size[1] < 900., "{size:?}");
        assert!(took.as_millis() < 900, "nobody waits for it: {took:?}");
    }
}
