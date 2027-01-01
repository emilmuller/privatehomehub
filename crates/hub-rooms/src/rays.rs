//! Finds what a ray of light hits.

use glam::Vec3A;

const LEAF: usize = 4;
const BINS: usize = 12;

#[derive(Debug, Clone, Copy)]
struct Node {
    low: Vec3A,
    high: Vec3A,
    /// The first triangle of a leaf, or the second child. The first child comes right after its parent.
    next: u32,
    count: u32,
}

#[derive(Debug, Clone, Copy)]
struct Triangle {
    a: Vec3A,
    ab: Vec3A,
    ac: Vec3A,
    id: u32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Hit {
    pub far: f32,
    /// Which triangle, as they were given.
    pub id: u32,
    /// How close it is to the second and third corner.
    pub share: [f32; 2],
    /// Whether it is seen from its front.
    pub front: bool,
}

pub(crate) struct Rays {
    nodes: Vec<Node>,
    triangles: Vec<Triangle>,
}

struct Part {
    low: Vec3A,
    high: Vec3A,
    middle: Vec3A,
    index: usize,
}

fn half_size(low: Vec3A, high: Vec3A) -> f32 {
    let size = (high - low).max(Vec3A::ZERO);
    size.x * size.y + size.y * size.z + size.z * size.x
}

impl Rays {
    pub fn new(corners: &[([Vec3A; 3], u32)]) -> Self {
        let mut parts = corners.iter().enumerate().map(|(index, ([a, b, c], _))| {
            let (low, high) = (a.min(*b).min(*c), a.max(*b).max(*c));
            Part { low, high, middle: (low + high) / 2., index }
        });
        let mut parts = parts.by_ref().collect::<Vec<_>>();
        let mut nodes = Vec::with_capacity(corners.len() / 2 + 1);
        if !parts.is_empty() {
            build(&mut nodes, &mut parts, 0);
        }
        let triangle = |part: &Part| {
            let ([a, b, c], id) = corners[part.index];
            Triangle { a, ab: b - a, ac: c - a, id }
        };
        Self { nodes, triangles: parts.iter().map(triangle).collect() }
    }

    /// The closest triangle on the way.
    pub fn hit(&self, from: Vec3A, direction: Vec3A, most: f32) -> Option<Hit> {
        self.walk::<false>(from, direction, most)
    }

    pub fn blocked(&self, from: Vec3A, direction: Vec3A, most: f32) -> bool {
        self.walk::<true>(from, direction, most).is_some()
    }

    fn walk<const ANY: bool>(&self, from: Vec3A, direction: Vec3A, most: f32) -> Option<Hit> {
        if self.nodes.is_empty() {
            return None;
        }
        let inverse = direction.recip();
        let mut best: Option<Hit> = None;
        let mut far = most;
        let mut stack = [0_u32; 64];
        let (mut depth, mut index) = (0, 0_usize);
        loop {
            let node = &self.nodes[index];
            if node.count > 0 {
                let first = node.next as usize;
                for triangle in &self.triangles[first..first + node.count as usize] {
                    if let Some(hit) = triangle.hit(from, direction, far) {
                        if ANY {
                            return Some(hit);
                        }
                        far = hit.far;
                        best = Some(hit);
                    }
                }
            } else {
                let (mut near, mut other) = (index + 1, node.next as usize);
                let mut to_near = self.nodes[near].enters(from, inverse, far);
                let mut to_other = self.nodes[other].enters(from, inverse, far);
                if to_other < to_near {
                    std::mem::swap(&mut near, &mut other);
                    std::mem::swap(&mut to_near, &mut to_other);
                }
                if to_near < f32::MAX {
                    if to_other < f32::MAX && depth < stack.len() {
                        stack[depth] = other as u32;
                        depth += 1;
                    }
                    index = near;
                    continue;
                }
            }
            if depth == 0 {
                return best;
            }
            depth -= 1;
            index = stack[depth] as usize;
        }
    }
}

impl Node {
    fn enters(&self, from: Vec3A, inverse: Vec3A, far: f32) -> f32 {
        let (one, two) = ((self.low - from) * inverse, (self.high - from) * inverse);
        let start = one.min(two).max_element().max(0.);
        let end = one.max(two).min_element().min(far);
        if start <= end { start } else { f32::MAX }
    }
}

impl Triangle {
    fn hit(&self, from: Vec3A, direction: Vec3A, most: f32) -> Option<Hit> {
        let across = direction.cross(self.ac);
        let turn = self.ab.dot(across);
        if turn.abs() < 1e-12 {
            return None;
        }
        let inverse = 1. / turn;
        let to = from - self.a;
        let b = to.dot(across) * inverse;
        if !(-1e-6..=1. + 1e-6).contains(&b) {
            return None;
        }
        let up = to.cross(self.ab);
        let c = direction.dot(up) * inverse;
        if c < -1e-6 || b + c > 1. + 1e-6 {
            return None;
        }
        let far = self.ac.dot(up) * inverse;
        (far > 1e-5 && far < most).then_some(Hit { far, id: self.id, share: [b, c], front: turn > 0. })
    }
}

fn build(nodes: &mut Vec<Node>, parts: &mut [Part], first: usize) {
    let low = parts.iter().fold(Vec3A::MAX, |low, part| low.min(part.low));
    let high = parts.iter().fold(Vec3A::MIN, |high, part| high.max(part.high));
    let index = nodes.len();
    nodes.push(Node { low, high, next: first as u32, count: parts.len() as u32 });
    if parts.len() <= LEAF {
        return;
    }
    let from = parts.iter().fold(Vec3A::MAX, |low, part| low.min(part.middle));
    let to = parts.iter().fold(Vec3A::MIN, |high, part| high.max(part.middle));
    let mut best = (f32::MAX, 0, 0);
    for axis in 0..3 {
        let wide = to[axis] - from[axis];
        if wide < 1e-6 {
            continue;
        }
        let mut bins = [(Vec3A::MAX, Vec3A::MIN, 0_usize); BINS];
        for part in parts.iter() {
            let bin = bin(part, axis, from[axis], wide);
            bins[bin] = (bins[bin].0.min(part.low), bins[bin].1.max(part.high), bins[bin].2 + 1);
        }
        for split in 1..BINS {
            let side = |bins: &[(Vec3A, Vec3A, usize)]| {
                let all = bins.iter().fold((Vec3A::MAX, Vec3A::MIN, 0), |a, b| (a.0.min(b.0), a.1.max(b.1), a.2 + b.2));
                if all.2 == 0 { f32::MAX / 4. } else { half_size(all.0, all.1) * all.2 as f32 }
            };
            let cost = side(&bins[..split]) + side(&bins[split..]);
            if cost < best.0 {
                best = (cost, axis, split);
            }
        }
    }
    let (_, axis, split) = best;
    let mut middle = 0;
    if best.0 < f32::MAX / 4. {
        let wide = to[axis] - from[axis];
        for index in 0..parts.len() {
            if bin(&parts[index], axis, from[axis], wide) < split {
                parts.swap(index, middle);
                middle += 1;
            }
        }
    }
    if middle == 0 || middle == parts.len() {
        middle = parts.len() / 2;
    }
    let (left, right) = parts.split_at_mut(middle);
    build(nodes, left, first);
    let second = nodes.len() as u32;
    build(nodes, right, first + middle);
    nodes[index].next = second;
    nodes[index].count = 0;
}

fn bin(part: &Part, axis: usize, from: f32, wide: f32) -> usize {
    (((part.middle[axis] - from) / wide * BINS as f32) as usize).min(BINS - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_closest_of_many() {
        let sheet = |z: f32, id: u32| ([Vec3A::new(-1., -1., z), Vec3A::new(3., -1., z), Vec3A::new(-1., 3., z)], id);
        let rays = Rays::new(&(0..50).map(|index| sheet(index as f32, index)).collect::<Vec<_>>());
        let up = rays.hit(Vec3A::new(0., 0., 9.5), Vec3A::Z, 100.).expect("there are more above");
        assert_eq!((up.id, up.front), (10, false));
        let down = rays.hit(Vec3A::new(0., 0., 9.5), Vec3A::NEG_Z, 100.).expect("there are more below");
        assert_eq!((down.id, down.front), (9, true));
        assert!(!rays.blocked(Vec3A::new(0., 0., 9.5), Vec3A::Z, 0.4));
        assert!(rays.hit(Vec3A::new(5., 5., 0.), Vec3A::Z, 100.).is_none());
    }
}
