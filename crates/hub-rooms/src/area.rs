//! Areas seen from above, and what is left when one takes one away from the other.

use i_overlay::{
    core::{fill_rule::FillRule, overlay_rule::OverlayRule},
    float::single::SingleFloatOverlay,
};
use i_triangle::float::triangulatable::Triangulatable;

pub(crate) type Point = [f64; 2];

/// Shapes that don't overlap. The first line of each goes around it against the clock, the others around its holes.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Area(pub Vec<Vec<Vec<Point>>>);

impl Area {
    pub fn new<'a>(outlines: impl IntoIterator<Item = &'a Vec<glam::Vec2>>) -> Self {
        outlines.into_iter().fold(Self::default(), |all, outline| {
            let line = outline.iter().map(|corner| [round(corner.x), round(corner.y)]).collect();
            all.or(&Self(vec![vec![line]]))
        })
    }

    pub fn of(points: Vec<Point>) -> Self {
        Self(vec![vec![points]]).or(&Self::default())
    }

    /// Everything on one side of a line: where `a * x + b * y + c` is below 0.
    pub fn half([a, b, c]: [f64; 3]) -> Self {
        const FAR: f64 = 500.;
        let length = a.hypot(b);
        // Also when the line is so far away that all of it is on one side, as below a roof that is nearly flat
        if length * FAR <= c.abs() {
            let all = vec![[-FAR, -FAR], [FAR, -FAR], [FAR, FAR], [-FAR, FAR]];
            return if c < 0. { Self::of(all) } else { Self::default() };
        }
        let (a, b, c) = (a / length, b / length, c / length);
        let (foot, along) = ([-a * c, -b * c], [-b, a]);
        let point = |s: f64, d: f64| [foot[0] + along[0] * s - a * d, foot[1] + along[1] * s - b * d];
        Self::of(vec![point(-FAR, 0.), point(FAR, 0.), point(FAR, FAR), point(-FAR, FAR)])
    }

    fn with(&self, other: &Self, rule: OverlayRule) -> Self {
        Self(self.0.overlay(&other.0, rule, FillRule::NonZero))
    }

    pub fn or(&self, other: &Self) -> Self {
        self.with(other, OverlayRule::Union)
    }

    pub fn and(&self, other: &Self) -> Self {
        self.with(other, OverlayRule::Intersect)
    }

    pub fn without(&self, other: &Self) -> Self {
        self.with(other, OverlayRule::Difference)
    }

    /// A little larger on all sides, so that it overlaps with what is next to it.
    pub fn wider(&self, far: f64) -> Self {
        let moved = |[x, y]: [f64; 2]| {
            let line = |line: &Vec<Point>| line.iter().map(|point| [point[0] + x, point[1] + y]).collect();
            Self(self.0.iter().map(|shape| shape.iter().map(line).collect()).collect())
        };
        let corners = [[far, far], [-far, far], [-far, -far], [far, -far]];
        corners.into_iter().fold(self.clone(), |all, corner| all.or(&moved(corner)))
    }

    pub fn is_empty(&self) -> bool {
        self.size() < 1e-5
    }

    pub fn size(&self) -> f64 {
        self.lines().map(|line| edges(line).map(|(a, b)| (a[0] * b[1] - b[0] * a[1]) / 2.).sum::<f64>()).sum()
    }

    pub fn lines(&self) -> impl Iterator<Item = &Vec<Point>> {
        self.0.iter().flatten()
    }

    pub fn contains(&self, point: Point) -> bool {
        self.lines().flat_map(|line| edges(line)).filter(|(a, b)| crosses(*a, *b, point)).count() % 2 == 1
    }

    /// How far a point is from it, or 0 inside.
    pub fn far(&self, point: Point) -> f64 {
        if self.contains(point) {
            return 0.;
        }
        let sides = self.lines().flat_map(|line| edges(line));
        sides.map(|(a, b)| distance(point, a, b)).fold(f64::MAX, f64::min)
    }

    pub fn convex(&self) -> Vec<Self> {
        let pieces = self.0.iter().flat_map(|shape| shape.triangulate().into_delaunay().to_convex_polygons());
        pieces.map(Self::of).filter(|piece| !piece.is_empty()).collect()
    }

    /// Its triangles, against the clock.
    pub fn triangles(&self) -> Vec<[Point; 3]> {
        self.0
            .iter()
            .flat_map(|shape| {
                let mesh = shape.triangulate().into_delaunay().to_triangulation::<u32>();
                let corner = |index: u32| mesh.points[index as usize];
                mesh.indices.as_chunks::<3>().0.iter().map(|triangle| triangle.map(corner)).collect::<Vec<_>>()
            })
            .map(|[a, b, c]| {
                let turn = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
                if turn < 0. { [a, c, b] } else { [a, b, c] }
            })
            .collect()
    }

    /// How far it is from a point in a direction to where this area ends.
    pub fn ends(&self, from: Point, direction: Point) -> Option<f64> {
        let hits = self.lines().flat_map(|line| edges(line)).filter_map(|(a, b)| {
            let (edge, to) = (sub(b, a), sub(a, from));
            let turn = direction[0] * edge[1] - direction[1] * edge[0];
            if turn.abs() < 1e-9 {
                return None;
            }
            let far = (to[0] * edge[1] - to[1] * edge[0]) / turn;
            let along = (to[0] * direction[1] - to[1] * direction[0]) / turn;
            (far > 1e-4 && (-1e-6..=1. + 1e-6).contains(&along)).then_some(far)
        });
        hits.min_by(f64::total_cmp)
    }
}

/// To a tenth of a millimetre, so that corners which should be the same are.
fn round(value: f32) -> f64 {
    (f64::from(value) * 1e4).round() / 1e4
}

fn crosses(a: Point, b: Point, point: Point) -> bool {
    (a[1] > point[1]) != (b[1] > point[1]) && point[0] < (b[0] - a[0]) * (point[1] - a[1]) / (b[1] - a[1]) + a[0]
}

pub(crate) fn edges(line: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    line.iter().enumerate().map(|(index, &a)| (a, line[(index + 1) % line.len()]))
}

pub(crate) fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

pub(crate) fn along(a: Point, direction: Point, far: f64) -> Point {
    [a[0] + direction[0] * far, a[1] + direction[1] * far]
}

pub(crate) fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

/// The direction and length from one point to another.
pub(crate) fn way(a: Point, b: Point) -> (Point, f64) {
    let far = sub(b, a);
    let length = far[0].hypot(far[1]);
    ([far[0] / length.max(1e-12), far[1] / length.max(1e-12)], length)
}

/// How far a point is from the line between two others.
pub(crate) fn distance(point: Point, a: Point, b: Point) -> f64 {
    let (direction, length) = way(a, b);
    let foot = along(a, direction, dot(sub(point, a), direction).clamp(0., length));
    way(point, foot).1
}
