// The average of a few places around each one.

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var between: sampler;

@fragment
fn paint(place: Place) -> @location(0) vec4<f32> {
    let one = 1.0 / vec2<f32>(textureDimensions(picture));
    var sum = vec4(0.0);
    for (var y = -1.5; y < 2.0; y += 1.5) {
        for (var x = -1.5; x < 2.0; x += 1.5) {
            sum += textureSampleLevel(picture, between, place.uv + vec2(x, y) * one, 0.0);
        }
    }
    return sum / 9.0;
}
