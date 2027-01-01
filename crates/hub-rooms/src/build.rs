//! From what is known about a home to its triangles.
//!
//! The walls are what is left of the outline of a floor without its rooms. That way nobody has to say how thick a wall is or
//! how two of them meet, whatever shape the rooms have. The walls are then divided into pieces, because the ones between the
//! eye and a room are cut lower.

use glam::{Vec2, Vec3};

use crate::{
    area::{Area, Point, along, distance, dot, edges, sub, way},
    home::{Floor, Home, Opening, OpeningKind, Roof, Room, Side},
    model::{FaceKind, Look, Model, PieceKind, Sheet, within},
};

/// The paint of what one sees where a wall is cut.
const CUT: &str = "cut";

pub(crate) fn home(model: &mut Model, home: &Home) {
    model.paint(CUT);
    let outlines = home.floors.iter().map(|floor| Area::new(&floor.outlines)).collect::<Vec<_>>();
    let things = home.floors.iter().flat_map(|floor| floor.things.iter().map(|thing| (thing, floor.level)));
    model.posts = things.flat_map(|(thing, level)| crate::things::posts(thing, level)).collect();
    for (index, floor) in home.floors.iter().enumerate() {
        let next = home.floors.get(index + 1).map(|next| (next, &outlines[index + 1]));
        let rest = Level::new(home, index, floor, &outlines[index], next).build(model);
        // One sees a floor from below where it reaches further out than the one below it.
        if let Some(below) = index.checked_sub(1).map(|below| &outlines[below]) {
            let look = Look::new(&floor.facade, rest).grain(0.08);
            model.flat(&outlines[index].without(below), Sheet::ceiling(floor.level), look);
        }
    }
    model.posts.clear();
    roofs(model, home, &outlines);
    for ground in &home.ground {
        let area = Area::new([&ground.corners.iter().map(|corner| corner.truncate()).collect()]);
        // On a slope, the floors below it are in the ground, so there is none of it in them.
        let least = ground.corners.iter().map(|corner| corner.z).fold(f32::MAX, f32::min);
        let below = home.floors.iter().zip(&outlines).filter(|(floor, _)| floor.level < least);
        let area = below.fold(area, |area, (_, outline)| area.without(outline));
        let middle = ground.corners.iter().sum::<Vec3>() / ground.corners.len().max(1) as f32;
        let piece = model.piece(0, PieceKind::Ground, middle.truncate());
        let even = |plane: &[f64; 3]| {
            let far = |corner: &Vec3| at(*plane, [f64::from(corner.x), f64::from(corner.y)]) - corner.z;
            ground.corners.iter().all(|corner| far(corner).abs() < 0.01)
        };
        let plane = plane(&ground.corners).filter(even);
        let height = |x: f32, y: f32| {
            if let Some(plane) = plane {
                return at(plane, [f64::from(x), f64::from(y)]);
            }
            let far = |corner: &&Vec3| corner.truncate().distance_squared(Vec2::new(x, y));
            ground.corners.iter().min_by(|a, b| far(a).total_cmp(&far(b))).map_or(0., |corner| corner.z)
        };
        model.bent(&area, Sheet::FLOOR, Look::new(&ground.paint, piece).grain(0.1), height);
    }
}

fn roofs(model: &mut Model, home: &Home, outlines: &[Area]) {
    let area = |roof: &Roof| Area::new([&roof.corners.iter().map(|corner| corner.truncate()).collect()]);
    let low = |roof: &Roof| roof.corners.iter().map(|corner| corner.z).fold(f32::MAX, f32::min);
    let others =
        home.roofs.iter().filter_map(|roof| Some((roof, area(roof), plane(&roof.corners)?))).collect::<Vec<_>>();
    for roof in &home.roofs {
        let Some(plane) = plane(&roof.corners) else { continue };
        // What is under it, unless that has a lower roof of its own, such as a garage below the eaves of the house.
        let covered = home.floors.iter().zip(outlines).fold(Area::default(), |all, (floor, outline)| {
            let lower = home.roofs.iter().filter(|other| low(other) > floor.level + 0.5 && low(other) < low(roof) - 1.);
            all.or(&lower.fold(outline.clone(), |rest, other| rest.without(&area(other))))
        });
        let area = area(roof);
        let middle = roof.corners.iter().sum::<Vec3>() / roof.corners.len() as f32;
        let piece = model.piece(home.floors.len().saturating_sub(1), PieceKind::Roof, middle.truncate());
        let up = |x: f32, y: f32| at(plane, [f64::from(x), f64::from(y)]);
        model.bent(&area, Sheet::FLOOR, Look::new(&roof.paint, piece).grain(0.08), up);
        let below = area.without(&covered);
        model.bent(&below, Sheet::ceiling(-roof.thick), Look::new(&roof.edge, piece).grain(0.08), up);
        // It has no side where another one goes on, such as at the ridge.
        let goes_on = |a: Point, b: Point| {
            others.iter().filter(|(other, ..)| !std::ptr::eq(*other, roof) && other.thick >= roof.thick).any(
                |(_, area, other)| {
                    [a, b].iter().all(|&end| area.far(end) < 0.01 && (at(*other, end) - at(plane, end)).abs() < 0.01)
                },
            )
        };
        for (a, b) in area.lines().flat_map(|line| edges(line)).filter(|(a, b)| !goes_on(*a, *b)) {
            let corner = |point: Point, down: f32| Vec3::new(point[0] as f32, point[1] as f32, at(plane, point) - down);
            let sheet = [corner(a, roof.thick), corner(b, roof.thick), corner(b, 0.), corner(a, 0.)];
            model.quad(sheet, Look::new(&roof.edge, piece));
        }
    }
}

/// The height at a point of `[a, b, c]`, which stands for `a * x + b * y + c`.
fn at([a, b, c]: [f64; 3], [x, y]: Point) -> f32 {
    (a * x + b * y + c) as f32
}

fn plane(corners: &[Vec3]) -> Option<[f64; 3]> {
    let first = *corners.first()?;
    let normal = corners.windows(2).map(|two| (two[0] - first).cross(two[1] - first)).sum::<Vec3>().as_dvec3();
    if normal.z.abs() < 1e-6 {
        return None;
    }
    let (a, b) = (-normal.x / normal.z, -normal.y / normal.z);
    let first = first.as_dvec3();
    Some([a, b, first.z - a * first.x - b * first.y])
}

/// How high something reaches, in parts that are flat or slope.
struct Tops(Vec<(Area, [f64; 3])>);

impl Tops {
    /// Below the next floor it is flat. Elsewhere it ends at the roof, and at the latest at `most`.
    fn new(home: &Home, outline: &Area, below: &Area, flat: f32, most: f32, level: f32) -> Self {
        let mut parts = vec![(outline.and(below), [0., 0., f64::from(flat)])];
        let mut open = outline.without(below);
        let mut planes = home
            .roofs
            .iter()
            .filter_map(|roof| {
                let [a, b, c] = plane(&roof.corners)?;
                let area = Area::new([&roof.corners.iter().map(|corner| corner.truncate()).collect()]);
                let high = roof.corners.iter().map(|corner| corner.z).fold(f32::MIN, f32::max);
                Some((high, area, [a, b, c - f64::from(roof.thick)]))
            })
            .filter(|(high, ..)| *high > level)
            .collect::<Vec<_>>();
        planes.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, area, [a, b, c]) in planes {
            let here = open.and(&area).and(&Area::half([a, b, c - f64::from(most)]));
            open = open.without(&here);
            parts.push((here, [a, b, c]));
        }
        parts.push((open, [0., 0., f64::from(most)]));
        parts.retain(|(area, _)| !area.is_empty());
        Self(parts)
    }

    fn at(&self, point: Point) -> Option<[f64; 3]> {
        self.0.iter().find(|(area, _)| area.contains(point)).map(|(_, plane)| *plane)
    }

    /// The upper edge of a wall from one point to another: how far along it, and how high.
    fn edge(&self, a: Point, b: Point, beside: Point) -> Vec<Point> {
        let (direction, length) = way(a, b);
        let mut stops = vec![0., length];
        for (from, to) in self.0.iter().flat_map(|(area, _)| area.lines()).flat_map(|line| edges(line)) {
            let edge = sub(to, from);
            let turn = direction[0] * edge[1] - direction[1] * edge[0];
            if turn.abs() < 1e-9 {
                continue;
            }
            let start = sub(from, a);
            let far = (start[0] * edge[1] - start[1] * edge[0]) / turn;
            let share = (start[0] * direction[1] - start[1] * direction[0]) / turn;
            if (1e-4..length - 1e-4).contains(&far) && (-1e-6..=1. + 1e-6).contains(&share) {
                stops.push(far);
            }
        }
        stops.sort_by(f64::total_cmp);
        stops.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        let mut line = Vec::new();
        for two in stops.windows(2) {
            let middle = along(along(a, direction, (two[0] + two[1]) / 2.), beside, 0.003);
            if let Some(plane) = self.at(middle) {
                line.extend([two[0], two[1]].map(|far| [far, f64::from(at(plane, along(a, direction, far)))]));
            }
        }
        line
    }
}

/// A door or window at its place in the wall.
struct Gap<'a> {
    opening: &'a Opening,
    middle: Point,
    /// To the right and out, as seen from inside.
    right: Point,
    out: Point,
    deep: f64,
    /// Whether it leads out of the house.
    outer: bool,
    /// The room at it, the one inside if there is one.
    room: Option<usize>,
    /// How high above the floor it starts.
    from: f32,
}

impl Gap<'_> {
    fn half(&self) -> [f64; 2] {
        [f64::from(self.opening.wide) / 2., self.deep / 2.]
    }

    fn area(&self) -> Area {
        let [wide, deep] = self.half();
        let corner = |s: f64, d: f64| along(along(self.middle, self.right, s * wide), self.out, d * (deep + 1e-4));
        Area::of(vec![corner(-1., -1.), corner(1., -1.), corner(1., 1.), corner(-1., 1.)])
    }

    /// A point of it: how far to the right, out and up from its lower middle.
    fn point(&self, right: f64, out: f64, z: f32) -> Vec3 {
        let point = along(along(self.middle, self.right, right), self.out, out);
        Vec3::new(point[0] as f32, point[1] as f32, z)
    }
}

struct Level<'a> {
    index: usize,
    floor: &'a Floor,
    outline: &'a Area,
    rooms: Vec<Area>,
    walls: Area,
    holes: Area,
    /// Where the next floor has none.
    holes_above: Area,
    gaps: Vec<Gap<'a>>,
    ceiling: Tops,
    facade: Tops,
    /// All corners of rooms and walls, where the side of a wall may change.
    corners: Vec<Point>,
}

impl<'a> Level<'a> {
    fn new(
        home: &Home,
        index: usize,
        floor: &'a Floor,
        outline: &'a Area,
        next: Option<(&'a Floor, &'a Area)>,
    ) -> Self {
        let rooms = floor.rooms.iter().map(|room| Area::new([&room.corners])).collect::<Vec<_>>();
        let inside = floor.rooms.iter().zip(&rooms).filter(|(room, _)| !room.outside);
        let walls = inside.fold(outline.clone(), |walls, (_, area)| walls.without(area));
        let above = next.map(|(_, outline)| outline.clone()).unwrap_or_default();
        let top = floor.level + floor.height;
        let next_level = next.map_or(top, |(next, _)| next.level);
        let ceiling = Tops::new(home, outline, &above, top, top, floor.level + 0.5);
        let facade = Tops::new(home, outline, &above, next_level, 100., floor.level + 0.5);
        let corners = rooms.iter().chain([&walls, outline]).flat_map(Area::lines).flatten().copied().collect();
        let holes = Area::new(&floor.holes);
        let holes_above = next.map(|(next, _)| Area::new(&next.holes)).unwrap_or_default();
        let gaps = Vec::new();
        let mut level =
            Self { index, floor, outline, rooms, walls, holes, holes_above, gaps, ceiling, facade, corners };
        level.gaps = floor.openings.iter().filter_map(|opening| level.gap(opening)).collect();
        level
    }

    /// Finds the wall that an opening belongs to.
    fn gap(&self, opening: &'a Opening) -> Option<Gap<'a>> {
        let at = [f64::from(opening.at.x), f64::from(opening.at.y)];
        let long_enough = |(a, b): &(Point, Point)| way(*a, *b).1 > f64::from(opening.wide) * 0.6;
        let (a, b) = self
            .walls
            .lines()
            .flat_map(|line| edges(line))
            .filter(long_enough)
            .min_by(|one, two| distance(at, one.0, one.1).total_cmp(&distance(at, two.0, two.1)))?;
        let (right, _) = way(a, b);
        // The wall is on the left of its edge.
        let into = [-right[1], right[0]];
        let foot = along(a, right, dot(sub(at, a), right));
        let half = f64::from(opening.wide) / 2.;
        let deep = [-0.8, -0.4, 0., 0.4, 0.8]
            .iter()
            .filter_map(|share| self.walls.ends(along(along(foot, right, share * half), into, 0.005), into))
            .min_by(f64::total_cmp)?
            + 0.005;
        let room = |point: Point| {
            let index = self.rooms.iter().position(|area| area.contains(point))?;
            (!self.floor.rooms[index].outside).then_some(index)
        };
        let (near, far) = (room(along(foot, into, -0.05)), room(along(foot, into, deep + 0.05)));
        let out = if near.is_some() { into } else { [-into[0], -into[1]] };
        Some(Gap {
            opening,
            middle: along(foot, into, deep / 2.),
            right: [out[1], -out[0]],
            out,
            deep,
            outer: near.is_none() || far.is_none(),
            room: near.or(far),
            // The floor goes through it then, without a step.
            from: if opening.from < 0.1 { 0. } else { opening.from },
        })
    }

    /// Gives back the piece of its floor.
    fn build(&self, model: &mut Model) -> u16 {
        let rest = model.piece(self.index, PieceKind::Rest, Vec2::ZERO);
        let rooms = self.rooms.iter().zip(&self.floor.rooms).filter(|(_, room)| !room.outside);
        model.inside.push(rooms.fold(Area::default(), |all, (area, _)| all.or(area)));
        self.floors(model, rest);
        let mut walls = Vec::new();
        for (area, kind) in self.pieces() {
            walls.push((self.piece(model, &area, kind), area));
        }
        // What hangs on a wall disappears with it.
        let hangs_on = |at: Vec3| {
            let point = [f64::from(at.x), f64::from(at.y)];
            let closest =
                walls.iter().map(|(piece, area)| (area.far(point), *piece)).min_by(|a, b| a.0.total_cmp(&b.0));
            closest.filter(|(far, _)| *far < 0.2)
        };
        let ceiling = |at: Vec2| {
            let plane = self.ceiling.at([f64::from(at.x), f64::from(at.y)])?;
            Some(Vec3::from(plane.map(|part| part as f32)))
        };
        let mut place = crate::things::Place {
            floor: self.index,
            level: self.floor.level,
            rest,
            hangs_on: &hangs_on,
            ceiling: &ceiling,
            standing: Vec::new(),
        };
        // What stands comes first, because something else may hang on it.
        // What is let into something else comes last.
        model.sunk =
            self.floor.things.iter().filter_map(|thing| crate::things::sunk(thing, self.floor.level)).collect();
        for turn in 0..3 {
            for thing in self.floor.things.iter().filter(|thing| crate::things::turn(thing) == turn) {
                place.thing(model, thing);
            }
        }
        model.sunk.clear();
        for lamp in &self.floor.lamps {
            place.lamp(model, lamp);
        }
        rest
    }

    fn floors(&self, model: &mut Model, rest: u16) {
        let Floor { level, height, .. } = *self.floor;
        for (room, area) in self.floor.rooms.iter().zip(&self.rooms) {
            if room.name.is_empty() {
                model.flat(area, Sheet::level(level), Look::new(CUT, rest).kind(FaceKind::Cap));
                continue;
            }
            let level = if room.outside { level - room.lower } else { level };
            model.flat(&area.without(&self.holes), Sheet::level(level), Look::new(&room.floor, rest));
            if room.outside {
                self.balcony(model, room, area, rest);
                continue;
            }
            let ceiling = room.ceiling.as_deref().unwrap_or("ceiling");
            for (part, plane) in &self.ceiling.0 {
                // Slopes that meet at a ridge overlap, so that there is no gap between them.
                let area = area.and(&part.wider(0.003)).without(&self.holes_above);
                let lift = |x: f32, y: f32| at(*plane, [f64::from(x), f64::from(y)]);
                model.bent(
                    &area,
                    Sheet::ceiling(0.),
                    Look::new(ceiling, rest).kind(FaceKind::Ceiling).grain(0.08),
                    lift,
                );
            }
        }
        let next = self.facade.0.first().map_or(level + height, |(_, plane)| plane[2] as f32);
        for (a, b) in self.holes_above.lines().flat_map(|line| edges(line)) {
            // Where a wall goes on above, it looks like the wall.
            let middle = [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
            let beside = |area: &Area| {
                let mut lines = area.lines().flat_map(|line| edges(line));
                lines.any(|(from, to)| distance(middle, from, to) < 0.02)
            };
            let wall = self.rooms.iter().zip(&self.floor.rooms).find(|(area, room)| !room.outside && beside(area));
            let paint = wall.map_or("ceiling", |(area, room)| side(area, &room.sides, middle).unwrap_or(&room.walls));
            model.upright(a, b, [level + height, next], Look::new(paint, rest));
        }
    }

    fn balcony(&self, model: &mut Model, room: &Room, area: &Area, rest: u16) {
        if room.thick <= 0. {
            return;
        }
        let high = self.floor.level - room.lower;
        let low = high - room.thick;
        let look = Look::new(room.ceiling.as_deref().unwrap_or(&room.floor), rest);
        model.flat(area, Sheet::ceiling(low), look.grain(0.08));
        for (a, b) in area.lines().flat_map(|line| edges(line)) {
            model.upright(b, a, [low, high], Look::new(&room.walls, rest));
        }
    }

    /// Divides the walls: one piece for every side of the outline, and what is inside in pieces without corners that go in.
    fn pieces(&self) -> Vec<(Area, PieceKind)> {
        let mut pieces = Vec::new();
        let mut inner = self.walls.clone();
        for line in self.outline.lines() {
            let sides = edges(line).map(|(a, b)| {
                let (right, length) = way(a, b);
                let into = [-right[1], right[0]];
                let deep = (1..10)
                    .filter_map(|tenth| {
                        let start = along(along(a, right, length * f64::from(tenth) / 10.), into, 0.005);
                        self.walls.contains(start).then(|| self.walls.ends(start, into)).flatten()
                    })
                    .min_by(f64::total_cmp);
                (a, right, into, deep.map_or(0., |deep| (deep + 0.005).min(0.6)))
            });
            let sides = sides.collect::<Vec<_>>();
            // Where the inner lines of two neighbours meet.
            let inside = |index: usize| {
                let (a, right, into, deep) = sides[index];
                let (_, right_before, into_before, deep_before) = sides[(index + sides.len() - 1) % sides.len()];
                let turn = right_before[0] * right[1] - right_before[1] * right[0];
                if turn.abs() < 1e-3 {
                    return along(a, into, deep);
                }
                let before = along(a, into_before, deep_before);
                let to = sub(along(a, into, deep), before);
                along(before, right_before, (to[0] * right[1] - to[1] * right[0]) / turn)
            };
            for index in 0..sides.len() {
                let next = (index + 1) % sides.len();
                let quad = Area::of(vec![sides[index].0, sides[next].0, inside(next), inside(index)]);
                let area = inner.and(&quad);
                inner = inner.without(&quad);
                let out = [-sides[index].2[0], -sides[index].2[1]];
                pieces.push((area, PieceKind::Outer(Vec2::new(out[0] as f32, out[1] as f32))));
            }
        }
        pieces.extend(inner.convex().into_iter().map(|area| (area, PieceKind::Inner)));
        pieces.retain(|(area, _)| !area.is_empty());
        pieces
    }

    fn piece(&self, model: &mut Model, area: &Area, kind: PieceKind) -> u16 {
        let count = area.lines().flatten().count().max(1) as f64;
        let middle =
            area.lines().flatten().fold([0.; 2], |sum, point| [sum[0] + point[0] / count, sum[1] + point[1] / count]);
        let piece = model.piece(self.index, kind, Vec2::new(middle[0] as f32, middle[1] as f32));
        for (a, b) in area.lines().flat_map(|line| edges(line)) {
            for (a, b) in self.split(a, b) {
                self.side(model, a, b, piece);
            }
        }
        let gaps = self.gaps.iter().fold(Area::default(), |all, gap| all.or(&gap.area()));
        let cap = Look::new(CUT, piece).kind(FaceKind::Cap);
        // Where a gap reaches the ceiling, there is no wall above it, also if something else is below it.
        let open = self.gaps.iter().filter(|gap| gap.opening.to >= self.floor.height);
        let open = open.fold(Area::default(), |all, gap| all.or(&gap.area()));
        for (part, plane) in &self.ceiling.0 {
            let lift = |x: f32, y: f32| at(*plane, [f64::from(x), f64::from(y)]);
            model.bent(&area.without(&gaps).and(part), Sheet::FLOOR, cap, lift);
            for gap in &self.gaps {
                let [from, to] = [gap.from, gap.opening.to].map(|z| z + self.floor.level);
                let area = gap.area().and(area).and(part);
                if gap.opening.to < self.floor.height {
                    let area = area.without(&open);
                    model.bent(&area, Sheet::FLOOR, cap.kind(FaceKind::Lintel { from, to }), lift);
                } else if gap.from > 0. {
                    // There is no wall above it, so the wall already ends below it.
                    model.bent(&area, Sheet::FLOOR, cap, |_, _| from - 0.001);
                }
            }
        }
        for gap in self.gaps.iter().filter(|gap| area.contains(gap.middle)) {
            self.opening(model, gap, piece);
        }
        piece
    }

    /// Divides the side of a wall where something else begins behind it.
    fn split(&self, a: Point, b: Point) -> Vec<(Point, Point)> {
        let (direction, length) = way(a, b);
        let on_it = self.corners.iter().filter(|corner| distance(**corner, a, b) < 0.002);
        let mut stops = on_it.map(|corner| dot(sub(*corner, a), direction)).collect::<Vec<_>>();
        stops.retain(|far| *far > 0.003 && *far < length - 0.003);
        stops.extend([0., length]);
        stops.sort_by(f64::total_cmp);
        stops.dedup_by(|a, b| (*a - *b).abs() < 0.003);
        stops.windows(2).map(|two| (along(a, direction, two[0]), along(a, direction, two[1]))).collect()
    }

    fn side(&self, model: &mut Model, a: Point, b: Point, piece: u16) {
        let (direction, length) = way(a, b);
        if length < 0.002 {
            return;
        }
        let out = [direction[1], -direction[0]];
        let beside = along(along(a, direction, length / 2.), out, 0.004);
        let room =
            self.rooms.iter().zip(&self.floor.rooms).position(|(area, room)| !room.outside && area.contains(beside));
        let level = self.floor.level;
        let (paint, kind, low, top) = if self.walls.contains(beside) {
            (CUT, FaceKind::Joint, level, self.ceiling.edge(a, b, out))
        } else if let Some(room) = room {
            let known = &self.floor.rooms[room];
            let kind = if known.name.is_empty() { FaceKind::Joint } else { FaceKind::Plain };
            let paint = side(&self.rooms[room], &known.sides, beside).unwrap_or(&known.walls);
            let paint = if known.name.is_empty() { CUT } else { paint };
            model.pieces[piece as usize].rooms.push((room, Vec2::new(out[0] as f32, out[1] as f32)));
            (paint, kind, level, self.ceiling.edge(a, b, out))
        } else {
            let paint = side(self.outline, &self.floor.sides, beside).unwrap_or(&self.floor.facade);
            let low = if self.index == 0 { level - 0.4 } else { level };
            (paint, FaceKind::Plain, low, self.facade.edge(a, b, [-out[0], -out[1]]))
        };
        // It overlaps a little with its neighbours, because otherwise one sees the sky between them. What is inside a
        // wall must not look out of its corners though.
        let more = if kind == FaceKind::Joint { -0.003 } else { 0.0015 };
        let wider = |far: f64| {
            if far < 1e-6 {
                -more
            } else if far > length - 1e-6 {
                length + more
            } else {
                far
            }
        };
        let mut outline = vec![[wider(0.), f64::from(low) - 0.002], [wider(length), f64::from(low) - 0.002]];
        outline.extend(top.iter().rev().map(|[far, z]| [wider(*far), z.max(f64::from(low) + 0.01)]));
        let mut face = Area::of(outline);
        let mut doors = Vec::new();
        for gap in &self.gaps {
            let [wide, deep] = gap.half();
            let Some(part) = within(a, b, gap.middle, gap.right, [wide, deep + 0.002]) else { continue };
            // Where it goes on in the next part of the wall, nothing may be left at its edge.
            let [from, to] = part.map(|share| share * length);
            let [from, to] =
                [if from < 1e-6 { -0.01 } else { from }, if to > length - 1e-6 { length + 0.01 } else { to }];
            let sill = if gap.from > 0. || low < level { gap.from + level } else { low - 0.01 };
            let [sill, lintel] = [sill, gap.opening.to + level].map(f64::from);
            face = face.without(&Area::of(vec![[from, sill], [to, sill], [to, lintel], [from, lintel]]));
            if gap.from <= 0. {
                doors.push([from, to]);
            }
        }
        let corner = |point: Point, z: f32| Vec3::new(point[0] as f32, point[1] as f32, z);
        let right = Vec3::new(direction[0] as f32, direction[1] as f32, 0.);
        let grain = if room.is_some() { 0.04 } else { 0.08 };
        let sheet = Sheet { at: corner(a, 0.), right, up: Vec3::Z, under: false };
        model.flat(&face, sheet, Look::new(paint, piece).kind(kind).grain(grain));
        let Some(known) = room.map(|room| &self.floor.rooms[room]) else { return };
        doors.sort_by(|a, b| a[0].total_cmp(&b[0]));
        if let Some(paint) = &known.skirting {
            self.strip(model, (a, b, out), &doors, ([level, level + 0.07], 0.012), Look::new(paint, piece));
        }
        let ceiling = level + self.floor.height;
        if let Some(paint) =
            known.cornice.as_ref().filter(|_| top.iter().all(|[_, z]| (*z as f32 - ceiling).abs() < 0.01))
        {
            self.strip(model, (a, b, out), &[], ([ceiling, ceiling - 0.045], 0.018), Look::new(paint, piece));
        }
    }

    /// A strip along a wall, such as a skirting. `high` is where it meets the floor or the ceiling, and where it ends.
    fn strip(
        &self,
        model: &mut Model,
        (a, b, out): (Point, Point, Point),
        doors: &[[f64; 2]],
        (high, thick): ([f32; 2], f64),
        look: Look,
    ) {
        let (direction, length) = way(a, b);
        // Around a corner its front is longer or shorter than its back. At a door it ends with a side of its own.
        let turns = |end: Point, direction: Point| {
            let beyond = along(end, direction, 0.006);
            if self.walls.contains(along(beyond, out, 0.006)) {
                -thick
            } else if self.walls.contains(along(beyond, out, -0.006)) {
                0.
            } else {
                thick
            }
        };
        let hangs = high[1] < high[0];
        let sides = [high[0].min(high[1]), high[0].max(high[1])];
        let mut from = 0.;
        for door in doors.iter().copied().chain([[length + 1.; 2]]) {
            let to = door[0].min(length);
            if to - from > 0.02 {
                let (start, end) = (along(a, direction, from), along(a, direction, to));
                let back = [-direction[0], -direction[1]];
                let longer = [
                    if from > 0. { None } else { Some(turns(start, back)) },
                    if to < length { None } else { Some(turns(end, direction)) },
                ];
                let front = along(along(start, out, thick), back, longer[0].unwrap_or(0.));
                let far = along(along(end, out, thick), direction, longer[1].unwrap_or(0.));
                model.upright(far, front, sides, look);
                let edge = if hangs { [end, far, front, start] } else { [start, front, far, end] };
                model.quad(edge.map(|point| Vec3::new(point[0] as f32, point[1] as f32, high[1])), look);
                if longer[0].is_none() {
                    model.upright(front, start, sides, look);
                }
                if longer[1].is_none() {
                    model.upright(end, far, sides, look);
                }
            }
            from = door[1].max(from);
        }
    }

    fn opening(&self, model: &mut Model, gap: &Gap, piece: u16) {
        let opening = gap.opening;
        let top = self.floor.height;
        let [low, high] = [gap.from, opening.to.min(top)].map(|z| z + self.floor.level);
        // There may be nothing above it, such as at the landing of stairs.
        let open = opening.to >= top && self.holes_above.contains(gap.middle);
        let [wide, deep] = gap.half();
        let room = gap.room.map(|room| &self.floor.rooms[room]);
        let lining = match opening.kind {
            _ if gap.outer && opening.lining.is_some() => opening.lining.as_deref().unwrap_or_default(),
            OpeningKind::Gap => room.map_or("ceiling", |room| room.walls.as_str()),
            _ if opening.frame.is_empty() => "ceiling",
            _ if gap.outer => "ceiling",
            _ => &opening.frame,
        };
        // What is outside of the window itself looks like its frame.
        let frame = if gap.outer { (deep - 0.09).max(-deep) } else { deep };
        // Up to its pane it belongs to the room.
        let corner = |right: f64, out: f64| {
            let point = gap.point(right, out, 0.);
            [f64::from(point.x), f64::from(point.y)]
        };
        let pane = if gap.outer { frame + 0.01 } else { deep } + 0.001;
        let inside = [(-wide, -deep - 0.001), (wide, -deep - 0.001), (wide, pane), (-wide, pane)];
        let inside = Area::of(inside.map(|(right, out)| corner(right, out)).to_vec());
        model.inside[self.index] = model.inside[self.index].or(&inside);
        if let Some(sill) = opening.sill.as_ref().filter(|_| gap.outer && gap.from > 0.) {
            // It is a little wider than the window and reaches into the room.
            let (thick, more) = (0.022, 0.03);
            crate::things::board(
                model,
                [gap.point(0., -deep - more, low - thick), gap.point(0., -deep, low - thick)],
                wide as f32 * 2. + 0.06,
                thick,
                Look::new(sill, piece),
            );
        }
        for (from, to, lining) in [(-deep, frame, lining), (frame, deep, opening.frame.as_str())] {
            if to - from < 1e-3 {
                continue;
            }
            let look = Look::new(lining, piece);
            for side in [-1., 1.] {
                // A wall reaches a little beyond its corners, so this does, too.
                let more = if opening.kind == OpeningKind::Gap { 0.0015 } else { 0. };
                let ends = [from - more, to + more];
                let edge = if side > 0. { [ends[1], ends[0]] } else { ends };
                let edge = edge.map(|out| gap.point(wide * side, out, low));
                let up = Vec3::Z * (high - low);
                model.quad([edge[0], edge[1], edge[1] + up, edge[0] + up], look);
            }
            let ring = |z: f32| {
                [(-wide, from), (wide, from), (wide, to), (-wide, to)].map(|(right, out)| gap.point(right, out, z))
            };
            let sill = match &opening.sill {
                _ if gap.from <= 0. && from < 0. => room.map_or(lining, |room| room.floor.as_str()),
                Some(sill) if gap.outer && from < 0. => sill,
                _ => lining,
            };
            model.quad(ring(low), Look::new(sill, piece));
            if !open {
                let [a, b, c, d] = ring(high);
                model.quad([d, c, b, a], look);
            }
        }
        crate::things::opening(model, piece, opening, [low, high], gap.deep, gap.outer, |right, out, z| {
            gap.point(right, out, z)
        });
    }
}

/// The paint of the side at a point, if that side has one of its own.
fn side<'a>(area: &Area, sides: &'a [Side], point: Point) -> Option<&'a str> {
    let closest = |point: Point| {
        let all = area.lines().flat_map(|line| edges(line)).enumerate();
        all.min_by(|(_, one), (_, two)| distance(point, one.0, one.1).total_cmp(&distance(point, two.0, two.1)))
            .map(|(index, _)| index)
    };
    let here = closest(point)?;
    let known = sides.iter().find(|side| closest([f64::from(side.near.x), f64::from(side.near.y)]) == Some(here));
    known.map(|side| side.paint.as_str())
}
