//! The round edge of a pane as triangles that show another place of a picture, for whoever can draw a picture on
//! triangles but has no shader. Between two of them everything changes evenly, and there are enough that nobody sees it.

use crate::Edge;

/// Lengths are from the upper left corner of the pane, in pixels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub points: Vec<[f32; 2]>,
    /// What each point shows: a place on the picture, from 0 to 1. The picture is as large as the pane.
    pub shows: Vec<[f32; 2]>,
    pub triangles: Vec<[u16; 3]>,
}

/// How many steps there are from the outside to the inside, and around each corner.
const ROWS: usize = 18;
const TURNS: usize = 18;
/// How far it stands out over the pane, whose shape is cut out of it. The edge of a triangle is not smooth.
const OVER: f32 = 4.;

impl Mesh {
    /// The edge of a pane with corners this round, in glass that slows down light by `index`.
    ///
    /// Where the round part is wider than the corners are round, it goes around them in a wider curve, as in the shader.
    pub fn of([width, height]: [f32; 2], radius: f32, edge: &Edge, index: f32) -> Self {
        let sharper = radius;
        let radius = radius.max(edge.width).min(width / 2.).min(height / 2.);
        // The corners of the pane stand out over that curve.
        let over = OVER + (radius - sharper).max(0.) * (std::f32::consts::SQRT_2 - 1.);
        let mut mesh = Self::default();
        let far = |x: f32, whole: f32| if x > 0. { whole - radius } else { radius };
        for quarter in 0..4 {
            // Along the straight sides nothing changes but the place, so those have points only at both ends.
            for turn in 0..=TURNS {
                let angle = (quarter as f32 + turn as f32 / TURNS as f32) * std::f32::consts::FRAC_PI_2;
                let (down, right) = angle.sin_cos();
                let middle = (quarter as f32 + 0.5) * std::f32::consts::FRAC_PI_2;
                let (x, y) = (far(middle.cos(), width), far(middle.sin(), height));
                for row in 0..=ROWS {
                    // The outside is the steepest, so there are more steps there.
                    let inward = match row {
                        0 => -over,
                        _ => edge.width * ((row - 1) as f32 / (ROWS - 1) as f32).powi(2),
                    };
                    let place = radius - inward;
                    let from = place - edge.bend(inward.max(0.), index);
                    mesh.points.push([x + place * right, y + place * down]);
                    mesh.shows
                        .push([(x + from * right) / width, (y + from * down) / height].map(|at| at.clamp(0., 1.)));
                }
            }
        }
        let around = 4 * (TURNS + 1);
        let point = |turn: usize, row: usize| ((turn % around) * (ROWS + 1) + row) as u16;
        for turn in 0..around {
            for row in 0..ROWS {
                let [a, b] = [point(turn, row), point(turn + 1, row)];
                let [c, d] = [point(turn, row + 1), point(turn + 1, row + 1)];
                mesh.triangles.extend([[a, b, c], [b, d, c]]);
            }
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::INDEX;

    #[test]
    fn the_edge_of_a_window_bends_as_the_shader_does() {
        let edge = Edge { width: 39., height: 15., base: 75., ..Edge::default() };
        let (width, height, radius) = (900., 600., 30.);
        let mesh = Mesh::of([width, height], radius, &edge, INDEX);
        assert_eq!(mesh.points.len(), mesh.shows.len());
        assert!(mesh.triangles.iter().flatten().all(|point| usize::from(*point) < mesh.points.len()));
        for (at, shows) in mesh.points.iter().zip(&mesh.shows) {
            // In the middle of the upper side only what is up and down moves, and nothing comes from outside.
            let shown = [shows[0] * width, shows[1] * height];
            assert!((0. ..=width).contains(&shown[0]) && (0. ..=height).contains(&shown[1]), "{at:?} shows {shown:?}");
            if at[1] >= 0. && at[1] < edge.width && (edge.width..=width - edge.width).contains(&at[0]) {
                let moved = shown[1] - at[1];
                assert!((moved - edge.bend(at[1], INDEX)).abs() < 0.01, "{at:?} is moved by {moved}");
                assert!((shown[0] - at[0]).abs() < 0.01);
            }
        }
    }
}
