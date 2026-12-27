//! Snow: six layers of squares that move through the picture, with a flake in most of them.

/// What `shown.wgsl` calls `Layer`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Layer {
    first: [f32; 2],
    gone: [f32; 2],
    across: f32,
    before: f32,
    many: f32,
    near: f32,
}

pub(crate) const LAYERS: usize = 6;

/// How many squares a layer goes on for before it repeats itself. The numbers for the graphics card stay small, so that
/// the snow falls as smoothly after a month as in the first minute.
const REPEATS: f64 = 256.;

fn near(layer: usize) -> f64 {
    layer as f64 / (LAYERS - 1) as f64
}

/// How many squares of a layer are as high as the photograph.
fn many(near: f64) -> f64 {
    30. - 25. * near.sqrt()
}

/// How many are needed to cover a photograph that is this wide for its height, wherever they are.
fn cover(many: f64, wide: f32) -> [u32; 2] {
    [many * f64::from(wide), many].map(|squares| squares.ceil() as u32 + 1)
}

/// In all layers together.
pub(crate) fn squares(wide: f32) -> u32 {
    (0..LAYERS).map(|layer| cover(many(near(layer)), wide).iter().product::<u32>()).sum()
}

/// Where the snow is after so many seconds.
pub(crate) fn layers(wide: f32, life: f64) -> [Layer; LAYERS] {
    let mut before = 0;
    std::array::from_fn(|layer| {
        let near = near(layer);
        let many = many(near);
        // Flakes close by fall faster through the picture, and every layer gets the gusts at another time.
        let gust = 0.25 * (life * 0.13 + near * 9.).sin() + 0.12 * (life * 0.31 + near * 31.).sin();
        let falls = [life * (0.008 + 0.022 * near) + gust * (0.02 + 0.07 * near), -life * (0.022 + 0.093 * near)];
        let begins = falls.map(|way| (way * many).rem_euclid(REPEATS));
        let [across, down] = cover(many, wide);
        let layer = Layer {
            first: begins.map(|at| at.floor() as f32),
            gone: begins.map(|at| at.fract() as f32),
            across: across as f32,
            before: before as f32,
            many: many as f32,
            near: near as f32,
        };
        before += across * down;
        layer
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snow_falls_smoothly_for_weeks() {
        for week in [0., 3.] {
            let life = week * 7. * 86_400.;
            let [now, next] = [life, life + 1. / 30.].map(|life| layers(1.5, life));
            for (now, next) in now.iter().zip(&next) {
                // Down is where the squares that come next are above.
                let by = |layer: &Layer| f64::from(layer.first[1]) + f64::from(layer.gone[1]);
                let falls = (by(now) - by(next)).rem_euclid(REPEATS);
                let should = (0.022 + 0.093 * f64::from(now.near)) * f64::from(now.many) / 30.;
                assert!((falls - should).abs() < 1e-3, "{falls} is not {should}");
            }
        }
    }

    #[test]
    fn every_square_has_a_layer() {
        let layers = layers(1.5, 0.);
        let last = layers.last().unwrap();
        let [across, down] = cover(f64::from(last.many), 1.5);
        assert_eq!(last.before as u32 + across * down, squares(1.5));
    }
}
