// What a lens does with everything that is not in focus: every point becomes a disc.

struct Blurring {
    // As a part of the height of the picture.
    radius: f32,
    count: f32,
    wide: f32,
    turned: f32,
}

@group(0) @binding(0) var<uniform> blurring: Blurring;
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var between: sampler;

@fragment
fn paint(place: Place) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(picture));
    let radius = blurring.radius * vec2(size.y / size.x, 1.0);
    var sum = textureSampleLevel(picture, between, place.uv, 0.0);
    // Each point is turned by the golden angle, so that they lie evenly however many there are.
    for (var i = 1.0; i < blurring.count; i += 1.0) {
        let angle = i * 2.3999632 + blurring.turned;
        let at = place.uv + sqrt(i / blurring.count) * radius * vec2(cos(angle), sin(angle));
        sum += textureSampleLevel(picture, between, at, 0.0);
    }
    // Where people hide the room all around, what is further away has to do.
    for (var i = 0.0; i < blurring.wide; i += 1.0) {
        let angle = i * 2.3999632;
        let at = place.uv + (1.5 + i / 4.0) * radius * vec2(cos(angle), sin(angle));
        sum += textureSampleLevel(picture, between, at, 0.0) * 0.002;
    }
    return sum / max(sum.a, 1e-6) * clamp(sum.a, 1e-4, 1.0);
}
