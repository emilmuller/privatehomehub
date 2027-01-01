//! Doors, windows and what else stays where it is.

use std::f32::consts::TAU;

use glam::{Quat, Vec2, Vec3};

use crate::{
    area::Area,
    fixtures,
    home::{Bars, Column, Lamp, LampKind, Opening, OpeningKind, Shape, Thing},
    model::{FaceKind, Light, Look, Model, PieceKind, Post, Sheet, Sunk},
};

/// From this height on, something hides the room behind it.
const HIGH: f32 = 1.3;

/// Where something is, and what is right, behind and above for it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    pub at: Vec3,
    pub turn: Quat,
}

impl Frame {
    pub fn new(at: Vec3, turned: f32) -> Self {
        Self { at, turn: Quat::from_rotation_z(turned.to_radians()) }
    }

    /// Something long, from one point to another.
    pub fn along(from: Vec3, to: Vec3) -> Self {
        let up = (to - from).normalize_or(Vec3::Z);
        let turn = if up.z.abs() > 0.99 {
            Quat::from_rotation_arc(Vec3::Z, up)
        } else {
            let right = up.cross(Vec3::Z).normalize();
            Quat::from_mat3(&glam::Mat3::from_cols(right, up.cross(right), up))
        };
        Self { at: from, turn }
    }

    pub fn point(&self, x: f32, y: f32, z: f32) -> Vec3 {
        self.at + self.turn * Vec3::new(x, y, z)
    }

    pub fn moved(&self, x: f32, y: f32, z: f32) -> Self {
        Self { at: self.point(x, y, z), ..*self }
    }

    /// The same, but what is above there is in front here. For round things on an upright side.
    pub fn forward(&self) -> Self {
        Self { turn: self.turn * Quat::from_rotation_x(TAU / 4.), ..*self }
    }
}

/// A box around the middle of its lower side. When it can be cut, its upper side moves down with the cut.
pub(crate) fn block(model: &mut Model, frame: Frame, size: Vec3, look: Look, cut: bool) {
    let (x, y, z) = (size.x / 2., size.y / 2., size.z);
    let corner = |sx: f32, sy: f32, z: f32| frame.point(sx * x, sy * y, z);
    let round = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)];
    for index in 0..4 {
        let (a, b) = (round[index], round[(index + 1) % 4]);
        model.quad([corner(a.0, a.1, 0.), corner(b.0, b.1, 0.), corner(b.0, b.1, z), corner(a.0, a.1, z)], look);
    }
    let top = if cut { look.kind(FaceKind::Cap) } else { look };
    for (z, look, under) in [(z, top, false), (0., look, true)] {
        let sheet = round.map(|(x, y)| corner(x, y, z));
        if let Some(rest) = without_sunk(model, sheet, look, size.z) {
            let level = sheet[0].z;
            model.flat(&rest, if under { Sheet::ceiling(level) } else { Sheet::level(level) }, look);
        } else if under {
            let [a, b, c, d] = sheet;
            model.quad([d, c, b, a], look);
        } else {
            model.quad(sheet, look);
        }
    }
}

/// What is left of a level side where something is let into it.
fn without_sunk(model: &mut Model, sheet: [Vec3; 4], look: Look, thick: f32) -> Option<Area> {
    let level = sheet[0].z;
    let here = Area::of(sheet.map(|at| [f64::from(at.x), f64::from(at.y)]).to_vec());
    let mut left = None;
    for sunk in &mut model.sunk {
        let down = sunk.top - level;
        if !(-0.003..sunk.deep).contains(&down) || here.and(&sunk.area).is_empty() {
            continue;
        }
        if down < 0.003 {
            sunk.into = Some((look.paint.into(), look.piece, thick));
        }
        left = Some(left.as_ref().unwrap_or(&here).without(&sunk.area));
    }
    left
}

/// A board from one point to another, which is how deep it is.
pub(crate) fn board(model: &mut Model, [from, to]: [Vec3; 2], wide: f32, thick: f32, look: Look) {
    let far = (to - from).truncate();
    let turned = far.y.atan2(far.x).to_degrees() - 90.;
    block(model, Frame::new((from + to) / 2., turned), Vec3::new(wide, far.length(), thick), look, false);
}

/// A point of an outline, its normal, and how far it is from the start of the outline.
pub(crate) type Edge = (Vec2, Vec2, f32);

/// Draws an outline at several heights, with the sides between them. `profile` says how far out and how high it is each time.
pub(crate) fn sweep(model: &mut Model, frame: Frame, profile: &[Vec2], look: Look, outline: impl Fn(f32) -> Vec<Edge>) {
    let mut far = vec![0.];
    for two in profile.windows(2) {
        far.push(far[far.len() - 1] + two[0].distance(two[1]));
    }
    let widest = profile.iter().map(|point| point.x).fold(f32::MIN, f32::max);
    let around = outline(widest).last().map_or(0., |edge| edge.2);
    let face = model.face(look, Vec2::new(around, far[far.len() - 1]));
    for (index, two) in profile.windows(2).enumerate() {
        let edge = two[1] - two[0];
        if edge.length() < 1e-5 {
            continue;
        }
        let slope = Vec2::new(edge.y, -edge.x).normalize();
        // Soft where the profile bends a little, sharp at its edges.
        let soft = |other: Option<&[Vec2]>| {
            let other = other.map(|two| two[1] - two[0]).filter(|other| other.length() > 1e-5);
            let other = other.map(|edge| Vec2::new(edge.y, -edge.x).normalize());
            other.filter(|other| other.dot(slope) > 0.75).map_or(slope, |other| (other + slope).normalize())
        };
        let normals = [
            soft(index.checked_sub(1).and_then(|before| profile.get(before..=index))),
            soft(profile.get(index + 1..index + 3)),
        ];
        let rings = [two[0], two[1]].map(|point| (outline(point.x), point.y));
        let mut corners = [Vec::new(), Vec::new()];
        for (end, (ring, z)) in rings.iter().enumerate() {
            for (at, normal, along) in ring {
                let normal = (*normal * normals[end].x).extend(normals[end].y);
                let light = Vec2::new(*along, far[index + end]);
                corners[end].push(model.corner(frame.point(at.x, at.y, *z), frame.turn * normal, light, face));
            }
        }
        for step in 1..rings[0].0.len() {
            let [a, b, c, d] = [corners[0][step - 1], corners[0][step], corners[1][step], corners[1][step - 1]];
            let long = |end: usize| rings[end].0[step].0.distance(rings[end].0[step - 1].0) > 1e-5;
            if long(0) {
                model.triangles.push([a, b, c]);
            }
            if long(1) {
                model.triangles.push([a, c, d]);
            }
        }
    }
}

/// Something round: radius and height of its outline, from the bottom to the top.
pub(crate) fn turned(model: &mut Model, frame: Frame, outline: &[Vec2], look: Look) {
    turned_part(model, frame, outline, ([0., 360.], 1.), look);
}

fn turned_part(model: &mut Model, frame: Frame, outline: &[Vec2], (part, oval): ([f32; 2], f32), look: Look) {
    let widest = outline.iter().map(|point| point.x).fold(0., f32::max);
    let [from, to] = part.map(f32::to_radians);
    let steps = (((widest * 90.).sqrt() * 9.).clamp(8., 72.) * (to - from).abs() / TAU).ceil().max(2.) as usize;
    sweep(model, frame, outline, look, |radius| {
        let edge = |step: usize| {
            let angle = (to - from) * step as f32 / steps as f32;
            let (sin, cos) = (from + angle).sin_cos();
            let normal = Vec2::new(cos, sin / oval).normalize();
            (Vec2::new(cos, sin * oval) * radius, normal, angle * widest)
        };
        (0..=steps).map(edge).collect()
    });
}

pub(crate) fn rod(model: &mut Model, from: Vec3, to: Vec3, radius: f32, look: Look) {
    let long = from.distance(to);
    let outline = [Vec2::ZERO, Vec2::new(radius, 0.), Vec2::new(radius, long), Vec2::new(0., long)];
    turned(model, Frame::along(from, to), &outline, look);
}

/// A bar with corners between two points.
pub(crate) fn bar(model: &mut Model, from: Vec3, to: Vec3, wide: f32, high: f32, look: Look) {
    block(model, Frame::along(from, to), Vec3::new(wide, high, from.distance(to)), look, false);
}

/// The frame, panes and door of an opening. `point` says where something is: to the right, out and up.
pub(crate) fn opening(
    model: &mut Model,
    piece: u16,
    opening: &Opening,
    [low, high]: [f32; 2],
    deep: f64,
    outer: bool,
    point: impl Fn(f64, f64, f32) -> Vec3,
) {
    let wide = opening.wide;
    let across = point(1., 0., low) - point(0., 0., low);
    let turned = across.y.atan2(across.x).to_degrees();
    // Outer windows and doors are closer to the outside.
    let out = if outer { (deep / 2. - 0.09).max(0.) } else { 0. };
    let at = |right: f32, z: f32| Frame::new(point(f64::from(right), out, z), turned);
    let look = Look::new(&opening.frame, piece);
    let post = |model: &mut Model, right: f32, thick: f32, [from, to]: [f32; 2], deep: f32| {
        block(model, at(right, from), Vec3::new(thick, deep, to - from), look, true);
    };
    if opening.kind == OpeningKind::Gap {
        return;
    }
    let thick = if outer { 0.055 } else { 0.04 };
    let depth = if outer { 0.1 } else { deep as f32 + 0.03 };
    for side in [-1., 1.] {
        post(model, side * (wide - thick) / 2., thick, [low, high], depth);
    }
    let bar = |model: &mut Model, right: f32, wide: f32, z: f32, thick: f32| {
        block(model, at(right, z), Vec3::new(wide, depth, thick), look, true);
    };
    bar(model, 0., wide - 2. * thick, high - thick, thick);
    // A door that begins above the floor has a frame on all four sides.
    let lifted = opening.from > 0.03;
    if outer || lifted {
        bar(model, 0., wide - 2. * thick, low, thick);
    }
    if !outer && opening.kind == OpeningKind::Door {
        // The boards on the wall around it, on both sides.
        let (broad, flat) = (0.06, 0.016);
        for side in [-1., 1.] {
            let front = side * (deep as f32 + flat) / 2.;
            let foot = if lifted { broad - 0.015 } else { 0. };
            let size = Vec3::new(broad, flat, high - low + broad - 0.015 + foot);
            for right in [-1., 1.] {
                let right = right * (wide / 2. + broad / 2. - 0.015);
                block(model, at(right, low - foot).moved(0., front, 0.), size, look, true);
            }
            let size = Vec3::new(wide - 0.03, flat, broad);
            for z in [Some(high - 0.015), lifted.then_some(low - foot)].into_iter().flatten() {
                block(model, at(0., z).moved(0., front, 0.), size, look, true);
            }
        }
    }
    let inside = [low + if outer || lifted { thick } else { 0.005 }, high - thick];
    let grip = opening.grip.as_deref().unwrap_or("handle");
    if let Some(leaf) = &opening.leaf {
        let look = Look::new(leaf, piece);
        let size = Vec3::new(wide - 2. * thick, 0.04, inside[1] - inside[0] - 0.005);
        // Which way its handle is from its hinges, and the side that it opens to.
        let (frame, way, opens) = match opening.open {
            Some(end) => {
                let hinges = [-1., 1.].map(|side| at(side * size.x / 2., inside[0]).at);
                // It hangs on the side that is as far from its end as it is wide.
                let off = |hinge: &Vec3| (hinge.truncate().distance(end) - size.x).abs();
                let other = usize::from(off(&hinges[0]) < off(&hinges[1]));
                let hinge = hinges[1 - other].truncate();
                let far = (end - hinge).normalize_or(Vec2::X);
                let opens = (hinges[other].truncate() - hinge).perp_dot(far).signum();
                let frame = Frame::new(hinges[1 - other], far.y.atan2(far.x).to_degrees());
                (frame.moved(size.x / 2., 0., 0.), 1., opens)
            }
            None => (at(0., inside[0]), opening.hand.side(), -1.),
        };
        let cut = opening.kind != OpeningKind::Gate;
        if opening.framed {
            // A thin panel, and the four boards around it.
            let (broad, panel) = ((size.x * 0.17).min(0.11), 0.018);
            let middle = size - Vec3::new(broad, 0., broad) * 2.;
            block(model, frame.moved(0., 0., broad), middle.with_y(panel), look, cut);
            for side in [-1., 1.] {
                let right = side * (size.x - broad) / 2.;
                block(model, frame.moved(right, 0., 0.), size.with_x(broad), look, cut);
            }
            for z in [0., size.z - broad] {
                block(model, frame.moved(0., 0., z), middle.with_y(size.y).with_z(broad), look, cut);
            }
        } else {
            block(model, frame, size, look, cut);
        }
        if opening.kind == OpeningKind::Door {
            let look = Look::new(grip, piece);
            let small = size.z < 1.4;
            let high = if small { size.z * 0.55 } else { low + 1.04 - inside[0] };
            for side in [1., -1.] {
                let front =
                    frame.moved(way * (size.x / 2. - if small { 0.05 } else { 0.062 }), -side * size.y / 2., high);
                let front =
                    Frame { turn: front.turn * Quat::from_rotation_z(if side > 0. { 0. } else { TAU / 2. }), ..front };
                if small {
                    fixtures::grip(model, front, look);
                } else {
                    fixtures::lever(model, front, -way * side, false, look);
                }
            }
            // What one sees of its hinges
            let hinges = if size.z < 1.4 { [0.12, 0.12] } else { [0.2, 0.2] };
            for z in [hinges[0], size.z - hinges[1] - 0.08] {
                let from = frame.moved(-way * (size.x / 2. + 0.002), opens * (size.y / 2. + 0.003), z);
                rod(model, from.at, from.at + Vec3::Z * 0.08, 0.0065, look);
            }
        }
        return;
    }
    let total = opening.panes.iter().sum::<f32>().max(1e-3);
    let mut from = -wide / 2. + thick;
    let count = opening.panes.len().max(1);
    let between = 0.07;
    let free = wide - 2. * thick - between * (count - 1) as f32;
    for index in 0..count {
        let pane = free * opening.panes.get(index).copied().unwrap_or(total) / total;
        // Each pane has a narrow frame of its own, a little further out. One that can be opened has a wider frame that is
        // further in, and a handle.
        let sash = opening.opens.iter().find(|sash| sash.pane == index);
        let (edge, thick, out) = if sash.is_some() { (0.05, 0.08, -0.022) } else { (0.022, 0.06, 0.012) };
        for side in [0., 1.] {
            let right = from + edge / 2. + side * (pane - edge);
            let high = inside[1] - inside[0];
            block(model, at(right, inside[0]).moved(0., out, 0.), Vec3::new(edge, thick, high), look, true);
            let z = inside[0] + side * (high - edge);
            let size = Vec3::new(pane - 2. * edge, thick, edge);
            block(model, at(from + pane / 2., z).moved(0., out, 0.), size, look, true);
        }
        if let Some(sash) = sash {
            let side = sash.handle.side();
            let right = from + pane / 2. + side * (pane - edge) / 2.;
            let look = Look::new(grip, piece);
            let front = at(right, 0.).moved(0., out - thick / 2., 0.);
            if opening.kind == OpeningKind::Door {
                fixtures::lever(model, front.moved(0., 0., low + 1.04), -side, true, look);
                let back = Frame { turn: front.turn * Quat::from_rotation_z(TAU / 2.), ..front };
                fixtures::lever(model, back.moved(0., -thick, low + 1.04), side, true, look);
            } else {
                let high = if opening.from > 0.3 { (inside[0] + inside[1]) / 2. } else { low + 1.05 };
                fixtures::catch(model, front.moved(0., 0., high), look);
            }
        }
        let corner = |right: f32, z: f32| at(from + right, z).at;
        let glass = [corner(0., inside[0]), corner(pane, inside[0]), corner(pane, inside[1]), corner(0., inside[1])];
        model.quad(glass, Look::new("glass", piece).kind(FaceKind::Clear));
        if outer {
            // Seen from inside, its first corner is on the left.
            model.panes.push([glass[1], glass[0] - glass[1], glass[3] - glass[0]]);
        }
        from += pane;
        if index + 1 < count {
            post(model, from + between / 2., between, inside, depth);
            from += between;
        }
    }
}

/// What is needed to put things onto a floor.
pub(crate) struct Place<'a> {
    pub floor: usize,
    pub level: f32,
    pub rest: u16,
    /// The wall next to a point, as how far away it is and its piece.
    pub hangs_on: &'a dyn Fn(Vec3) -> Option<(f64, u16)>,
    /// The ceiling above a point, as `[a, b, c]` for a height of `a * x + b * y + c`.
    pub ceiling: &'a dyn Fn(Vec2) -> Option<Vec3>,
    /// The high things that stand here, with their size and piece. An oven is cut off together with its cupboard.
    pub standing: Vec<(Frame, Vec3, u16)>,
}

/// Whether something is above the floor, and so has to be on something else.
fn hangs(thing: &Thing) -> bool {
    thing.at.z > 0.25
}

/// When something is built: what stands, what hangs on it, and then what is let in.
pub(crate) fn turn(thing: &Thing) -> usize {
    match thing.shape {
        Shape::Basin { .. } | Shape::Tap { .. } => 2,
        // A railing can end at a column.
        Shape::Railing { .. } => 1,
        _ => usize::from(hangs(thing)),
    }
}

/// The hole that something needs in what is around it.
pub(crate) fn sunk(thing: &Thing, level: f32) -> Option<Sunk> {
    let Shape::Basin { size, round, rim, .. } = thing.shape else { return None };
    let frame = Frame::new(thing.at + Vec3::Z * level, thing.turned);
    let edges = fixtures::Outline::new(size.truncate() / 2., round).at(rim * 0.5);
    let points = edges.iter().skip(1).map(|(at, ..)| {
        let at = frame.point(at.x, at.y, 0.);
        [f64::from(at.x), f64::from(at.y)]
    });
    Some(Sunk { area: Area::of(points.collect()), top: frame.at.z, deep: size.z, into: None })
}

impl Place<'_> {
    fn ceiling_at(&self, at: Vec3) -> Option<f32> {
        (self.ceiling)(at.truncate()).map(|plane| plane.x * at.x + plane.y * at.y + plane.z)
    }

    /// The piece that a thing disappears with, and whether that can be cut.
    fn piece(&mut self, model: &mut Model, thing: &Thing, frame: Frame, size: Vec3) -> (u16, bool) {
        let high = |model: &mut Model| model.piece(self.floor, PieceKind::High, frame.at.truncate());
        if !hangs(thing) {
            if size.z <= HIGH {
                return (self.rest, false);
            }
            // Sliding doors in an opening are a part of that wall.
            if let Some((_, wall)) = (self.hangs_on)(frame.at).filter(|(far, _)| *far <= 0.) {
                return (wall, true);
            }
            let piece = high(model);
            self.standing.push((frame, size, piece));
            return (piece, true);
        }
        // A beam is a part of the ceiling, also where there is a wall below it.
        if self.ceiling_at(frame.at).is_some_and(|ceiling| frame.at.z + size.z > ceiling) {
            return (model.piece(self.floor, PieceKind::Hanging, frame.at.truncate()), true);
        }
        let touches = |(other, size, _): &&(Frame, Vec3, u16)| {
            let at = other.turn.inverse() * (frame.at - other.at);
            let far = (at.truncate().abs() - size.truncate() / 2.).max_element();
            far < 0.1 && at.z < size.z - 0.05
        };
        if let Some((.., piece)) = self.standing.iter().find(touches) {
            (*piece, true)
        } else if let Some((_, wall)) = (self.hangs_on)(frame.at) {
            (wall, true)
        } else if thing.at.z > 1.6 {
            (high(model), true)
        } else {
            (self.rest, false)
        }
    }

    pub fn thing(&mut self, model: &mut Model, thing: &Thing) {
        let frame = Frame::new(thing.at + Vec3::Z * self.level, thing.turned);
        let hangs = hangs(thing);
        match &thing.shape {
            Shape::Box { size, paint, round } => {
                let (piece, cut) = self.piece(model, thing, frame, *size);
                if *round > 0. {
                    fixtures::rounded(model, frame, *size, *round, Look::new(paint, piece));
                    return;
                }
                block(model, frame, *size, Look::new(paint, piece), cut);
            }
            Shape::Turned { outline, paint, part, oval } => {
                let widest = outline.iter().copied().fold(Vec2::ZERO, Vec2::max);
                let size = Vec3::new(widest.x * 2., widest.x * 2., widest.y);
                let (piece, _) = self.piece(model, thing, frame, size);
                turned_part(model, frame, outline, (part.unwrap_or([0., 360.]), *oval), Look::new(paint, piece));
            }
            Shape::Rod { along, thick, paint, bend } => {
                let (piece, _) = self.piece(model, thing, frame, Vec3::ZERO);
                let point = |at: &Vec3| frame.point(at.x, at.y, at.z);
                if *bend > 0. {
                    let along = along.iter().map(point).collect::<Vec<_>>();
                    fixtures::tube(model, &along, *bend, thick / 2., Look::new(paint, piece));
                    return;
                }
                for two in along.windows(2) {
                    rod(model, point(&two[0]), point(&two[1]), thick / 2., Look::new(paint, piece));
                }
            }
            Shape::Stairs { from, to, wide, steps, paint, open } => {
                let look = Look::new(paint, self.rest);
                stairs(model, [*from, *to].map(|at| frame.point(at.x, at.y, at.z)), *wide, *steps, *open, look);
            }
            Shape::Railing { along, high, bars, paint, rail, until } => {
                let along = along.iter().map(|at| frame.point(at.x, at.y, at.z)).collect::<Vec<_>>();
                let until = until.map(|until| frame.at.z + until);
                let look = Look::new(paint, self.rest);
                // Where a railing ends at a column, that holds it instead of a post.
                let held = |at: Vec3| {
                    self.standing.iter().any(|(column, size, _)| {
                        let inside = column.turn.inverse() * (at - column.at);
                        inside.x.abs() < size.x / 2. + 0.03
                            && inside.y.abs() < size.y / 2. + 0.03
                            && size.z > high + 0.3
                    })
                };
                for post in posts(thing, self.level).into_iter().filter(|post| !held(post.foot)) {
                    // There is only one where several railings meet, and it is as high as the highest of them.
                    // It is as wide as it takes for all of them to end in it.
                    let all = model.posts.iter_mut().filter(|other| other.meets(&post)).collect::<Vec<_>>();
                    let back = frame.turn.inverse();
                    let places = all.iter().map(|other| (back * (other.foot - frame.at)).truncate());
                    let (from, to) = places.fold((Vec2::MAX, Vec2::MIN), |(from, to), at| (from.min(at), to.max(at)));
                    let drawn = all.iter().any(|other| other.drawn);
                    let low = all.iter().map(|other| other.foot.z).fold(post.foot.z, f32::min);
                    let top = all.iter().map(|other| other.top).fold(post.top, f32::max);
                    all.into_iter().for_each(|other| other.drawn = true);
                    if !drawn {
                        let (middle, size) = ((from + to) / 2., to - from + POST);
                        let frame = frame.moved(middle.x, middle.y, low - frame.at.z);
                        block(model, frame, size.extend(top - low), look, false);
                    }
                }
                let rail = rail.as_deref().map_or(look, |rail| Look { paint: rail, ..look });
                railing(model, &along, *high, until, *bars, [look, rail]);
            }
            Shape::Cupboards { size, columns, paint, top, base, handles, grooves } => {
                // Its back is at its place, so its middle is in front of that.
                let middle = frame.moved(0., -size.y / 2., 0.);
                let (piece, cut) = self.piece(model, thing, if hangs { frame } else { middle }, *size);
                let paints = [top.as_deref(), handles.as_deref()];
                cupboards(model, frame, *size, (columns, *grooves), *base, Look::new(paint, piece), paints, cut);
            }
            Shape::Toilet { paint } => fixtures::toilet(model, frame, Look::new(paint, self.rest)),
            Shape::Basin { size, round, rim, paint, drain } => {
                let found =
                    model.sunk.iter().position(|sunk| (sunk.top - frame.at.z).abs() < 1e-3 && sunk.far(frame.at) <= 0.);
                let into = found.and_then(|index| model.sunk[index].into.clone());
                let piece =
                    into.as_ref().map_or_else(|| self.piece(model, thing, frame, *size).0, |(_, piece, _)| *piece);
                let outline = fixtures::Outline::new(size.truncate() / 2., *round);
                let edge = into.as_ref().map(|(paint, _, thick)| (Look::new(paint, piece), *thick));
                let look = Look::new(paint, piece);
                fixtures::basin(model, frame, &outline, size.z, *rim, [look, Look::new(drain, piece)], edge);
            }
            Shape::Tap { high, reach, square, paint } => {
                // It belongs to the sink next to it.
                let close = |sunk: &&Sunk| {
                    sunk.into.is_some() && (sunk.top - frame.at.z).abs() < 0.1 && sunk.far(frame.at) < 0.2
                };
                let known =
                    model.sunk.iter().find(close).and_then(|sunk| sunk.into.as_ref()).map(|(_, piece, _)| *piece);
                let look = Look::new(paint, known.unwrap_or(self.rest));
                fixtures::tap(model, frame, *high, *reach, *square, look);
            }
            Shape::Shower { high, square, hand, paint } => {
                let piece = (self.hangs_on)(frame.at).map_or(self.rest, |(_, wall)| wall);
                fixtures::shower(model, frame, *high, *square, *hand, Look::new(paint, piece));
            }
            Shape::Oven { size, paint, trim } => {
                let (piece, _) = self.piece(model, thing, frame, Vec3::new(size.x, 0.02, size.y));
                fixtures::oven(model, frame, *size, [paint, trim].map(|paint| Look::new(paint, piece)));
            }
            Shape::Drain { size, paint, gap, smooth } => {
                let looks = [paint, gap].map(|paint| Look::new(paint, self.rest));
                fixtures::drain(model, frame, *size, *smooth, looks);
            }
            Shape::Hob { size, paint, trim, extractor } => {
                let (piece, _) = self.piece(model, thing, frame, size.extend(0.01));
                fixtures::hob(model, frame, *size, *extractor, [paint, trim].map(|paint| Look::new(paint, piece)));
            }
            Shape::Washer { size, paint, glass, trim } => {
                let looks = [paint, glass, trim].map(|paint| Look::new(paint, self.rest));
                fixtures::washer(model, frame, *size, looks);
            }
            Shape::Pane { size, paint } => {
                let high = if hangs { size.y } else { 0. };
                let (piece, _) = self.piece(model, thing, frame, Vec3::new(size.x, 0., high));
                let (x, z) = (size.x / 2., size.y);
                let face = |y: f32| {
                    [frame.point(-x, y, 0.), frame.point(x, y, 0.), frame.point(x, y, z), frame.point(-x, y, z)]
                };
                if hangs {
                    block(model, frame, Vec3::new(size.x, 0.02, z), Look::new(paint, piece), true);
                } else {
                    model.quad(face(0.), Look::new(paint, piece).kind(FaceKind::Clear));
                }
            }
            Shape::Disc { radius, paint } => {
                let (piece, _) = self.piece(model, thing, frame, Vec3::ZERO);
                let outline = [Vec2::new(*radius, 0.), Vec2::new(*radius, 0.03)];
                turned(model, frame.forward(), &outline, Look::new(paint, piece));
                let around = (0..72).map(|step| f64::from(step) / 72. * std::f64::consts::TAU);
                let edge = around.map(|angle| [angle.cos() * f64::from(*radius), angle.sin() * f64::from(*radius)]);
                let (right, up) = (frame.turn * Vec3::X, frame.turn * Vec3::Z);
                let sheet = Sheet { at: frame.point(0., -0.03, 0.), right, up, under: false };
                model.flat(&Area::of(edge.collect()), sheet, Look::new(paint, piece));
            }
        }
    }

    pub fn lamp(&self, model: &mut Model, lamp: &Lamp) {
        let id = model.lights.len() as u8;
        let size = if lamp.size > 0. { lamp.size } else { 0.3 };
        let lift = Vec3::Z * self.level;
        let (mut bulbs, mut buttons) = (Vec::new(), Vec::new());
        for at in &lamp.at {
            let mut at = *at + lift;
            let plane = (self.ceiling)(at.truncate());
            let on_ceiling = matches!(lamp.kind, LampKind::Ceiling | LampKind::Spot | LampKind::Bar);
            // What is clearly below the ceiling hangs on something else, such as a beam.
            let beside = |ceiling: &f32| on_ceiling && at.z > ceiling - 0.05;
            let snaps = self.ceiling_at(at).filter(beside);
            if let Some(ceiling) = snaps {
                at.z = ceiling - 0.001;
            }
            let on_wall = matches!(lamp.kind, LampKind::Wall | LampKind::Lantern | LampKind::Ring | LampKind::Strip);
            let piece = if on_wall { (self.hangs_on)(at).map_or(self.rest, |(_, wall)| wall) } else { self.rest };
            let look = Look::new(&lamp.paint, piece);
            let shines = Look { shines: Some(id), ..Look::new("bulb", piece) };
            // A lamp that shines all over has its own colour and pattern.
            let glows = if lamp.paint.is_empty() { shines } else { Look { shines: Some(id), ..look } };
            let radius = size / 2.;
            let lathe = |points: &[(f32, f32)]| points.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>();
            let mut frame = Frame::new(at, lamp.turned);
            if let Some(plane) = plane.filter(|_| snaps.is_some()) {
                frame.turn = Quat::from_rotation_arc(Vec3::Z, Vec3::new(-plane.x, -plane.y, 1.).normalize());
            }
            match lamp.kind {
                LampKind::Ceiling => {
                    let dome = (0..=8).map(|step| (step as f32 / 8. * TAU / 4.).sin_cos());
                    let dome = dome.map(|(sin, cos)| (radius * sin, -radius * 0.45 * cos)).collect::<Vec<_>>();
                    turned(model, frame, &lathe(&dome), glows);
                    // One sees it from above when the ceiling is gone.
                    turned(model, frame, &lathe(&[(radius, 0.), (0., 0.)]), glows);
                    bulbs.push(at - Vec3::Z * radius * 0.6);
                }
                LampKind::Spot => {
                    turned(model, frame, &lathe(&[(0., -0.004), (0.035, -0.004)]), shines);
                    // Without a side one doesn't see it from above, when the ceiling is gone.
                    // It is so close to the ceiling that its shadow would only be a spot.
                    let look = Look { blocks: false, ..look };
                    turned(model, frame, &lathe(&[(0.035, -0.006), (0.048, -0.006)]), look);
                    bulbs.push(frame.point(0., 0., -0.01));
                }
                LampKind::Bar => {
                    // It looks down, and a little away from the middle of the bar.
                    let middle = lamp.at.iter().sum::<Vec3>() / lamp.at.len() as f32 + lift;
                    let aside = (at - middle).truncate().normalize_or_zero() * 0.45;
                    let joint = frame.point(0., 0., -0.05);
                    rod(model, frame.at, joint, 0.008, look);
                    let head = Frame::along(joint, joint + aside.extend(-1.));
                    let shape =
                        [(0., -0.012), (0.022, -0.01), (0.034, 0.01), (0.034, 0.062), (0.03, 0.062), (0.03, 0.05)];
                    turned(model, head, &lathe(&shape), look);
                    turned(model, head, &lathe(&[(0.03, 0.054), (0., 0.054)]), shines);
                    bulbs.push(head.point(0., 0., 0.07));
                }
                LampKind::Shade => {
                    // A dome that is open below, and white inside.
                    let point = |step: i32, radius: f32| {
                        let (sin, cos) = (step as f32 / 12. * TAU / 4.).sin_cos();
                        (radius * cos.max(0.), size * 0.95 * sin)
                    };
                    let outside = (0..=12).map(|step| point(step, radius)).collect::<Vec<_>>();
                    let inside = (0..=12).rev().map(|step| point(step, radius - 0.008)).map(|(x, z)| (x, z - 0.004));
                    turned(model, frame, &lathe(&outside), look);
                    turned(model, frame, &lathe(&inside.collect::<Vec<_>>()), look);
                    let bulb = frame.moved(0., 0., size * 0.34);
                    ball(model, bulb, radius * 0.22, 1., shines);
                    bulbs.push(bulb.at);
                    self.cord(model, at + Vec3::Z * size * 0.95, piece);
                }
                LampKind::Ball => {
                    let high = lamp.high.unwrap_or(1.);
                    ball(model, frame, radius, high, glows);
                    bulbs.push(at);
                    self.cord(model, at + Vec3::Z * (radius * high), piece);
                }
                LampKind::Wall => {
                    block(model, frame, Vec3::new(size * 0.4, size * 0.4, size), look, false);
                    for (z, side) in [(size + 0.002, 1.), (-0.002, -1.)] {
                        let half = size * 0.17;
                        let corner = |x: f32, y: f32| frame.point(x * half * side, y * half, z);
                        model.quad([corner(-1., -1.), corner(1., -1.), corner(1., 1.), corner(-1., 1.)], shines);
                        bulbs.push(at + Vec3::Z * (z + side * 0.05));
                    }
                }
                LampKind::Lantern => {
                    // A box of bars around a lit bulb: as deep as it is wide, with a plate at the wall, above and below.
                    let (half, high, bar) = (size * 0.25, size, 0.007);
                    let mut part = |x: f32, y: f32, z: f32, wide: Vec3| {
                        block(model, frame.moved(x, y, z), wide, look, false);
                    };
                    for z in [0., high - 0.02] {
                        part(0., 0., z, Vec3::new(half * 2., half * 2., 0.02));
                    }
                    part(0., half, 0., Vec3::new(half * 2., 0.008, high));
                    for (x, y) in [(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)] {
                        let out = half - bar / 2.;
                        part(x * out, y * out, 0., Vec3::new(bar, bar, high));
                    }
                    rod(model, frame.point(0., 0., 0.02), frame.point(0., 0., high * 0.36), 0.012, look);
                    let bulb = frame.moved(0., 0., high * 0.48);
                    ball(model, bulb, size * 0.075, 1.5, shines);
                    bulbs.push(bulb.at);
                }
                LampKind::Standing => {
                    let (low, high) = (1.3, 1.3 + size * 0.7);
                    turned(
                        model,
                        frame,
                        &lathe(&[
                            (0., 0.),
                            (0.14, 0.),
                            (0.14, 0.02),
                            (0.012, 0.03),
                            (0.012, low + 0.12),
                            (0., low + 0.12),
                        ]),
                        look,
                    );
                    turned(model, frame, &lathe(&[(radius, low), (radius, high)]), look);
                    turned(
                        model,
                        frame,
                        &lathe(&[(radius - 0.008, high), (radius - 0.008, low)]),
                        Look { paint: "white", ..look },
                    );
                    ball(model, frame.moved(0., 0., low + 0.18), 0.05, 1., shines);
                    bulbs.push(frame.point(0., 0., low + 0.18));
                }
                LampKind::Ring => {
                    let ring = [(radius, 0.), (radius, 0.024), (radius - 0.016, 0.024), (radius - 0.016, 0.)];
                    turned(model, frame.forward(), &lathe(&ring), shines);
                    let around = (0..24).map(|step| (step as f32 / 24. * TAU).sin_cos());
                    bulbs.extend(around.map(|(sin, cos)| frame.point(radius * cos, -0.04, radius * sin)));
                    if lamp.buttons {
                        let places = [-0.045, 0., 0.045].map(|right| frame.moved(right, -0.0245, -radius * 0.7));
                        for (index, place) in places.into_iter().enumerate() {
                            symbol(model, place, index, shines);
                            buttons.push(place.at);
                        }
                    }
                }
                LampKind::Strip => {
                    block(model, frame.moved(0., -0.03, 0.), Vec3::new(size, 0.06, 0.012), look, false);
                    block(model, frame.moved(0., -0.045, -0.02), Vec3::new(size, 0.028, 0.02), shines, false);
                    bulbs.extend((0..5).map(|step| frame.point(size * (step as f32 / 4. - 0.5) * 0.9, -0.045, -0.035)));
                }
            }
        }
        if let (LampKind::Bar, [first, .., last]) = (lamp.kind, lamp.at.as_slice()) {
            let ends =
                [*first, *last].map(|at| at.truncate().extend(self.ceiling_at(at + lift).unwrap_or(at.z + lift.z)));
            let more = (ends[1] - ends[0]).normalize_or(Vec3::X) * 0.045;
            let down = Vec3::Z * 0.011;
            bar(model, ends[0] - more - down, ends[1] + more - down, 0.07, 0.022, Look::new(&lamp.paint, self.rest));
        }
        let radius = match lamp.kind {
            LampKind::Spot | LampKind::Bar => 0.03,
            LampKind::Shade => size * 0.11,
            LampKind::Ring | LampKind::Strip => 0.04,
            LampKind::Wall | LampKind::Lantern => 0.03,
            LampKind::Standing => 0.05,
            LampKind::Ceiling => size * 0.35,
            LampKind::Ball => size * 0.4,
        };
        model.lights.push(Light {
            floor: self.floor,
            name: lamp.name.clone(),
            bulbs,
            radius,
            strength: if lamp.strength > 0. { lamp.strength } else { 1. },
            down: matches!(lamp.kind, LampKind::Spot | LampKind::Bar),
            buttons,
        });
    }

    fn cord(&self, model: &mut Model, from: Vec3, piece: u16) {
        let long = self.ceiling_at(from).map(|ceiling| ceiling - from.z).filter(|long| *long > 0.02).unwrap_or(0.7);
        let look = Look::new("cord", piece);
        rod(model, from, from + Vec3::Z * long, 0.004, look);
        let cover = [Vec2::new(0.01, -0.035), Vec2::new(0.05, -0.03), Vec2::new(0.055, 0.)];
        turned(model, Frame::new(from + Vec3::Z * (long - 0.001), 0.), &cover, look);
    }
}

/// What is on the buttons of a lamp: a switch, the sun and a circle that is half full.
fn symbol(model: &mut Model, frame: Frame, index: usize, look: Look) {
    const LINE: f32 = 0.0022;
    let flat = frame.forward();
    let ring = |from: f32, to: f32| [Vec2::new(to, 0.), Vec2::new(from, 0.)];
    let line = |model: &mut Model, angle: f32, from: f32, to: f32| {
        let (sin, cos) = angle.sin_cos();
        let at = |far: f32, aside: f32| frame.point(sin * far + cos * aside, 0., cos * far - sin * aside);
        let half = LINE / 2.;
        model.quad([at(from, -half), at(from, half), at(to, half), at(to, -half)], look);
    };
    match index {
        0 => {
            turned_part(model, flat, &ring(0.011 - LINE, 0.011), ([125., 415.], 1.), look);
            line(model, 0., 0.003, 0.0125);
        }
        1 => {
            turned(model, flat, &ring(0., 0.0055), look);
            (0..8).for_each(|step| line(model, step as f32 / 8. * TAU, 0.008, 0.0125));
        }
        _ => {
            turned(model, flat, &ring(0.011 - LINE, 0.011), look);
            turned_part(model, flat, &ring(0., 0.011 - LINE * 0.5), ([-90., 90.], 1.), look);
        }
    }
}

fn ball(model: &mut Model, frame: Frame, radius: f32, high: f32, look: Look) {
    let steps = if radius > 0.1 { 24 } else { 12 };
    let outline = (0..=steps)
        .map(|step| (step as f32 / steps as f32 * TAU / 2.).sin_cos())
        .map(|(sin, cos)| Vec2::new(radius * sin, -radius * high * cos));
    turned(model, frame, &outline.collect::<Vec<_>>(), look);
}

fn stairs(model: &mut Model, [from, to]: [Vec3; 2], wide: f32, steps: u32, open: bool, look: Look) {
    // The last step is the floor they lead to.
    let steps = steps.max(2);
    let far = (to - from).truncate();
    let (length, rise) = (far.length() / (steps - 1) as f32, (to.z - from.z) / steps as f32);
    let direction = far.normalize_or(Vec2::X);
    let turned = direction.y.atan2(direction.x).to_degrees() - 90.;
    for step in 0..steps - 1 {
        // Open steps reach over the ones below them.
        let nose = if open { 0.03 } else { 0. };
        let at = from.truncate() + direction * (length * (step as f32 + 0.5) - nose / 2.);
        let top = from.z + rise * (step + 1) as f32;
        let thick = if open { 0.045 } else { rise };
        let deep = length + nose;
        // They end at the boards on both sides.
        let wide = if open { wide - 2. * SIDE } else { wide };
        block(model, Frame::new(at.extend(top - thick), turned), Vec3::new(wide, deep, thick), look, false);
    }
    if open {
        // The boards reach from one floor to the other, and a little above the front edges of the steps.
        let long = f64::from(far.length());
        let [low, high, first] = [from.z, to.z, from.z + rise].map(f64::from);
        let line = |along: f64, lift: f64| [along, first + (high - first) * along / long + lift];
        let board = Area::of(vec![line(0., -0.25), line(long, -0.25), line(long, 0.05), line(0., 0.05)]);
        let board = board.and(&Area::of(vec![[0., low], [long, low], [long, high], [0., high]]));
        let across = Vec3::new(direction.y, -direction.x, 0.);
        for side in [-1., 1.] {
            let at = from.with_z(0.) + across * (side * (wide - SIDE) / 2. + SIDE / 2.);
            slab(model, &board, Sheet { at, right: direction.extend(0.), up: Vec3::Z, under: false }, SIDE, look);
        }
    }
}

/// How thick the boards on both sides of open stairs are.
const SIDE: f32 = 0.05;

/// A board of any outline. The sheet is its front.
fn slab(model: &mut Model, area: &Area, sheet: Sheet, thick: f32, look: Look) {
    let back = -sheet.right.cross(sheet.up) * thick;
    model.flat(area, sheet, look);
    model.flat(area, Sheet { at: sheet.at + back, under: !sheet.under, ..sheet }, look);
    for line in area.lines() {
        let next = || line.iter().cycle().skip(1);
        let turns = line.iter().zip(next()).map(|(a, b)| a[0] * b[1] - a[1] * b[0]).sum::<f64>();
        for (from, to) in line.iter().zip(next()) {
            let [from, to] = if turns > 0. { [from, to] } else { [to, from] };
            let [from, to] = [from, to].map(|at| sheet.at + sheet.right * at[0] as f32 + sheet.up * at[1] as f32);
            model.quad([from, from + back, to + back, to], look);
        }
    }
}

const POST: f32 = 0.08;

/// Where the posts of a railing are: at its ends and corners, and between them if its bars don't stand by themselves.
pub(crate) fn posts(thing: &Thing, level: f32) -> Vec<Post> {
    let Shape::Railing { along, high, bars, until, rail, .. } = &thing.shape else { return Vec::new() };
    let frame = Frame::new(thing.at + Vec3::Z * level, thing.turned);
    let along = along.iter().map(|at| frame.point(at.x, at.y, at.z)).collect::<Vec<_>>();
    let parts = along.windows(2).flat_map(|two| {
        let (from, to) = (two[0], two[1]);
        let count = if *bars == Bars::Upright { 1 } else { (from.distance(to) / 1.2).ceil().max(1.) as usize };
        // On stairs they stand on the steps, which are below the line between both ends.
        let down = if (to.z - from.z).abs() > 0.1 { 0.1 } else { 0. };
        (0..=count).map(move |index| {
            let at = from.lerp(to, index as f32 / count as f32);
            // A little higher than the handrails that end at it, unless they lie on it.
            let above = if rail.is_some() { 0. } else { 0.045 };
            let top = until.map_or(at.z + high + above, |until| level + thing.at.z + until);
            Post { foot: at - Vec3::Z * down, top: top.max(at.z + 0.02), drawn: false }
        })
    });
    // Where stairs come close to the ceiling above them, their board meets the bar below the ceiling without a post.
    parts.filter(|post| until.is_none() || post.top - post.foot.z > 0.4).collect()
}

fn railing(model: &mut Model, along: &[Vec3], high: f32, until: Option<f32>, bars: Bars, [look, rail]: [Look; 2]) {
    for two in along.windows(2) {
        let (from, to) = (two[0], two[1]);
        let long = from.distance(to);
        if long < 0.01 {
            continue;
        }
        let share = |far: f32| from + (to - from) * (far / long);
        let direction = (to - from).truncate().normalize_or(Vec2::X);
        let turned = direction.y.atan2(direction.x).to_degrees();
        // How high it is at a point. Below a ceiling it has no handrail of its own, and may get lower and lower.
        let high_at = |at: Vec3| until.map_or(high, |until| (until - at.z).max(0.));
        // All bars end inside the posts.
        match until {
            Some(until) => {
                let level = |at: Vec3| at.truncate().extend(until - 0.02);
                bar(model, level(from), level(to), SIDE, 0.04, look);
            }
            None if rail.paint == look.paint => {
                bar(model, from + Vec3::Z * high, to + Vec3::Z * high, 0.06, 0.04, look)
            }
            None => {
                let (lift, beyond) = (Vec3::Z * (high + 0.014), (to - from) / long * 0.07);
                bar(model, from + lift - beyond, to + lift + beyond, 0.14, 0.028, rail);
            }
        }
        match bars {
            Bars::Upright => {
                // On stairs it is a little above the steps.
                let (low, plate) = if (to.z - from.z).abs() > 0.1 { (0.08, 0.04) } else { (0.01, 0.02) };
                bar(model, from + Vec3::Z * low, to + Vec3::Z * low, 0.04, plate, look);
                let count = (long / 0.115).round().max(1.);
                for index in 1..count as usize {
                    let at = share(long * index as f32 / count) + Vec3::Z * low;
                    let size = Vec3::new(0.026, 0.03, high_at(at) - if until.is_some() { 0.02 } else { low });
                    if size.z > 0.02 {
                        block(model, Frame::new(at, turned), size, look, false);
                    }
                }
            }
            Bars::Boards | Bars::Closed => {
                let (board, step) = if bars == Bars::Boards { (0.046, 0.076) } else { (0.12, 0.122) };
                let count = ((high - 0.04) / step) as usize;
                // They go past the post at a corner, up to the ones of the next side.
                let beyond = (to - from) / long * (POST / 2. + 0.02);
                let beside = direction.perp().extend(0.) * (POST / 2. + 0.01);
                for index in 0..count {
                    let lift = beside + Vec3::Z * (0.03 + step * (index as f32 + 0.5));
                    bar(model, from + lift - beyond, to + lift + beyond, 0.02, board, look);
                }
            }
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "all of them are only numbers of one kind of thing")]
fn cupboards(
    model: &mut Model,
    frame: Frame,
    size: Vec3,
    (columns, grooves): (&[Column], bool),
    base: f32,
    look: Look,
    [top, handles]: [Option<&str>; 2],
    cut: bool,
) {
    let frame = frame.moved(0., -size.y / 2., 0.);
    let plate = if top.is_some() { 0.03 } else { 0. };
    if base > 0. {
        block(
            model,
            frame.moved(0., 0.03, 0.),
            Vec3::new(size.x, size.y - 0.06, base),
            Look { paint: "base", ..look },
            false,
        );
    }
    let front = 0.018;
    let body = Vec3::new(size.x, size.y - front, size.z - base - plate);
    // The joints between the fronts show the body, so that is darker.
    block(model, frame.moved(0., front / 2., base), body, Look { paint: "joints", ..look }, cut);
    let all = columns.iter().map(Column::wide).sum::<f32>().max(1e-3);
    let mut left = -size.x / 2.;
    for column in columns {
        const GROOVE: f32 = 0.024;
        let wide = size.x * column.wide() / all;
        let rows = column.rows();
        // Drawers that are as high as each other share the groove above them.
        let groove = |row: usize| {
            let open = grooves && rows.get(row + 1).is_none_or(|above| rows[row] > above * 1.3);
            if open { GROOVE } else { 0. }
        };
        let spare = body.z - (0..rows.len()).map(groove).sum::<f32>();
        let mut low = base;
        for (row, share) in rows.iter().enumerate() {
            let high = spare * share / rows.iter().sum::<f32>();
            let at = frame.moved(left + wide / 2., -size.y / 2. + front / 2., low + 0.002);
            block(model, at, Vec3::new(wide - 0.005, front, high - 0.006), look, cut);
            if let Some(paint) = handles {
                let at = at.moved(0., -front / 2. - 0.01, high - 0.024);
                block(model, at, Vec3::new((wide * 0.36).min(0.5), 0.02, 0.014), Look { paint, ..look }, cut);
            }
            low += high + groove(row);
        }
        left += wide;
    }
    for side in [-1., 1.] {
        let at = frame.moved(side * (size.x / 2. + 0.0005), 0., base);
        block(model, at, Vec3::new(0.002, size.y, body.z), look, cut);
    }
    if let Some(top) = top {
        let at = frame.moved(0., -0.01, size.z - plate);
        block(model, at, Vec3::new(size.x, size.y + 0.02, plate), Look { paint: top, ..look }, cut);
    } else {
        block(model, frame.moved(0., 0., size.z), Vec3::new(size.x + 0.004, size.y + 0.002, 0.003), look, cut);
    }
}
