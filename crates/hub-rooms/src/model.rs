//! The triangles of a home. They belong to flat or rolled out faces, and each of those has a place of its own on the picture
//! with the light.

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};

use crate::{
    area::{Area, Point, sub, way},
    home::Home,
    spaces::Space,
};

/// A corner of a triangle, as the graphics card reads it.
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub struct Corner {
    pub at: Vec3,
    /// Its normal, from -127 to 127.
    pub normal: [i8; 4],
    /// Where it is on the picture with the light, in sixteenths of a point.
    pub light: [u16; 2],
    pub face: u32,
}

/// What all triangles of a face have in common.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    /// Which of the paints of [`Model::paints`].
    pub paint: u16,
    /// Which of the [`Piece`]s it disappears with.
    pub piece: u16,
    pub kind: FaceKind,
    /// How large it is when it is rolled out, in metres.
    pub size: Vec2,
    /// How large a point of its light is.
    pub grain: f32,
    /// Where its light is on the picture, and how many points it has.
    pub spot: [u32; 2],
    pub points: [u32; 2],
    /// The lamps whose light reaches it, with the strongest first.
    pub lamps: [Option<u8>; LAMPS],
    /// It is a part of this lamp and shines with it.
    pub shines: Option<u8>,
    /// Whether light can't get through it.
    pub blocks: bool,
    /// The one of [`Model::spaces`] it looks into, counted from 1, or 0 outside.
    pub space: u16,
}

/// How many lamps a face can get light from.
pub const LAMPS: usize = 6;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum FaceKind {
    #[default]
    Plain,
    /// The upper end of something that can be cut lower. It moves down with the cut.
    Cap,
    /// The same above an opening. While the cut is within the opening, there is nothing at its height.
    Lintel { from: f32, to: f32 },
    /// Seen from below, and never from above.
    Ceiling,
    /// Inside a wall. One only sees it when its neighbour is cut lower.
    Joint,
    /// One can see through it.
    Clear,
}

/// Something that can be cut off at a height of its own, so that one can look over it.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub floor: usize,
    pub kind: PieceKind,
    /// The rooms at it, and in which direction each of them is.
    pub rooms: Vec<(usize, Vec2)>,
    /// Its middle, seen from above.
    pub at: Vec2,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PieceKind {
    /// Floors, ceilings and everything low.
    Rest,
    /// The outer wall, and the direction in which it looks.
    Outer(Vec2),
    Inner,
    /// Something high that stands in a room.
    High,
    /// Beams and what else is a part of the ceiling. From above one only sees it together with the ceiling.
    Hanging,
    Roof,
    Ground,
}

/// The bulbs of a lamp.
#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    pub floor: usize,
    pub name: String,
    pub bulbs: Vec<Vec3>,
    /// How large each bulb is.
    pub radius: f32,
    pub strength: f32,
    /// Only shines down.
    pub down: bool,
    /// The middle of its buttons: on and off, how bright, how warm. Empty if it has none.
    pub buttons: Vec<Vec3>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub corners: Vec<Corner>,
    /// First everything that hides what is behind it, then what one can see through.
    pub triangles: Vec<[u32; 3]>,
    pub clear_from: usize,
    pub faces: Vec<Face>,
    pub pieces: Vec<Piece>,
    pub lights: Vec<Light>,
    pub spaces: Vec<Space>,
    /// The names of the paints, in the order in which faces count them.
    pub paints: Vec<String>,
    /// How large the picture with the light is.
    pub picture: [u32; 2],
    /// What is inside on each floor: its rooms, and its openings up to their panes.
    pub(crate) inside: Vec<Area>,
    /// The panes that lead out of the house: a corner, and what is right and up from there. Their normal looks out.
    pub(crate) panes: Vec<[Vec3; 3]>,
    /// What is let into something else on the floor that is being built.
    pub(crate) sunk: Vec<Sunk>,
    /// The posts of all railings.
    pub(crate) posts: Vec<Post>,
    /// The paints one can see through.
    clear: Vec<String>,
}

/// A post of a railing. Several railings may end at the same one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Post {
    pub foot: Vec3,
    pub top: f32,
    pub drawn: bool,
}

impl Post {
    pub fn meets(&self, other: &Self) -> bool {
        self.foot.truncate().distance(other.foot.truncate()) < 0.06
            && self.foot.z < other.top - 0.05
            && other.foot.z < self.top - 0.05
    }
}

/// A hole for something that is let in, such as a sink.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Sunk {
    pub area: Area,
    pub top: f32,
    pub deep: f32,
    /// What it was cut into: its paint, its piece, and how thick it is.
    pub into: Option<(String, u16, f32)>,
}

impl Sunk {
    /// How far a point is from the hole.
    pub fn far(&self, at: Vec3) -> f64 {
        self.area.far([f64::from(at.x), f64::from(at.y)])
    }
}

/// Where a flat face is: its first corner, and what is right and up on it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sheet {
    pub at: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    /// Whether one sees it from below.
    pub under: bool,
}

impl Sheet {
    pub const FLOOR: Self = Self { at: Vec3::ZERO, right: Vec3::X, up: Vec3::Y, under: false };

    pub fn level(z: f32) -> Self {
        Self { at: Vec3::Z * z, ..Self::FLOOR }
    }

    pub fn ceiling(z: f32) -> Self {
        Self { under: true, ..Self::level(z) }
    }
}

/// What a new face looks like.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Look<'a> {
    pub paint: &'a str,
    pub piece: u16,
    pub kind: FaceKind,
    pub grain: f32,
    pub shines: Option<u8>,
    pub blocks: bool,
}

impl<'a> Look<'a> {
    pub fn new(paint: &'a str, piece: u16) -> Self {
        Self { paint, piece, kind: FaceKind::Plain, grain: 0.04, shines: None, blocks: true }
    }

    pub fn kind(self, kind: FaceKind) -> Self {
        Self { kind, ..self }
    }

    pub fn grain(self, grain: f32) -> Self {
        Self { grain, ..self }
    }
}

impl Model {
    pub fn new(home: &Home) -> Self {
        let clear = home.paints.iter().filter(|(_, paint)| paint.clear > 0.).map(|(name, _)| name.clone()).collect();
        let mut model = Self { clear, ..Self::default() };
        crate::build::home(&mut model, home);
        let clear = |model: &Self, triangle: &[u32; 3]| {
            let face = &model.faces[model.corners[triangle[0] as usize].face as usize];
            face.kind == FaceKind::Clear
        };
        let (clear, solid): (Vec<_>, Vec<_>) = model.triangles.iter().copied().partition(|t| clear(&model, t));
        model.clear_from = solid.len();
        model.triangles = solid;
        model.triangles.extend(clear);
        crate::spaces::find(&mut model, home);
        model.place();
        model
    }

    pub(crate) fn paint(&mut self, name: &str) -> u16 {
        let known = self.paints.iter().position(|paint| paint == name);
        let index = known.unwrap_or_else(|| {
            self.paints.push(name.into());
            self.paints.len() - 1
        });
        index as u16
    }

    pub(crate) fn piece(&mut self, floor: usize, kind: PieceKind, at: Vec2) -> u16 {
        self.pieces.push(Piece { floor, kind, rooms: Vec::new(), at });
        (self.pieces.len() - 1) as u16
    }

    pub(crate) fn face(&mut self, look: Look, size: Vec2) -> u32 {
        let paint = self.paint(look.paint);
        let Look { piece, kind, grain, shines, blocks, .. } = look;
        let through = kind == FaceKind::Plain && self.clear.iter().any(|name| name == look.paint);
        let kind = if through { FaceKind::Clear } else { kind };
        let (spot, points, lamps, space) = ([0; 2], [0; 2], [None; LAMPS], 0);
        self.faces.push(Face { paint, piece, kind, size, grain, spot, points, lamps, shines, blocks, space });
        (self.faces.len() - 1) as u32
    }

    /// Until [`Self::place`] knows where the light is, `light` is in millimetres on the face.
    pub(crate) fn corner(&mut self, at: Vec3, normal: Vec3, light: Vec2, face: u32) -> u32 {
        let normal = (normal.normalize_or_zero() * 127.).round();
        let light = (light * 1000.).round().max(Vec2::ZERO);
        let normal = [normal.x as i8, normal.y as i8, normal.z as i8, 0];
        self.corners.push(Corner { at, normal, light: [light.x as u16, light.y as u16], face });
        (self.corners.len() - 1) as u32
    }

    /// A flat face with any outline.
    pub(crate) fn flat(&mut self, area: &Area, sheet: Sheet, look: Look) {
        self.bent(area, sheet, look, |_, _| 0.);
    }

    /// The same, but every corner is moved up by some height.
    pub(crate) fn bent(&mut self, area: &Area, sheet: Sheet, look: Look, lift: impl Fn(f32, f32) -> f32) {
        let triangles = area.triangles();
        if triangles.is_empty() {
            return;
        }
        let all = || triangles.iter().flatten().map(|point| Vec2::new(point[0] as f32, point[1] as f32));
        let low = all().fold(Vec2::MAX, Vec2::min);
        let high = all().fold(Vec2::MIN, Vec2::max);
        let face = self.face(look, high - low);
        for &[a, b, c] in &triangles {
            let triangle = if sheet.under { [a, c, b] } else { [a, b, c] };
            let at = triangle.map(|[x, y]| {
                let (x, y) = (x as f32, y as f32);
                (sheet.at + sheet.right * x + sheet.up * y + Vec3::Z * lift(x, y), Vec2::new(x, y) - low)
            });
            let normal = (at[1].0 - at[0].0).cross(at[2].0 - at[0].0);
            if normal.length_squared() < 1e-12 {
                continue;
            }
            let corners = at.map(|(at, light)| self.corner(at, normal, light, face));
            self.triangles.push(corners);
        }
    }

    pub(crate) fn quad(&mut self, [a, b, c, d]: [Vec3; 4], look: Look) {
        let (right, up) = (b - a, d - a);
        let size = Vec2::new(right.length(), up.length());
        if size.min_element() < 1e-4 {
            return;
        }
        let face = self.face(look, size);
        let normal = right.cross(up);
        let light = [Vec2::ZERO, Vec2::new(size.x, 0.), size, Vec2::new(0., size.y)];
        let corners =
            [a, b, c, d].iter().zip(light).map(|(&at, light)| self.corner(at, normal, light, face)).collect::<Vec<_>>();
        self.triangles.push([corners[0], corners[1], corners[2]]);
        self.triangles.push([corners[0], corners[2], corners[3]]);
    }

    /// An upright strip along lines on the floor, on their left side.
    pub(crate) fn upright(&mut self, a: Point, b: Point, [low, high]: [f32; 2], look: Look) {
        let at = |point: Point, z: f32| Vec3::new(point[0] as f32, point[1] as f32, z);
        if way(a, b).1 > 1e-4 {
            self.quad([at(b, low), at(a, low), at(a, high), at(b, high)], look);
        }
    }

    /// Finds a place for the light of every face, in rows of about the same height.
    fn place(&mut self) {
        const WIDE: u32 = 2048;
        for face in &mut self.faces {
            let bare = match face.kind {
                // The first paint is that of what is cut. Everything else one sees from above too, such as a washbasin.
                FaceKind::Cap => face.paint == 0,
                // A window mirrors the sky, and a pane in a room mirrors that room.
                FaceKind::Clear => matches!(self.pieces[usize::from(face.piece)].kind, PieceKind::Outer(_)),
                FaceKind::Lintel { .. } | FaceKind::Joint => true,
                FaceKind::Plain | FaceKind::Ceiling => false,
            };
            let points = |far: f32| ((far / face.grain).ceil() as u32).clamp(1, WIDE - 2);
            face.points =
                if bare || face.shines.is_some() { [0; 2] } else { [points(face.size.x), points(face.size.y)] };
        }
        let mut order = (0..self.faces.len()).filter(|&index| self.faces[index].points[0] > 0).collect::<Vec<_>>();
        order.sort_by_key(|&index| std::cmp::Reverse(self.faces[index].points[1]));
        let (mut x, mut y, mut high) = (0, 0, 0);
        for index in order {
            let face = &mut self.faces[index];
            let [wide, tall] = face.points.map(|points| points + 2);
            if x + wide > WIDE {
                (x, y, high) = (0, y + high, 0);
            }
            face.spot = [x + 1, y + 1];
            x += wide;
            high = high.max(tall);
        }
        self.picture = [WIDE, (y + high).next_multiple_of(4)];
        for corner in &mut self.corners {
            let face = &self.faces[corner.face as usize];
            for axis in 0..2 {
                let share = f32::from(corner.light[axis]) / 1000. / face.size[axis].max(1e-6);
                let point = face.spot[axis] as f32 + share.min(1.) * face.points[axis] as f32;
                corner.light[axis] = (point * 16.).round() as u16;
            }
        }
    }
}

/// The part of a line that is within a rectangle around a middle, as its share of the way from `a` to `b`.
pub(crate) fn within(a: Point, b: Point, middle: Point, right: Point, half: [f64; 2]) -> Option<[f64; 2]> {
    let up = [-right[1], right[0]];
    let (from, to) = (sub(a, middle), sub(b, a));
    let (mut start, mut end) = (0_f64, 1_f64);
    for (axis, half) in [(right, half[0]), (up, half[1])] {
        let (position, speed) = (crate::area::dot(from, axis), crate::area::dot(to, axis));
        if speed.abs() < 1e-9 {
            if position.abs() > half {
                return None;
            }
            continue;
        }
        let (one, two) = ((-half - position) / speed, (half - position) / speed);
        start = start.max(one.min(two));
        end = end.min(one.max(two));
    }
    (end - start > 1e-6).then_some([start, end])
}
