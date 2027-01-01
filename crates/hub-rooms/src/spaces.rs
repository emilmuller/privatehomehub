//! The spaces of a home. What shines mirrors the room it is in, so each room needs a picture of what is around its middle.
//! Where there is no wall between two rooms, one picture goes over into the other.

use glam::{Vec3, Vec3Swizzles};

use crate::{
    area::{Area, Point, distance, edges},
    home::Home,
    model::{FaceKind, Model, PieceKind},
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Space {
    /// Its corners, as if it were a box.
    pub low: Vec3,
    pub high: Vec3,
    /// Where one sees most of it.
    pub at: Vec3,
    /// The first of the spaces without a wall between them, and how many they are. They come after each other.
    pub open: [u16; 2],
}

struct Inside {
    floor: usize,
    area: Area,
    open: [u16; 2],
}

/// Finds all spaces, and the one that each face looks into.
pub(crate) fn find(model: &mut Model, home: &Home) {
    let mut rooms = Vec::<Inside>::new();
    for (floor, one) in home.floors.iter().enumerate() {
        let inside = one.rooms.iter().filter(|room| !room.outside);
        let mut left = inside.map(|room| Area::new([&room.corners])).collect::<Vec<_>>();
        while let Some(area) = left.pop() {
            let first = rooms.len();
            rooms.push(Inside { floor, area, open: [0; 2] });
            let mut next = first;
            while next < rooms.len() {
                let (joined, rest) = left.into_iter().partition::<Vec<_>, _>(|area| touches(&rooms[next].area, area));
                left = rest;
                rooms.extend(joined.into_iter().map(|area| Inside { floor, area, open: [0; 2] }));
                next += 1;
            }
            let many = (rooms.len() - first) as u16;
            rooms[first..].iter_mut().for_each(|room| room.open = [first as u16 + 1, many]);
        }
    }
    let outlines = home.floors.iter().map(|floor| Area::new(&floor.outlines)).collect::<Vec<_>>();
    let inside = |at: Vec3| -> Option<usize> {
        let floor = home.floors.iter().rposition(|floor| floor.level < at.z + 0.02)?;
        let point = at.xy().to_array().map(f64::from);
        if !outlines[floor].contains(point) {
            return None;
        }
        let far = |room: &Inside| room.area.far(point);
        let here = rooms.iter().enumerate().filter(|(_, one)| one.floor == floor);
        let (index, far) = here.map(|(index, one)| (index, far(one))).min_by(|a, b| a.1.total_cmp(&b.1))?;
        (far < 0.5).then_some(index)
    };

    let mut middles = vec![(Vec3::ZERO, 0.); model.faces.len()];
    for corner in &model.corners {
        let (sum, count) = &mut middles[corner.face as usize];
        *sum += corner.at;
        *count += 1.;
    }
    let mut votes = vec![Vec::<Option<usize>>::new(); model.faces.len()];
    for corner in &model.corners {
        let index = corner.face as usize;
        let normal = Vec3::from_array([0, 1, 2].map(|axis| f32::from(corner.normal[axis]))) / 127.;
        let window = matches!(model.pieces[usize::from(model.faces[index].piece)].kind, PieceKind::Outer(_))
            && model.faces[index].kind == FaceKind::Clear;
        let middle = middles[index].0 / middles[index].1;
        // A window looks into its room, and mirrors it for somebody who looks out.
        votes[index].push(inside(corner.at.lerp(middle, 0.1) + normal * if window { 0.3 } else { 0.04 }));
    }
    for (face, votes) in model.faces.iter_mut().zip(votes) {
        let most = votes.iter().max_by_key(|one| votes.iter().filter(|other| other == one).count());
        face.space = most.copied().flatten().map_or(0, |index| index as u16 + 1);
    }

    // A ceiling can slope, so a space is as high as its ceiling is in the middle.
    let mut ceilings = vec![(0., 0.); rooms.len()];
    for triangle in &model.triangles {
        let corners = triangle.map(|index| model.corners[index as usize]);
        let face = &model.faces[corners[0].face as usize];
        if face.kind == FaceKind::Ceiling && face.space > 0 {
            let [a, b, c] = corners.map(|corner| corner.at);
            let size = (b - a).cross(c - a).length() / 2.;
            let (sum, all) = &mut ceilings[usize::from(face.space) - 1];
            *sum += size * (a.z + b.z + c.z) / 3.;
            *all += size;
        }
    }
    model.spaces = rooms
        .iter()
        .zip(ceilings)
        .map(|(one, (sum, all))| {
            let floor = &home.floors[one.floor];
            let high = if all > 0. { sum / all } else { floor.level + floor.height };
            let corners = || one.area.lines().flatten().map(|point| glam::DVec2::from_array(*point).as_vec2());
            let low = corners().reduce(glam::Vec2::min).unwrap_or_default();
            let most = corners().reduce(glam::Vec2::max).unwrap_or_default();
            let at = middle(&one.area, [low.x, low.y, most.x, most.y].map(f64::from));
            let eye = floor.level + ((high - floor.level) * 0.55).min(1.4);
            Space { low: low.extend(floor.level), high: most.extend(high), at: at.extend(eye), open: one.open }
        })
        .collect();
}

/// Whether two areas have more than a corner in common.
fn touches(one: &Area, other: &Area) -> bool {
    const STEP: f64 = 0.1;
    let close = |(a, b): (Point, Point)| {
        let steps = (glam::DVec2::from_array(a).distance(b.into()) / STEP).ceil() as usize;
        let at = move |step: usize| (step as f64 + 0.5) / steps as f64;
        (0..steps).filter(|&step| other.far([0, 1].map(|axis| a[axis] + (b[axis] - a[axis]) * at(step))) < 0.01).count()
    };
    one.lines().flat_map(|line| edges(line)).map(close).sum::<usize>() > 4
}

/// The point that is furthest from all walls.
fn middle(area: &Area, [left, bottom, right, top]: [f64; 4]) -> glam::Vec2 {
    const MANY: usize = 40;
    let (wide, high) = (right - left, top - bottom);
    let share = |step: usize| (step as f64 + 0.5) / MANY as f64;
    let points = (0..MANY * MANY).map(|index| [left + wide * share(index % MANY), bottom + high * share(index / MANY)]);
    let space = |point: Point| {
        let wall = area.lines().flat_map(|line| edges(line)).map(|(a, b)| distance(point, a, b));
        // Far enough from a wall, it is better to be in the middle of everything.
        let off = (point[0] - (left + right) / 2.).hypot(point[1] - (bottom + top) / 2.);
        wall.fold(1.2, f64::min) - off * 0.1
    };
    let best = points.filter(|&point| area.contains(point)).max_by(|&a, &b| space(a).total_cmp(&space(b)));
    glam::DVec2::from_array(best.unwrap_or([(left + right) / 2., (bottom + top) / 2.])).as_vec2()
}
