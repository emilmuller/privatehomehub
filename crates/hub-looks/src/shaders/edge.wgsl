// The network works on a small picture, and its edges would look cut out with blunt scissors in the large one. So for
// every place this finds how people and room differ in colour right there. With that, the large picture itself says where
// the edge runs, down to single hairs. This is known as a guided filter.

const REACH: i32 = 3;
// Differences in colour smaller than this are noise.
const NOISE: f32 = 0.0008;

@group(0) @binding(0) var found: texture_2d<f32>;

@fragment
fn paint(place: Place) -> @location(0) vec4<f32> {
    let here = vec2<i32>(place.at.xy);
    let last = vec2<i32>(textureDimensions(found)) - 1;
    let middle = textureLoad(found, here, 0);
    var sum = vec4(0.0);
    var squares = vec3(0.0);
    var products = vec3(0.0);
    var shares = vec3(0.0);
    for (var y = -REACH; y <= REACH; y++) {
        for (var x = -REACH; x <= REACH; x++) {
            // Seen from the middle, so that the numbers stay small and exact.
            let one = textureLoad(found, clamp(here + vec2(x, y), vec2(0), last), 0) - middle;
            sum += one;
            squares += one.rgb * one.rgb;
            products += one.rgb * one.gbr;
            shares += one.rgb * one.a;
        }
    }
    let count = f32((2 * REACH + 1) * (2 * REACH + 1));
    let mean = sum / count;
    let own = squares / count - mean.rgb * mean.rgb + NOISE;
    let other = products / count - mean.rgb * mean.gbr;
    let share = shares / count - mean.rgb * mean.a;

    // The inverse of how the three colours change together, which is a matrix with two equal halves.
    let along = own.gbr * own.brg - other.gbr * other.gbr;
    let across = other.brg * other.gbr - other * own.brg;
    let size = dot(vec3(own.r, other.r, other.b), vec3(along.r, across.r, across.b));
    let slope = vec3(
        dot(vec3(along.r, across.r, across.b), share),
        dot(vec3(across.r, along.g, across.g), share),
        dot(vec3(across.b, across.g, along.b), share),
    ) / max(size, 1e-12);
    return vec4(slope, middle.a + mean.a - dot(slope, middle.rgb + mean.rgb));
}
