//! Sinks, taps, showers and what else is in kitchens and bathrooms.

use std::f32::consts::TAU;

use glam::{Vec2, Vec3};

use crate::{
    area::Area,
    home::Hand,
    model::{Look, Model, Sheet},
    things::{Edge, Frame, bar, block, rod, sweep, turned},
};

fn profile<const N: usize>(points: [(f32, f32); N]) -> [Vec2; N] {
    points.map(|(x, y)| Vec2::new(x, y))
}

/// A rectangle with round corners.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Outline {
    half: Vec2,
    /// How round its corners are, the front ones first.
    round: [f32; 2],
    /// Its back is at a wall and stays there.
    at_wall: bool,
}

impl Outline {
    pub fn new(half: Vec2, round: f32) -> Self {
        Self { half, round: [round; 2], at_wall: false }
    }

    /// The outline that is this far outside of it, against the clock. Its last point is the first one again.
    pub fn at(&self, out: f32) -> Vec<Edge> {
        const STEPS: usize = 8;
        let half = (self.half + out).max(Vec2::splat(1e-3));
        let back = if self.at_wall { self.half.y } else { half.y };
        // Which corner, and the angle at which it starts.
        let corners = [(1., -1., -TAU / 4.), (1., 1., 0.), (-1., 1., TAU / 4.), (-1., -1., TAU / 2.)];
        let mut edges: Vec<Edge> = Vec::with_capacity(4 * STEPS + 5);
        for (right, up, start) in corners {
            let round = self.round[usize::from(up > 0.)];
            let radius = (round + out).clamp(round.min(0.002), half.min_element());
            let middle = Vec2::new(right * (half.x - radius), if up > 0. { back - radius } else { radius - half.y });
            for step in 0..=STEPS {
                let (sin, cos) = (start + TAU / 4. * step as f32 / STEPS as f32).sin_cos();
                let normal = Vec2::new(cos, sin);
                edges.push((middle + normal * radius, normal, 0.));
            }
        }
        edges.push(edges[0]);
        for index in 1..edges.len() {
            edges[index].2 = edges[index - 1].2 + edges[index].0.distance(edges[index - 1].0);
        }
        edges
    }

    fn area(&self, frame: Frame, out: f32) -> Area {
        let points = self.at(out).into_iter().skip(1).map(|(at, ..)| {
            let at = frame.point(at.x, at.y, 0.);
            [f64::from(at.x), f64::from(at.y)]
        });
        Area::of(points.collect())
    }

    fn sweep(&self, model: &mut Model, frame: Frame, profile: &[Vec2], look: Look) {
        // Its light needs the same place on the face at every height.
        let widest = profile.iter().map(|point| point.x).fold(f32::MIN, f32::max);
        let along = self.at(widest);
        sweep(model, frame, profile, look, |out| {
            let edges = self.at(out).into_iter().zip(&along);
            edges.map(|((at, normal, _), wide)| (at, normal, wide.2)).collect()
        });
    }
}

/// A box with round corners, and a softer edge around its upper side.
pub(crate) fn rounded(model: &mut Model, frame: Frame, size: Vec3, round: f32, look: Look) {
    let outline = Outline::new(size.truncate() / 2., round);
    let soft = (round * 0.3).min(size.z * 0.4);
    let mut line = vec![Vec2::ZERO];
    line.extend((0..=5).map(|step| {
        let (sin, cos) = (step as f32 / 5. * TAU / 4.).sin_cos();
        Vec2::new(-soft * (1. - cos), size.z - soft * (1. - sin))
    }));
    outline.sweep(model, frame, &line, look);
    model.flat(&outline.area(frame, -soft), Sheet::level(frame.at.z + size.z), look);
    model.flat(&outline.area(frame, 0.), Sheet::ceiling(frame.at.z), look);
}

/// A round tube through these points, with bends instead of corners.
pub(crate) fn tube(model: &mut Model, along: &[Vec3], bend: f32, radius: f32, look: Look) {
    const AROUND: usize = 12;
    let mut line = Vec::new();
    for (index, &at) in along.iter().enumerate() {
        let (Some(before), Some(&after)) = (index.checked_sub(1).map(|index| along[index]), along.get(index + 1))
        else {
            line.push(at);
            continue;
        };
        let share = |to: Vec3| (bend / at.distance(to).max(1e-6)).min(0.5);
        let (start, end) = (at.lerp(before, share(before)), at.lerp(after, share(after)));
        line.extend((0..=8).map(|step| step as f32 / 8.).map(|t| start.lerp(at, t).lerp(at.lerp(end, t), t)));
    }
    line.dedup_by(|a, b| a.distance(*b) < 1e-4);
    let Some(way) = line.get(..2).map(|two| (two[1] - two[0]).normalize()) else { return };
    let long = line.windows(2).map(|two| two[0].distance(two[1])).sum::<f32>();
    let face = model.face(look.grain(0.02), Vec2::new(TAU * radius, long));
    let (mut side, mut before, mut far) = (way.any_orthonormal_vector(), way, 0.);
    let mut rings: Vec<Vec<u32>> = Vec::new();
    for (index, &at) in line.iter().enumerate() {
        let next = line.get(index + 1).map_or(before, |next| (*next - at).normalize());
        let way = (before + next).normalize_or(next);
        side = (side - way * side.dot(way)).normalize();
        let other = way.cross(side);
        if index > 0 {
            far += at.distance(line[index - 1]);
        }
        let corner = |step: usize| {
            let share = step as f32 / AROUND as f32;
            let (sin, cos) = (share * TAU).sin_cos();
            let normal = side * cos + other * sin;
            model.corner(at + normal * radius, normal, Vec2::new(share * TAU * radius, far), face)
        };
        rings.push((0..=AROUND).map(corner).collect());
        before = next;
    }
    for two in rings.windows(2) {
        for step in 0..AROUND {
            let [a, b, c, d] = [two[0][step], two[0][step + 1], two[1][step + 1], two[1][step]];
            model.triangles.extend([[a, b, c], [a, c, d]]);
        }
    }
    let last = line.len() - 1;
    for (at, way) in [(line[0], line[0] - line[1]), (line[last], line[last] - line[last - 1])] {
        turned(model, Frame::along(at, at + way), &profile([(radius, 0.), (0., 0.)]), look);
    }
}

/// The handle of a door, on the side that looks at its front. `way` is which way it points, and `plate` is for narrow frames.
pub(crate) fn lever(model: &mut Model, frame: Frame, way: f32, plate: bool, look: Look) {
    let soft = |radius: f32, out: f32| {
        profile([
            (radius, 0.),
            (radius, out - 0.0025),
            (radius - 0.0008, out - 0.0008),
            (radius - 0.0025, out),
            (0., out),
        ])
    };
    let lock = frame.moved(0., 0., -0.073);
    if plate {
        let size = Vec3::new(0.03, 0.17, 0.008);
        rounded(model, frame.moved(0., 0., -0.035).forward(), size, 0.0149, look);
    } else {
        for at in [frame, lock] {
            turned(model, at.forward(), &soft(0.026, 0.009), look);
        }
    }
    // The lock, with the cylinder that the key goes into.
    turned(model, lock.moved(0., 0., 0.004).forward(), &soft(0.0085, 0.0125), look);
    block(model, lock.moved(0., -0.00625, -0.014), Vec3::new(0.0095, 0.0125, 0.014), look, false);
    turned(model, frame.forward(), &soft(0.0125, 0.016), look);
    let along = [(0., 0.), (0., -0.052), (0.126, -0.052)].map(|(x, y)| frame.point(way * x, y, 0.));
    tube(model, &along, 0.021, 0.0092, look);
    // Its end is round.
    let end = Frame::along(along[2], along[2] + (along[2] - along[1]));
    turned(
        model,
        end,
        &profile([(0.0092, 0.), (0.0085, 0.003), (0.0062, 0.0058), (0.0032, 0.0072), (0., 0.0076)]),
        look,
    );
}

/// The handle of a window. It points down while the window is closed.
pub(crate) fn catch(model: &mut Model, frame: Frame, look: Look) {
    rounded(model, frame.forward(), Vec3::new(0.029, 0.064, 0.009), 0.0144, look);
    let neck = profile([(0.0105, 0.), (0.0105, 0.016), (0.0095, 0.018), (0., 0.018)]);
    turned(model, frame.forward(), &neck, look);
    let along = [(0., 0.), (-0.04, 0.), (-0.047, -0.118)].map(|(y, z)| frame.point(0., y, z));
    tube(model, &along, 0.016, 0.0078, look);
}

/// A small upright grip, such as on the door of a closet.
pub(crate) fn grip(model: &mut Model, frame: Frame, look: Look) {
    let along = [(0., 0.055), (-0.026, 0.055), (-0.026, -0.055), (0., -0.055)].map(|(y, z)| frame.point(0., y, z));
    tube(model, &along, 0.012, 0.0055, look);
}

/// A drain in the floor. Around a smooth plate there is a gap, and in the others there are slots.
pub(crate) fn drain(model: &mut Model, frame: Frame, size: Vec2, smooth: bool, [look, gap]: [Look; 2]) {
    let high = 0.003;
    rounded(model, frame, size.extend(high), 0.004, look);
    // Flat on it. A little higher is enough, as one never sees it from the side.
    let mut flat = |middle: Vec2, half: Vec2, z: f32, look: Look| {
        let corners = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)];
        model.quad(corners.map(|(x, y)| frame.point(middle.x + half.x * x, middle.y + half.y * y, high + z)), look);
    };
    if smooth {
        let half = size / 2.;
        flat(Vec2::ZERO, half - 0.006, 0.0003, gap);
        flat(Vec2::ZERO, half - 0.015, 0.0006, look);
        return;
    }
    // Four groups of slots, each turned by a quarter.
    const SLOTS: i32 = 6;
    for quarter in 0..4 {
        let turn = Vec2::from_angle(quarter as f32 * TAU / 4.);
        for slot in 0..SLOTS {
            let along = (slot as f32 - (SLOTS - 1) as f32 / 2.) * 0.062;
            // They get shorter towards one end, so that the four of them look like a wheel.
            let long = 0.1 - 0.008 * slot as f32;
            let middle = turn.rotate(Vec2::new(along, -0.3 + (0.1 - long) / 2.)) * size;
            let half = turn.rotate(Vec2::new(0.014, long)).abs() * size;
            flat(middle, half, 0.0003, gap);
        }
    }
}

/// A bowl with a drain. `edge` is what it is let into: one sees how thick that is above the bowl.
pub(crate) fn basin(
    model: &mut Model,
    frame: Frame,
    outline: &Outline,
    deep: f32,
    rim: f32,
    [look, drain]: [Look; 2],
    edge: Option<(Look, f32)>,
) {
    let look = look.grain(0.02);
    let (wall, bend) = ((deep * 0.12).min(0.05), (deep * 0.3).min(0.06));
    let bottom = -(wall + bend);
    let mut line = Vec::new();
    let mut top = 0.;
    match edge {
        Some((edge, thick)) if rim <= 0. => {
            top = -thick.min(deep * 0.25).min(0.03);
            outline.sweep(model, frame, &profile([(0., 0.), (0., top)]), edge.grain(0.02));
        }
        Some(_) => line.extend([(rim, 0.), (rim, 0.0025), (rim * 0.3, 0.003)]),
        None => {
            // From outside it is the same bowl, a little larger.
            let thick = rim.max(0.012);
            let under = Sheet::ceiling(frame.at.z - deep - thick);
            model.flat(&outline.area(frame, bottom), under, look);
            line.extend([
                (bottom, -deep - thick),
                (bottom + bend * 0.6, -deep - thick * 0.7),
                (-wall + thick, -deep + bend),
                (thick, -thick),
                (thick, -0.004),
                (thick * 0.7, 0.),
            ]);
        }
    }
    let soft = if line.is_empty() { 0. } else { 0.006 };
    line.extend([(0., top), (-soft * 0.5, top - soft), (-wall, top.min(-deep + bend))]);
    line.extend((1..=5).map(|step| {
        let (sin, cos) = (step as f32 / 5. * TAU / 4.).sin_cos();
        (-wall - bend * (1. - cos), -deep + bend * (1. - sin))
    }));
    let line = line.into_iter().map(|(x, y)| Vec2::new(x, y)).collect::<Vec<_>>();
    outline.sweep(model, frame, &line, look);
    model.flat(&outline.area(frame, bottom), Sheet::level(frame.at.z - deep), look);
    let at = frame.moved(0., 0., -deep);
    let size = (outline.half.min_element() * 0.3).min(0.045);
    let ring = [
        (size, 0.),
        (size, 0.002),
        (size * 0.8, 0.003),
        (size * 0.72, 0.0015),
        (0.012, 0.0015),
        (0.01, 0.004),
        (0., 0.004),
    ];
    turned(model, at, &profile(ring), drain);
}

/// Its water comes out in front of it.
pub(crate) fn tap(model: &mut Model, frame: Frame, high: f32, reach: f32, square: bool, look: Look) {
    let look = look.grain(0.02);
    let point = |x: f32, y: f32, z: f32| frame.point(x, y, z);
    if high >= 0.2 {
        let radius = (reach / 2.).min(0.09);
        let foot = [(0.027, 0.), (0.027, 0.006), (0.021, 0.01), (0.021, 0.12), (0.019, 0.13), (0.013, 0.135)];
        turned(model, frame, &profile(foot), look);
        let down = high - radius - 0.08;
        let neck = [point(0., 0., 0.12), point(0., 0., high), point(0., -reach, high), point(0., -reach, down)];
        tube(model, &neck, radius, 0.0125, look);
        // The head can be pulled out.
        rod(model, point(0., -reach, down + 0.01), point(0., -reach, down - 0.07), 0.016, look);
        rod(model, point(0.015, 0., 0.075), point(0.06, 0., 0.075), 0.014, look);
        rod(model, point(0.05, 0., 0.08), point(0.062, 0., 0.17), 0.0045, look);
    } else if square {
        block(model, frame, Vec3::new(0.042, 0.042, high - 0.024), look, false);
        let spout = Vec3::new(0.038, reach, 0.022);
        block(model, frame.moved(0., -reach / 2. - 0.02, high * 0.62), spout, look, false);
        block(model, frame.moved(0., -0.012, high - 0.02), Vec3::new(0.042, 0.066, 0.014), look, false);
    } else {
        let body = [(0.025, 0.), (0.025, 0.004), (0.0215, 0.007), (0.0215, high - 0.03), (0., high - 0.03)];
        turned(model, frame, &profile(body), look);
        let cap = [(0., 0.), (0.0215, 0.), (0.0215, 0.022), (0.019, 0.025), (0., 0.025)];
        turned(model, frame.moved(0., 0., high - 0.027), &profile(cap), look);
        let z = high * 0.62;
        let spout = [point(0., 0., z), point(0., -reach, z + 0.012), point(0., -reach, z - 0.03)];
        tube(model, &spout, 0.03, 0.0105, look);
        rod(model, point(0., 0.01, high - 0.006), point(0., 0.045, high + 0.018), 0.004, look);
    }
}

pub(crate) fn shower(model: &mut Model, frame: Frame, high: f32, square: bool, hand: Hand, look: Look) {
    let look = look.grain(0.02);
    let point = |x: f32, y: f32, z: f32| frame.point(x, y, z);
    let (out, mixer) = (-0.065, 1.12);
    let pipe = |model: &mut Model, from: Vec3, to: Vec3, thick: f32| {
        if square { bar(model, from, to, thick, thick, look) } else { rod(model, from, to, thick / 2., look) }
    };
    // The mixer is on the two pipes in the wall.
    pipe(model, point(-0.105, out, mixer), point(0.105, out, mixer), 0.042);
    for side in [-1., 1.] {
        rod(model, point(side * 0.075, 0., mixer), point(side * 0.075, out, mixer), 0.025, look);
        rod(model, point(side * 0.107, out, mixer), point(side * 0.14, out, mixer), 0.024, look);
    }
    let arm = 0.36;
    let head = high - 0.05;
    if square {
        pipe(model, point(0., out, mixer), point(0., out, high), 0.022);
        pipe(model, point(0., out - 0.011, high - 0.011), point(0., out - arm, high - 0.011), 0.022);
        pipe(model, point(0., out - arm, high), point(0., out - arm, head), 0.022);
        block(model, frame.moved(0., out - arm, head - 0.008), Vec3::new(0.25, 0.25, 0.01), look, false);
    } else {
        let way = [point(0., out, mixer), point(0., out, high), point(0., out - arm, high), point(0., out - arm, head)];
        tube(model, &way, 0.05, 0.011, look);
        let disc = [(0., -0.008), (0.11, -0.008), (0.115, -0.004), (0.115, 0.), (0.03, 0.012), (0.012, 0.02)];
        turned(model, frame.moved(0., out - arm, head), &profile(disc), look);
    }
    rod(model, point(0., out + 0.015, high - 0.35), point(0., 0., high - 0.35), 0.01, look);
    // The small head in its holder, and its hose.
    let hold = mixer + 0.62;
    let across = if hand == Hand::Left { -1. } else { 1. };
    let point = |x: f32, y: f32, z: f32| frame.point(x * across, y, z);
    rod(model, point(-0.02, out, hold), point(0.05, out - 0.01, hold), 0.012, look);
    let (low, top) = (point(0.045, out - 0.01, hold - 0.05), point(0.045, out - 0.055, hold + 0.17));
    rod(model, low, top, 0.011, look);
    let face = Frame::along(top, top + frame.turn * Vec3::new(0., -0.8, -0.6));
    let small = [(0., -0.014), (0.03, -0.012), (0.045, 0.), (0.045, 0.012), (0., 0.014)];
    turned(model, face, &profile(small), look);
    let hose = [
        point(0.03, out, mixer - 0.01),
        point(0.03, out, mixer - 0.32),
        point(0.13, out - 0.01, mixer - 0.4),
        point(0.23, out - 0.01, mixer - 0.25),
        point(0.12, out - 0.01, mixer + 0.25),
        low,
    ];
    tube(model, &hose, 0.2, 0.0065, look);
}

pub(crate) fn oven(model: &mut Model, frame: Frame, size: Vec2, [look, trim]: [Look; 2]) {
    let (wide, high) = (size.x, size.y);
    let thick = 0.022;
    let front = |model: &mut Model, x: f32, z: f32, size: Vec2, out: f32, look: Look| {
        block(model, frame.moved(x, -out / 2., z), Vec3::new(size.x, out, size.y), look, false);
    };
    front(model, 0., 0., Vec2::new(wide, 0.05), thick, trim);
    let panel = 0.095;
    front(model, 0., 0.052, Vec2::new(wide, high - 0.052 - panel - 0.004), thick, look);
    front(model, 0., high - panel, Vec2::new(wide, panel), thick - 0.002, look);
    // The pane that one looks through is a little lighter than what is around it.
    let (from, to) = (0.052 + 0.045, high - panel - 0.085);
    front(model, 0., from, Vec2::new(wide * 0.74, to - from), thick + 0.001, Look { paint: "pane", ..look });
    for side in [-1., 1.] {
        front(model, side * (wide / 2. + 0.002), 0., Vec2::new(0.004, high), thick + 0.001, trim);
        let knob = frame.moved(side * wide * 0.2, -thick + 0.002, high - panel / 2.).forward();
        let shape = [(0.02, 0.), (0.018, 0.02), (0.016, 0.022), (0., 0.022)];
        turned(model, knob, &profile(shape), look);
        let post = Vec3::new(0.014, 0.035, 0.016);
        block(model, frame.moved(side * wide * 0.3, -thick - 0.016, high - panel - 0.055), post, trim, false);
    }
    front(model, 0., high - panel * 0.68, Vec2::new(wide * 0.16, panel * 0.36), thick, Look { paint: "pane", ..look });
    let handle = Vec3::new(wide * 0.68, 0.012, 0.024);
    block(model, frame.moved(0., -thick - 0.036, high - panel - 0.059), handle, trim, false);
}

pub(crate) fn hob(model: &mut Model, frame: Frame, size: Vec2, extractor: bool, [look, trim]: [Look; 2]) {
    block(model, frame, (size + 0.006).extend(0.004), trim, false);
    block(model, frame, size.extend(0.007), look, false);
    let middle = if extractor { 0.07 } else { 0. };
    let (wide, deep) = (size.x / 2. - middle, size.y);
    for (side, small) in [(-1., 1.), (1., -1.)] {
        for (back, small) in [(1., small), (-1., -small)] {
            let radius = (wide.min(deep / 2.) * 0.36) * (1. + 0.16 * small);
            let x = side * (middle + wide / 2.);
            let zone = frame.moved(x, back * deep * 0.24 + 0.015, 0.0075);
            turned(model, zone, &profile([(radius, 0.), (radius - 0.0035, 0.)]), Look { blocks: false, ..trim });
        }
    }
    if extractor {
        block(model, frame.moved(0., 0.015, 0.), Vec3::new(0.1, deep * 0.86, 0.016), look, false);
    }
}

pub(crate) fn washer(model: &mut Model, frame: Frame, size: Vec3, [look, glass, trim]: [Look; 3]) {
    block(model, frame.moved(0., -size.y / 2., 0.01), size - Vec3::new(0.004, 0., 0.01), look, false);
    let front = frame.moved(0., -size.y, 0.);
    let panel = size.z * 0.14;
    let strip = |model: &mut Model, x: f32, z: f32, size: Vec2, look: Look| {
        block(model, front.moved(x, -0.002, z), Vec3::new(size.x, 0.006, size.y), look, false);
    };
    let high = size.z - panel;
    strip(model, size.x * 0.2, high + panel * 0.12, Vec2::new(size.x * 0.52, panel * 0.76), glass);
    strip(model, 0., high - 0.006, Vec2::new(size.x - 0.01, 0.002), trim);
    let knob = front.moved(-size.x * 0.02, -0.004, high + panel / 2.).forward();
    turned(model, knob, &profile([(0.03, 0.), (0.028, 0.018), (0.02, 0.022), (0., 0.022)]), trim);
    let radius = (size.x * 0.37).min(high * 0.34);
    let door = front.moved(0., 0., high * 0.53).forward();
    let ring = [
        (radius, 0.),
        (radius, 0.014),
        (radius * 0.96, 0.024),
        (radius * 0.86, 0.03),
        (radius * 0.78, 0.022),
        (radius * 0.76, 0.01),
    ];
    turned(model, door, &profile(ring), trim);
    let pane =
        [(radius * 0.77, 0.012), (radius * 0.6, 0.016), (radius * 0.35, 0.026), (radius * 0.15, 0.031), (0., 0.032)];
    turned(model, door, &profile(pane), glass);
    strip(model, size.x * 0.34, 0.05, Vec2::new(0.1, 0.1), look);
}

/// It hangs on the wall behind it.
pub(crate) fn toilet(model: &mut Model, frame: Frame, look: Look) {
    let look = look.grain(0.03);
    let (wide, long) = (0.18, 0.54);
    let middle = frame.moved(0., -long / 2., 0.);
    let outline = Outline { half: Vec2::new(wide, long / 2.), round: [wide, 0.03], at_wall: true };
    let bowl = [
        (-0.1, 0.1),
        (-0.075, 0.102),
        (-0.06, 0.112),
        (-0.045, 0.14),
        (-0.022, 0.21),
        (-0.008, 0.29),
        (-0.002, 0.35),
        (0., 0.385),
        (-0.003, 0.39),
        (-0.02, 0.39),
    ];
    outline.sweep(model, middle, &profile(bowl), look);
    model.flat(&outline.area(middle, -0.1), Sheet::ceiling(frame.at.z + 0.1), look);
    // The seat and the lid, with a narrow gap below each of them.
    for (low, high) in [(0.394, 0.406), (0.41, 0.43)] {
        let edge = [
            (-0.01, low),
            (0.001, low),
            (0.003, low + 0.004),
            (0.003, high - 0.007),
            (-0.002, high - 0.001),
            (-0.012, high),
        ];
        outline.sweep(model, middle, &profile(edge), look);
    }
    model.flat(&outline.area(middle, -0.012), Sheet::level(frame.at.z + 0.43), look);
}
