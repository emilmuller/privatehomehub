//! Doors, windows and what else stays where it is.

use std::f32::consts::TAU;

use glam::{Quat, Vec2, Vec3};

use crate::{
    home::{Bars, Lamp, LampKind, Opening, OpeningKind, Shape, Thing},
    model::{FaceKind, Light, Look, Model, PieceKind},
};

/// From this height on, something hides the room behind it.
const HIGH: f32 = 1.3;

/// Where something is, and what is right, behind and above for it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    at: Vec3,
    turn: Quat,
}

impl Frame {
    fn new(at: Vec3, turned: f32) -> Self {
        Self { at, turn: Quat::from_rotation_z(turned.to_radians()) }
    }

    /// Something long, from one point to another.
    fn along(from: Vec3, to: Vec3) -> Self {
        let up = (to - from).normalize_or(Vec3::Z);
        let turn = if up.z.abs() > 0.99 {
            Quat::from_rotation_arc(Vec3::Z, up)
        } else {
            let right = up.cross(Vec3::Z).normalize();
            Quat::from_mat3(&glam::Mat3::from_cols(right, up.cross(right), up))
        };
        Self { at: from, turn }
    }

    fn point(&self, x: f32, y: f32, z: f32) -> Vec3 {
        self.at + self.turn * Vec3::new(x, y, z)
    }

    fn moved(&self, x: f32, y: f32, z: f32) -> Self {
        Self { at: self.point(x, y, z), ..*self }
    }
}

/// A box around the middle of its lower side. When it can be cut, its upper side moves down with the cut.
fn block(model: &mut Model, frame: Frame, size: Vec3, look: Look, cut: bool) {
    let (x, y, z) = (size.x / 2., size.y / 2., size.z);
    let corner = |sx: f32, sy: f32, z: f32| frame.point(sx * x, sy * y, z);
    let round = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)];
    for index in 0..4 {
        let (a, b) = (round[index], round[(index + 1) % 4]);
        model.quad([corner(a.0, a.1, 0.), corner(b.0, b.1, 0.), corner(b.0, b.1, z), corner(a.0, a.1, z)], look);
    }
    let top = if cut { look.kind(FaceKind::Cap) } else { look };
    model.quad(round.map(|(x, y)| corner(x, y, z)), top);
    let [a, b, c, d] = round.map(|(x, y)| corner(x, y, 0.));
    model.quad([d, c, b, a], look);
}

/// Something round: radius and height of its outline, from the bottom to the top.
fn turned(model: &mut Model, frame: Frame, outline: &[Vec2], look: Look) {
    let widest = outline.iter().map(|point| point.x).fold(0., f32::max);
    let steps = ((widest * 90.).sqrt() * 9.).clamp(8., 72.) as usize;
    let mut far = vec![0.];
    for two in outline.windows(2) {
        far.push(far[far.len() - 1] + two[0].distance(two[1]));
    }
    let around = TAU * widest;
    let face = model.face(look, Vec2::new(around, far[far.len() - 1]));
    for (index, two) in outline.windows(2).enumerate() {
        let edge = two[1] - two[0];
        if edge.length() < 1e-5 {
            continue;
        }
        let slope = Vec2::new(edge.y, -edge.x).normalize();
        // Soft where the outline bends a little, sharp at its edges.
        let soft = |other: Option<&[Vec2]>| {
            let other = other.map(|two| two[1] - two[0]).filter(|other| other.length() > 1e-5);
            let other = other.map(|edge| Vec2::new(edge.y, -edge.x).normalize());
            other.filter(|other| other.dot(slope) > 0.75).map_or(slope, |other| (other + slope).normalize())
        };
        let normals = [
            soft(index.checked_sub(1).and_then(|before| outline.get(before..=index))),
            soft(outline.get(index + 1..index + 3)),
        ];
        let ring = |model: &mut Model, end: usize, step: usize| {
            let angle = TAU * step as f32 / steps as f32;
            let (sin, cos) = angle.sin_cos();
            let at = frame.point(two[end].x * cos, two[end].x * sin, two[end].y);
            let normal = frame.turn * Vec3::new(normals[end].x * cos, normals[end].x * sin, normals[end].y);
            model.corner(at, normal, Vec2::new(around * step as f32 / steps as f32, far[index + end]), face)
        };
        for step in 0..steps {
            let [a, b, c, d] =
                [(0, step), (0, step + 1), (1, step + 1), (1, step)].map(|(end, step)| ring(model, end, step));
            if two[0].x > 1e-5 {
                model.triangles.push([a, b, c]);
            }
            if two[1].x > 1e-5 {
                model.triangles.push([a, c, d]);
            }
        }
    }
}

fn rod(model: &mut Model, from: Vec3, to: Vec3, radius: f32, look: Look) {
    let long = from.distance(to);
    let outline = [Vec2::ZERO, Vec2::new(radius, 0.), Vec2::new(radius, long), Vec2::new(0., long)];
    turned(model, Frame::along(from, to), &outline, look);
}

/// A bar with corners between two points.
fn bar(model: &mut Model, from: Vec3, to: Vec3, wide: f32, high: f32, look: Look) {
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
    if outer {
        bar(model, 0., wide - 2. * thick, low, thick);
    }
    let inside = [low + if outer { thick } else { 0.005 }, high - thick];
    if let Some(leaf) = &opening.leaf {
        let look = Look::new(leaf, piece);
        let size = Vec3::new(wide - 2. * thick, 0.04, inside[1] - inside[0] - 0.005);
        let frame = match opening.open {
            Some(end) => {
                let hinges = [-1., 1.].map(|side| at(side * size.x / 2., inside[0]).at);
                // It hangs on the side that is as far from its end as it is wide.
                let off = |hinge: &Vec3| (hinge.truncate().distance(end) - size.x).abs();
                let hinge = if off(&hinges[0]) < off(&hinges[1]) { hinges[0] } else { hinges[1] };
                let far = (end - hinge.truncate()).normalize_or(Vec2::X);
                Frame::new(hinge, far.y.atan2(far.x).to_degrees()).moved(size.x / 2., 0., 0.)
            }
            None => at(0., inside[0]),
        };
        block(model, frame, size, look, opening.kind != OpeningKind::Gate);
        if opening.kind == OpeningKind::Door {
            let handle = Look::new("handle", piece);
            for side in [-1., 1.] {
                let high = (1.02 - (inside[0] - low)).min(size.z * 0.55);
                let from = frame.moved(size.x / 2. - 0.06, side * 0.06, high);
                rod(model, from.at, from.point(-0.11, 0., 0.), 0.009, handle);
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
        let edge = 0.03;
        // Each pane has a narrow frame of its own, a little further out.
        for side in [0., 1.] {
            let right = from + edge / 2. + side * (pane - edge);
            block(
                model,
                at(right, inside[0]).moved(0., 0.012, 0.),
                Vec3::new(edge, 0.06, inside[1] - inside[0]),
                look,
                true,
            );
            let z = inside[0] + side * (inside[1] - inside[0] - edge);
            block(model, at(from + pane / 2., z).moved(0., 0.012, 0.), Vec3::new(pane, 0.06, edge), look, true);
        }
        let corner = |right: f32, z: f32| at(from + right, z).at;
        let glass = [corner(0., inside[0]), corner(pane, inside[0]), corner(pane, inside[1]), corner(0., inside[1])];
        model.quad(glass, Look::new("glass", piece).kind(FaceKind::Clear));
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
pub(crate) fn hangs(thing: &Thing) -> bool {
    thing.at.z > 0.25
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
            Shape::Box { size, paint } => {
                let (piece, cut) = self.piece(model, thing, frame, *size);
                block(model, frame, *size, Look::new(paint, piece), cut);
            }
            Shape::Turned { outline, paint } => {
                let widest = outline.iter().copied().fold(Vec2::ZERO, Vec2::max);
                let size = Vec3::new(widest.x * 2., widest.x * 2., widest.y);
                let (piece, _) = self.piece(model, thing, frame, size);
                turned(model, frame, outline, Look::new(paint, piece));
            }
            Shape::Rod { along, thick, paint } => {
                let (piece, _) = self.piece(model, thing, frame, Vec3::ZERO);
                let point = |at: &Vec3| frame.point(at.x, at.y, at.z);
                for two in along.windows(2) {
                    rod(model, point(&two[0]), point(&two[1]), thick / 2., Look::new(paint, piece));
                }
            }
            Shape::Stairs { from, to, wide, steps, paint, open } => {
                let look = Look::new(paint, self.rest);
                stairs(model, [*from, *to].map(|at| frame.point(at.x, at.y, at.z)), *wide, *steps, *open, look);
            }
            Shape::Railing { along, high, bars, paint, until } => {
                let along = along.iter().map(|at| frame.point(at.x, at.y, at.z)).collect::<Vec<_>>();
                let until = until.map(|until| frame.at.z + until);
                railing(model, &along, *high, until, *bars, Look::new(paint, self.rest));
            }
            Shape::Cupboards { size, columns, paint, top, base } => {
                // Its back is at its place, so its middle is in front of that.
                let middle = frame.moved(0., -size.y / 2., 0.);
                let (piece, cut) = self.piece(model, thing, if hangs { frame } else { middle }, *size);
                cupboards(model, frame, *size, columns, *base, Look::new(paint, piece), top.as_deref(), cut);
            }
            Shape::Toilet { paint } => toilet(model, frame, Look::new(paint, self.rest)),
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
                let frame = Frame { at: frame.at, turn: frame.turn * Quat::from_rotation_x(TAU / 4.) };
                let outline = [Vec2::ZERO, Vec2::new(*radius, 0.), Vec2::new(*radius, 0.03), Vec2::new(0., 0.03)];
                turned(model, frame, &outline, Look::new(paint, piece));
            }
        }
    }

    pub fn lamp(&self, model: &mut Model, lamp: &Lamp) {
        let id = model.lights.len() as u8;
        let size = if lamp.size > 0. { lamp.size } else { 0.3 };
        let lift = Vec3::Z * self.level;
        let mut bulbs = Vec::new();
        for at in &lamp.at {
            let mut at = *at + lift;
            let plane = (self.ceiling)(at.truncate());
            let on_ceiling = matches!(lamp.kind, LampKind::Ceiling | LampKind::Spot);
            if let Some(ceiling) = self.ceiling_at(at).filter(|_| on_ceiling) {
                at.z = ceiling - 0.001;
            }
            let on_wall = matches!(lamp.kind, LampKind::Wall | LampKind::Ring);
            let piece = if on_wall { (self.hangs_on)(at).map_or(self.rest, |(_, wall)| wall) } else { self.rest };
            let look = Look::new(&lamp.paint, piece);
            let shines = Look { shines: Some(id), ..Look::new("bulb", piece) };
            let radius = size / 2.;
            let lathe = |points: &[(f32, f32)]| points.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>();
            let mut frame = Frame::new(at, 0.);
            if let Some(plane) = plane.filter(|_| on_ceiling) {
                frame.turn = Quat::from_rotation_arc(Vec3::Z, Vec3::new(-plane.x, -plane.y, 1.).normalize());
            }
            match lamp.kind {
                LampKind::Ceiling => {
                    let dome = (0..=8).map(|step| (step as f32 / 8. * TAU / 4.).sin_cos());
                    let dome = dome.map(|(sin, cos)| (radius * sin, -radius * 0.45 * cos)).collect::<Vec<_>>();
                    turned(model, frame, &lathe(&dome), shines);
                    turned(model, frame, &lathe(&[(radius, 0.), (0., 0.)]), look);
                    bulbs.push(at - Vec3::Z * radius * 0.6);
                }
                LampKind::Spot => {
                    turned(model, frame, &lathe(&[(0., -0.004), (0.035, -0.004)]), shines);
                    // Without a side one doesn't see it from above, when the ceiling is gone.
                    turned(model, frame, &lathe(&[(0.035, -0.006), (0.048, -0.006)]), look);
                    bulbs.push(frame.point(0., 0., -0.01));
                }
                LampKind::Shade => {
                    // A dome that is open below, and white inside.
                    let point = |step: i32, radius: f32| {
                        let (sin, cos) = (step as f32 / 12. * TAU / 4.).sin_cos();
                        (radius * cos.max(0.).powf(0.7), size * 0.95 * sin)
                    };
                    let outside = (0..=12).map(|step| point(step, radius)).collect::<Vec<_>>();
                    let inside = (0..=12).rev().map(|step| point(step, radius - 0.008)).map(|(x, z)| (x, z - 0.004));
                    turned(model, frame, &lathe(&outside), look);
                    turned(model, frame, &lathe(&inside.collect::<Vec<_>>()), look);
                    let bulb = frame.moved(0., 0., size * 0.34);
                    ball(model, bulb, radius * 0.22, shines);
                    bulbs.push(bulb.at);
                    self.cord(model, at + Vec3::Z * size * 0.95, piece);
                }
                LampKind::Ball => {
                    ball(model, frame, radius, shines);
                    bulbs.push(at);
                    self.cord(model, at + Vec3::Z * radius, piece);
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
                    ball(model, frame.moved(0., 0., low + 0.18), 0.05, shines);
                    bulbs.push(frame.point(0., 0., low + 0.18));
                }
                LampKind::Ring => {
                    ball(model, frame, 0.02, shines);
                    bulbs.push(at);
                }
            }
        }
        let radius = match lamp.kind {
            LampKind::Spot => 0.03,
            LampKind::Shade => size * 0.11,
            LampKind::Ring => 0.2,
            LampKind::Wall => 0.03,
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
            down: lamp.kind == LampKind::Spot,
        });
    }

    fn cord(&self, model: &mut Model, from: Vec3, piece: u16) {
        let long = self.ceiling_at(from).map(|ceiling| ceiling - from.z).filter(|long| *long > 0.02).unwrap_or(0.7);
        let look = Look::new("cord", piece);
        rod(model, from, from + Vec3::Z * long, 0.004, look);
    }
}

fn ball(model: &mut Model, frame: Frame, radius: f32, look: Look) {
    let steps = if radius > 0.1 { 24 } else { 12 };
    let outline = (0..=steps)
        .map(|step| (step as f32 / steps as f32 * TAU / 2.).sin_cos())
        .map(|(sin, cos)| Vec2::new(radius * sin, -radius * cos));
    turned(model, frame, &outline.collect::<Vec<_>>(), look);
}

fn stairs(model: &mut Model, [from, to]: [Vec3; 2], wide: f32, steps: u32, open: bool, look: Look) {
    let steps = steps.max(1);
    let far = (to - from).truncate();
    let (length, rise) = (far.length() / steps as f32, (to.z - from.z) / steps as f32);
    let direction = far.normalize_or(Vec2::X);
    let turned = direction.y.atan2(direction.x).to_degrees() - 90.;
    for step in 0..steps {
        let at = from.truncate() + direction * length * (step as f32 + 0.5);
        let top = from.z + rise * (step + 1) as f32;
        let thick = if open { 0.045 } else { rise };
        let deep = length + if open { 0.03 } else { 0. };
        block(model, Frame::new(at.extend(top - thick), turned), Vec3::new(wide, deep, thick), look, false);
    }
    if open {
        let across = Vec3::new(-direction.y, direction.x, 0.) * (wide / 2. - 0.03);
        for side in [-1., 1.] {
            let down = Vec3::Z * 0.1;
            bar(model, from + across * side - down * 0.4, to + across * side - down * 1.6, 0.05, 0.2, look);
        }
    }
}

fn railing(model: &mut Model, along: &[Vec3], high: f32, until: Option<f32>, bars: Bars, look: Look) {
    for two in along.windows(2) {
        let (from, to) = (two[0], two[1]);
        let long = from.distance(to);
        if long < 0.01 {
            continue;
        }
        let up = Vec3::Z * high;
        let share = |far: f32| from + (to - from) * (far / long);
        let direction = (to - from).truncate().normalize_or(Vec2::X);
        let turned = direction.y.atan2(direction.x).to_degrees();
        let posts = match bars {
            Bars::Upright => vec![0., long],
            _ => {
                let count = (long / 1.2).ceil();
                (0..=count as usize).map(|index| long * index as f32 / count).collect()
            }
        };
        // How high it is at a point. Below a ceiling it has no handrail of its own, and may get lower and lower.
        let high_at = |at: Vec3| until.map_or(high, |until| (until - at.z).max(0.));
        for far in posts {
            let at = share(far);
            block(model, Frame::new(at, turned), Vec3::new(0.06, 0.06, high_at(at).max(0.02)), look, false);
        }
        match until {
            Some(until) => {
                let level = |at: Vec3| at.truncate().extend(until - 0.02);
                bar(model, level(from), level(to), 0.06, 0.04, look);
            }
            None => bar(model, from + up, to + up, 0.08, 0.04, look),
        }
        match bars {
            Bars::Upright => {
                bar(model, from + Vec3::Z * 0.08, to + Vec3::Z * 0.08, 0.04, 0.04, look);
                let count = (long / 0.115).round().max(1.);
                for index in 1..count as usize {
                    let at = share(long * index as f32 / count) + Vec3::Z * 0.08;
                    let size = Vec3::new(0.022, 0.03, high_at(at) - if until.is_some() { 0.02 } else { 0.1 });
                    if size.z > 0.02 {
                        block(model, Frame::new(at, turned), size, look, false);
                    }
                }
            }
            Bars::Boards | Bars::Closed => {
                let (board, step) = if bars == Bars::Boards { (0.045, 0.068) } else { (0.12, 0.122) };
                let count = ((high - 0.08) / step) as usize;
                for index in 0..count {
                    let lift = Vec3::Z * (0.05 + step * (index as f32 + 0.5));
                    bar(model, from + lift, to + lift, 0.02, board, look);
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
    columns: &[u32],
    base: f32,
    look: Look,
    top: Option<&str>,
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
    let wide = size.x / columns.len().max(1) as f32;
    for (index, rows) in columns.iter().enumerate() {
        let high = body.z / (*rows).max(1) as f32;
        for row in 0..*rows {
            let x = -size.x / 2. + wide * (index as f32 + 0.5);
            let at = frame.moved(x, -size.y / 2. + front / 2., base + high * row as f32 + 0.002);
            block(model, at, Vec3::new(wide - 0.005, front, high - 0.006), look, cut);
        }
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

/// It hangs on the wall behind it.
fn toilet(model: &mut Model, frame: Frame, look: Look) {
    let bowl = frame.moved(0., -0.33, 0.13);
    let outline = [
        (0., 0.),
        (0.09, 0.),
        (0.13, 0.1),
        (0.17, 0.24),
        (0.18, 0.27),
        (0.19, 0.28),
        (0.19, 0.31),
        (0.17, 0.32),
        (0., 0.32),
    ];
    let outline = outline.map(|(x, y)| Vec2::new(x, y));
    turned(model, bowl, &outline, look);
    block(model, frame.moved(0., -0.165, 0.2), Vec3::new(0.33, 0.33, 0.21), look, false);
    block(model, frame.moved(0., -0.18, 0.41), Vec3::new(0.36, 0.34, 0.04), look, false);
}
