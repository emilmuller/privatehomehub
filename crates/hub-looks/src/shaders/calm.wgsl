// Finds where a face is smooth but for small spots and noise, and where it has eyes, lips and hair, which stay as they
// are. The first two numbers turn how bright a place is into how bright it is without its spots. The third one says
// whether the place is skin, of whatever tone.

const REACH: i32 = 3;
const SPOTS: f32 = 0.0016;

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var found: texture_2d<f32>;
@group(0) @binding(2) var between: sampler;

fn is_skin(colour: vec3<f32>) -> f32 {
    let most = max(colour.r, max(colour.g, colour.b));
    let strong = (most - min(colour.r, min(colour.g, colour.b))) / max(most, 1e-3);
    // 0 is red, 1 is yellow.
    let hue = atan2(1.7320508 * (colour.g - colour.b), 2.0 * colour.r - colour.g - colour.b) / 1.0471976;
    return smoothstep(-0.15, 0.08, hue) * (1.0 - smoothstep(0.65, 0.9, hue))
        * smoothstep(0.08, 0.2, strong) * (1.0 - smoothstep(0.68, 0.85, strong)) * smoothstep(0.08, 0.2, most);
}

@fragment
fn paint(place: Place) -> @location(0) vec4<f32> {
    let step = vec2(dpdx(place.uv.x), dpdy(place.uv.y));
    var sum = vec3(0.0);
    var bright = 0.0;
    var squares = 0.0;
    for (var y = -REACH; y <= REACH; y++) {
        for (var x = -REACH; x <= REACH; x++) {
            let colour = textureSampleLevel(picture, between, place.uv + vec2(f32(x), f32(y)) * step, 0.0).rgb;
            let one = brightness(colour);
            sum += colour;
            bright += one;
            squares += one * one;
        }
    }
    let count = f32((2 * REACH + 1) * (2 * REACH + 1));
    let mean = bright / count;
    let varied = max(squares / count - mean * mean, 0.0);
    // In the dark, both what matters and the noise are smaller.
    let kept = varied / (varied + SPOTS * clamp(4.0 * mean * mean, 0.05, 1.5));
    let share = textureSampleLevel(found, between, place.uv, 0.0).a;
    return vec4(kept, mean * (1.0 - kept), is_skin(sum / count) * smoothstep(0.7, 1.0, share), 1.0);
}
