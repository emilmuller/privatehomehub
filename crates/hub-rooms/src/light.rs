//! How light falls on a home: that of the day, and that of every lamp by itself.
//!
//! Each face has small points on it, and for each of them we look into many directions. The day comes in through windows, and
//! softly from above as well, as if there were no ceiling, because that is how one looks into the rooms. What light does
//! after it hit something is only followed once more, which is enough to colour a white wall next to a green one.

use glam::{Vec2, Vec3, Vec3A};
use rayon::prelude::*;

use crate::{
    area::Area,
    home::Home,
    model::{FaceKind, LAMPS, Light, Model, PieceKind},
    rays::Rays,
};

/// How much light is as bright as it gets in the picture.
const MOST: f32 = 3.;
/// How bright the sky is through a window, and through the ceiling that isn't there.
const WINDOW: f32 = 1.9;
const ABOVE: f32 = 1.5;
/// How bright an ordinary lamp is.
const LAMP: f32 = 2.6;

/// Into how many directions to look from each point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Care {
    pub sky: u32,
    pub lamps: u32,
    pub again: u32,
}

impl Care {
    pub const QUICK: Self = Self { sky: 24, lamps: 8, again: 12 };
    pub const GOOD: Self = Self { sky: 160, lamps: 48, again: 96 };
}

/// Light on all faces, each as a root to keep the dark parts fine: three pictures with red, green and blue. The first is the
/// day, the others are the lamps of each face in their order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Picture {
    pub size: [u32; 2],
    pub layers: [Vec<[u8; 3]>; 3],
}

#[derive(Clone, Copy)]
struct Spot {
    at: Vec3A,
    normal: Vec3A,
}

/// The points of one face, with the ones around it.
struct Sheet {
    wide: usize,
    /// Whether it is in a room.
    inside: bool,
    spots: Vec<Option<Spot>>,
}

#[derive(Clone, Copy, Default)]
struct Lit {
    day: Vec3A,
    lamps: [f32; LAMPS],
}

/// Two numbers from 0 to 1 that are different for each point, and spread evenly from one try to the next.
fn spread(seed: u32, index: u32) -> [f32; 2] {
    let hash = |mut value: u32| {
        value = (value ^ (value >> 16)).wrapping_mul(0x045d_9f3b);
        value = (value ^ (value >> 16)).wrapping_mul(0x045d_9f3b);
        (value ^ (value >> 16)) as f32 / u32::MAX as f32
    };
    let start = [hash(seed.wrapping_mul(2).wrapping_add(1)), hash(seed.wrapping_mul(2).wrapping_add(0x9e37_79b9))];
    [(start[0] + index as f32 * 0.754_877_7).fract(), (start[1] + index as f32 * 0.569_840_3).fract()]
}

fn beside(normal: Vec3A) -> [Vec3A; 2] {
    let one = normal.any_orthonormal_vector();
    [one, normal.cross(one)]
}

/// More of them close to the normal, as light from there counts more.
fn upwards(normal: Vec3A, [a, b]: [f32; 2]) -> Vec3A {
    let [right, up] = beside(normal);
    let (sin, cos) = (a * std::f32::consts::TAU).sin_cos();
    let far = b.sqrt();
    (right * (cos * far) + up * (sin * far) + normal * (1. - b).max(0.).sqrt()).normalize()
}

struct Scene<'a> {
    model: &'a Model,
    rays: Rays,
    /// The colour that each paint throws back.
    paints: Vec<Vec3A>,
    sheets: Vec<Sheet>,
}

impl Model {
    /// Works out the light of the day and of every lamp, and which lamps each face gets light from.
    pub fn shine(&mut self, home: &Home, care: Care) -> Picture {
        let paints = self.paints.iter().map(|name| home.paints.get(name).map_or(Vec3A::splat(0.6), mean)).collect();
        let corner = |index: u32| Vec3A::from(self.corners[index as usize].at);
        let solid = (0..self.clear_from).filter(|&index| {
            let face = &self.faces[self.corners[self.triangles[index][0] as usize].face as usize];
            // What is very narrow, such as the edge of a spotlight, would only leave a spot where it touches something.
            let wide = face.size.min_element() > 0.02;
            wide && face.shines.is_none() && !matches!(face.kind, FaceKind::Joint | FaceKind::Lintel { .. })
        });
        let rays = Rays::new(&solid.map(|index| (self.triangles[index].map(corner), index as u32)).collect::<Vec<_>>());
        let sheets = self.sheets(home);
        let lamps = {
            let scene = Scene { model: self, rays, paints, sheets };
            let lamps = (0..self.faces.len()).into_par_iter().map(|face| scene.strongest(face)).collect::<Vec<_>>();
            (lamps, scene.rays, scene.paints, scene.sheets)
        };
        let (lamps, rays, paints, sheets) = lamps;
        for (face, lamps) in self.faces.iter_mut().zip(lamps) {
            face.lamps = lamps;
        }
        let scene = Scene { model: self, rays, paints, sheets };
        let all = |lit: &(dyn Fn(usize, usize, &Spot) -> Option<Lit> + Sync)| -> Vec<Vec<Lit>> {
            (0..self.faces.len()).into_par_iter().map(|face| scene.face(face, lit)).collect()
        };
        let first = all(&|face, seed, spot| scene.straight(face, seed as u32, spot, care));
        let second = all(&|face, seed, spot| Some(scene.again(&first, face, seed as u32, spot, care)));
        let mut picture = Picture { size: self.picture, ..Picture::default() };
        let count = (self.picture[0] * self.picture[1]) as usize;
        picture.layers = std::array::from_fn(|_| vec![[0; 3]; count]);
        for (index, (first, second)) in first.iter().zip(&second).enumerate() {
            let face = &self.faces[index];
            let wide = face.points[0] as usize + 2;
            for (point, (one, two)) in first.iter().zip(second).enumerate() {
                let (x, y) = (point % wide, point / wide);
                let at = (face.spot[1] as usize - 1 + y) * self.picture[0] as usize + face.spot[0] as usize - 1 + x;
                let day = one.day + two.day;
                picture.layers[0][at] = [day.x, day.y, day.z].map(packed);
                let lamp = |index: usize| packed(one.lamps[index] + two.lamps[index]);
                picture.layers[1][at] = [lamp(0), lamp(1), lamp(2)];
                picture.layers[2][at] = [lamp(3), lamp(4), lamp(5)];
            }
        }
        picture
    }

    /// Where the points of each face are, and which way it looks there.
    fn sheets(&self, home: &Home) -> Vec<Sheet> {
        let rooms =
            |floor: &crate::Floor| Area::new(floor.rooms.iter().filter(|room| !room.outside).map(|room| &room.corners));
        let rooms = home.floors.iter().map(rooms).collect::<Vec<_>>();
        let mut triangles = vec![Vec::new(); self.faces.len()];
        for triangle in &self.triangles {
            triangles[self.corners[triangle[0] as usize].face as usize].push(*triangle);
        }
        let sheet = |(face, triangles): (&crate::Face, Vec<[u32; 3]>)| {
            if face.points[0] == 0 {
                return Sheet { wide: 0, inside: false, spots: Vec::new() };
            }
            let [wide, tall] = face.points.map(|points| points as usize + 2);
            let mut found = vec![(f32::MAX, None); wide * tall];
            for triangle in triangles {
                let corners = triangle.map(|index| self.corners[index as usize]);
                let on = corners.map(|corner| {
                    let light = Vec2::new(f32::from(corner.light[0]), f32::from(corner.light[1])) / 16.;
                    light - Vec2::new(face.spot[0] as f32 - 1., face.spot[1] as f32 - 1.)
                });
                let low = (on[0].min(on[1]).min(on[2]) - 1.6).max(Vec2::ZERO);
                let high = on[0].max(on[1]).max(on[2]) + 1.6;
                for y in low.y as usize..(high.y.ceil() as usize).min(tall) {
                    for x in low.x as usize..(high.x.ceil() as usize).min(wide) {
                        let point = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                        let (share, far) = closest(point, on);
                        if far > 1.5 || far >= found[y * wide + x].0 {
                            continue;
                        }
                        let mix = |value: [Vec3; 3]| {
                            Vec3A::from(value[0] * share[0] + value[1] * share[1] + value[2] * share[2])
                        };
                        let normals = corners.map(|corner| {
                            let [x, y, z, _] = corner.normal.map(f32::from);
                            Vec3::new(x, y, z)
                        });
                        let at = mix(corners.map(|corner| corner.at));
                        // A little away from the edges, so that rays don't slip into the wall beside them.
                        let middle = Vec3A::from(corners.iter().map(|corner| corner.at).sum::<Vec3>() / 3.);
                        let at = at + (middle - at).normalize_or_zero() * (middle - at).length().min(0.002);
                        let normal = mix(normals).normalize_or(Vec3A::Z);
                        found[y * wide + x] = (far, Some(Spot { at: at + normal * 0.001, normal }));
                    }
                }
            }
            let spots = found.into_iter().map(|(_, spot)| spot).collect::<Vec<_>>();
            let piece = &self.pieces[usize::from(face.piece)];
            let known = spots.iter().flatten().collect::<Vec<_>>();
            let inside = !matches!(piece.kind, PieceKind::Ground | PieceKind::Roof)
                && known.get(known.len() / 2).is_some_and(|spot| {
                    // A sliding door or the frame of a window is within the wall, a little away from the room it looks at.
                    [0.02, 0.12, 0.3].iter().any(|far| {
                        let at = spot.at + spot.normal * *far;
                        rooms[piece.floor].contains([f64::from(at.x), f64::from(at.y)])
                    })
                });
            Sheet { wide, inside, spots }
        };
        self.faces.par_iter().zip(triangles).map(sheet).collect()
    }
}

/// The point of a triangle that is closest to another one, as shares of its corners, and how far away that is.
fn closest(point: Vec2, [a, b, c]: [Vec2; 3]) -> ([f32; 3], f32) {
    let whole = (b - a).perp_dot(c - a);
    let shares =
        [(c - b).perp_dot(point - b) / whole, (a - c).perp_dot(point - c) / whole, (b - a).perp_dot(point - a) / whole];
    if whole.abs() > 1e-9 && shares.iter().all(|share| *share >= 0.) {
        return (shares, 0.);
    }
    let corners = [a, b, c];
    let edge = |index: usize| {
        let (from, to) = (corners[index], corners[(index + 1) % 3]);
        let way = to - from;
        let share = ((point - from).dot(way) / way.length_squared().max(1e-12)).clamp(0., 1.);
        let mut shares = [0.; 3];
        shares[index] = 1. - share;
        shares[(index + 1) % 3] = share;
        (shares, point.distance(from + way * share))
    };
    [edge(0), edge(1), edge(2)].into_iter().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or(([1., 0., 0.], f32::MAX))
}

fn packed(light: f32) -> u8 {
    ((light / MOST).clamp(0., 1.).sqrt() * 255.).round() as u8
}

/// The colour as light sees it.
fn mean(paint: &crate::Paint) -> Vec3A {
    let linear = |hex: &str| {
        let value = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0x99_99_99);
        let part = |shift: u32| (((value >> shift) & 255) as f32 / 255.).powf(2.2);
        Vec3A::new(part(16), part(8), part(0))
    };
    let first = linear(&paint.colour);
    paint.second.as_deref().map_or(first, |second| first.lerp(linear(second), 0.15)) * (1. - paint.clear)
}

impl Scene<'_> {
    /// What one lamp gives to a point, by a few of the ways to it.
    fn lamp(&self, light: &Light, spot: &Spot, seed: u32, tries: u32) -> f32 {
        let count = light.bulbs.len() as u32;
        let sum = (0..tries).map(|index| {
            let bulb = Vec3A::from(light.bulbs[(index % count) as usize]);
            let to = bulb - spot.at;
            let far = to.length();
            if far > 9. || to.dot(spot.normal) < -light.radius {
                return 0.;
            }
            let [a, b] = spread(seed, index);
            let [right, up] = beside(to / far);
            let (sin, cos) = (a * std::f32::consts::TAU).sin_cos();
            let on_it = bulb + (right * cos + up * sin) * (b.sqrt() * light.radius);
            let to = on_it - spot.at;
            let far = to.length();
            let direction = to / far;
            let flat = direction.dot(spot.normal);
            // A spotlight shines in a cone, all others evenly to all sides.
            let shape = if light.down { direction.z.max(0.).powi(3) * 5. } else { 1. };
            if flat <= 0. || shape < 0.001 || self.rays.blocked(spot.at, direction, far - 0.012) {
                return 0.;
            }
            flat * shape / (far * far).max(0.02)
        });
        sum.sum::<f32>() / tries as f32 * LAMP * light.strength
    }

    /// The lamps that a face gets the most light from, also when that comes from another face.
    fn strongest(&self, face: usize) -> [Option<u8>; LAMPS] {
        let sheet = &self.sheets[face];
        let points = sheet.spots.iter().flatten().collect::<Vec<_>>();
        let mut sums = vec![0_f32; self.model.lights.len()];
        let tries = points.len().min(24);
        for index in 0..tries {
            let spot = points[index * points.len() / tries];
            for (light, sum) in self.model.lights.iter().zip(&mut sums) {
                *sum = sum.max(self.lamp(light, spot, index as u32, 4));
            }
            for ray in 0..8 {
                let direction = upwards(spot.normal, spread(index as u32 + 77, ray));
                let Some(hit) = self.rays.hit(spot.at, direction, 12.).filter(|hit| hit.front) else { continue };
                let corners = self.model.triangles[hit.id as usize]
                    .map(|index| Vec3A::from(self.model.corners[index as usize].at));
                let normal = (corners[1] - corners[0]).cross(corners[2] - corners[0]).normalize_or(Vec3A::Z);
                let there = Spot { at: spot.at + direction * hit.far + normal * 0.002, normal };
                for (light, sum) in self.model.lights.iter().zip(&mut sums) {
                    *sum = sum.max(self.lamp(light, &there, ray, 2) * 0.12);
                }
            }
        }
        let mut order = (0..sums.len()).filter(|&lamp| sums[lamp] > 0.004).collect::<Vec<_>>();
        order.sort_by(|a, b| sums[*b].total_cmp(&sums[*a]));
        std::array::from_fn(|index| order.get(index).map(|lamp| *lamp as u8))
    }

    /// Works something out for all points of a face, fills in those that are inside something else, and smooths the rest.
    fn face(&self, face: usize, lit: &(dyn Fn(usize, usize, &Spot) -> Option<Lit> + Sync)) -> Vec<Lit> {
        let sheet = &self.sheets[face];
        let seed = face.wrapping_mul(7919);
        let point =
            |(index, spot): (usize, &Option<Spot>)| spot.as_ref().and_then(|spot| lit(face, seed + index, spot));
        let mut found = sheet.spots.par_iter().enumerate().with_min_len(256).map(point).collect::<Vec<_>>();
        let wide = sheet.wide;
        // From their edges to their middle, as one may see them after all when what is in front of them is cut off.
        let mut open = (0..found.len()).filter(|&index| found[index].is_none()).collect::<Vec<_>>();
        while !open.is_empty() {
            let filled = open.iter().filter_map(|&index| Some((index, average(&found, wide, index, |_| 1.)?)));
            let filled = filled.collect::<Vec<_>>();
            if filled.is_empty() {
                break;
            }
            for (index, lit) in filled {
                found[index] = Some(lit);
            }
            open.retain(|&index| found[index].is_none());
        }
        for _ in 0..2 {
            let before = found.clone();
            for index in 0..found.len() {
                let Some(here) = before[index] else { continue };
                // Points that are very different belong to the other side of a shadow.
                let weight = |there: &Lit| {
                    let lamps = here.lamps.iter().zip(there.lamps).map(|(a, b)| (a - b).abs()).fold(0., f32::max);
                    let far = (here.day - there.day).abs().max_element().max(lamps);
                    (-far * far * 60.).exp()
                };
                found[index] = average(&before, wide, index, weight);
            }
        }
        found.into_iter().map(Option::unwrap_or_default).collect()
    }

    /// The light that comes to a point without touching anything before.
    fn straight(&self, face: usize, seed: u32, spot: &Spot, care: Care) -> Option<Lit> {
        let mut lit = Lit::default();
        let mut hidden = 0;
        // Outside there is so much more of the sky that it has to be darker.
        let inside = self.sheets[face].inside;
        let open = if inside { WINDOW } else { 1.05 };
        let floor = self.model.pieces[usize::from(self.model.faces[face].piece)].floor;
        for ray in 0..care.sky {
            let direction = upwards(spot.normal, spread(seed, ray));
            let sky = 0.75 + 0.25 * direction.z.max(0.);
            match self.rays.hit(spot.at, direction, 60.) {
                None if direction.z > -0.05 => lit.day += Vec3A::new(0.97, 0.99, 1.03) * (sky * open),
                None => lit.day += Vec3A::new(0.9, 1., 0.8) * 0.25,
                // One looks into a room from above, when there is nothing left of the floors above it.
                Some(hit) if inside && self.is_above(hit.id, hit.front, floor) => lit.day += Vec3A::splat(sky * ABOVE),
                Some(hit) if !hit.front => hidden += 1,
                Some(_) => {}
            }
        }
        // Most of what is around it is the inside of something, or there is no way out to any light.
        let closed = lit.day == Vec3A::ZERO && hidden * 10 > care.sky;
        if closed || hidden * 5 > care.sky * 2 {
            return None;
        }
        lit.day /= care.sky as f32;
        for (index, lamp) in self.model.faces[face].lamps.iter().enumerate() {
            if let Some(lamp) = lamp {
                lit.lamps[index] = self.lamp(&self.model.lights[usize::from(*lamp)], spot, seed, care.lamps);
            }
        }
        Some(lit)
    }

    fn is_above(&self, triangle: u32, front: bool, floor: usize) -> bool {
        let face =
            &self.model.faces[self.model.corners[self.model.triangles[triangle as usize][0] as usize].face as usize];
        let piece = &self.model.pieces[usize::from(face.piece)];
        let ceiling = face.kind == FaceKind::Ceiling || piece.kind == PieceKind::Hanging;
        front && ceiling || piece.floor > floor
    }

    /// The light that something else throws back to a point.
    fn again(&self, before: &[Vec<Lit>], face: usize, seed: u32, spot: &Spot, care: Care) -> Lit {
        let mut lit = Lit::default();
        let lamps = &self.model.faces[face].lamps;
        for ray in 0..care.again {
            let direction = upwards(spot.normal, spread(seed ^ 0x5bd1_e995, ray));
            let Some(hit) = self.rays.hit(spot.at, direction, 60.).filter(|hit| hit.front) else { continue };
            let corners = self.model.triangles[hit.id as usize].map(|index| self.model.corners[index as usize]);
            let there = corners[0].face as usize;
            let known = &self.model.faces[there];
            if known.points[0] == 0 {
                continue;
            }
            let colour = self.paints[usize::from(known.paint)];
            let grey = (colour.x + colour.y + colour.z) / 3.;
            // After it bounced off several things, light has less of the colour of each of them.
            let colour = colour.lerp(Vec3A::splat(grey), 0.6);
            let share = [1. - hit.share[0] - hit.share[1], hit.share[0], hit.share[1]];
            let place = |axis: usize| {
                let light =
                    corners.iter().zip(share).map(|(corner, share)| f32::from(corner.light[axis]) * share).sum::<f32>()
                        / 16.;
                (light - (known.spot[axis] as f32 - 1.)).clamp(0., known.points[axis] as f32 + 1.) as usize
            };
            let source = before[there][place(1) * (known.points[0] as usize + 2) + place(0)];
            lit.day += source.day * colour;
            for (index, lamp) in lamps.iter().enumerate().filter(|(_, lamp)| lamp.is_some()) {
                if let Some(same) = known.lamps.iter().position(|other| other == lamp) {
                    // Right next to a bulb it is so bright that a single way there would leave a white dot.
                    lit.lamps[index] += source.lamps[same].min(1.5) * grey;
                }
            }
        }
        // What bounces more often is about as much as the first time again, only weaker.
        // A ceiling only gets light that way, and there it goes back and forth between it and the floor.
        let more = if self.model.faces[face].kind == FaceKind::Ceiling { 1.8 } else { 1. };
        let part = 1.45 * more / care.again as f32;
        lit.day *= part;
        lit.lamps = lit.lamps.map(|lamp| lamp * part);
        lit
    }
}

fn average(points: &[Option<Lit>], wide: usize, index: usize, weight: impl Fn(&Lit) -> f32) -> Option<Lit> {
    let (x, y) = ((index % wide) as isize, (index / wide) as isize);
    let mut sum = Lit::default();
    let mut all = 0.;
    for (dx, dy) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))) {
        let (x, y) = (x + dx, y + dy);
        if x < 0 || y < 0 || x >= wide as isize {
            continue;
        }
        let Some(there) = points.get(y as usize * wide + x as usize).copied().flatten() else { continue };
        let weight = weight(&there) * if dx == 0 && dy == 0 { 2. } else { 1. };
        sum.day += there.day * weight;
        for (sum, lamp) in sum.lamps.iter_mut().zip(there.lamps) {
            *sum += lamp * weight;
        }
        all += weight;
    }
    (all > 0.).then(|| Lit { day: sum.day / all, lamps: sum.lamps.map(|lamp| lamp / all) })
}
