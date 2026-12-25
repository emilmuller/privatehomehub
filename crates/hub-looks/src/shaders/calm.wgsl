// Takes the noise that a camera makes in the dark out of what is smooth, and leaves eyes, hair and edges as they are. The
// two numbers turn how bright a place is into how bright it is without its noise.

const REACH: i32 = 3;
const NOISE: f32 = 0.0016;

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var between: sampler;

@fragment
fn paint(place: Place) -> @location(0) vec4<f32> {
    let step = vec2(dpdx(place.uv.x), dpdy(place.uv.y));
    var bright = 0.0;
    var squares = 0.0;
    for (var y = -REACH; y <= REACH; y++) {
        for (var x = -REACH; x <= REACH; x++) {
            let one = brightness(textureSampleLevel(picture, between, place.uv + vec2(f32(x), f32(y)) * step, 0.0).rgb);
            bright += one;
            squares += one * one;
        }
    }
    let count = f32((2 * REACH + 1) * (2 * REACH + 1));
    let mean = bright / count;
    let varied = max(squares / count - mean * mean, 0.0);
    // In the dark, both what matters and the noise are smaller.
    let kept = varied / (varied + NOISE * clamp(4.0 * mean * mean, 0.05, 1.5));
    return vec4(kept, mean * (1.0 - kept), 0.0, 1.0);
}
