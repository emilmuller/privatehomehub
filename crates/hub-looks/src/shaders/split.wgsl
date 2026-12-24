// People and their room in two pictures, each without the other. The fourth number says how much there was to see.

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var found: texture_2d<f32>;
@group(0) @binding(2) var between: sampler;

struct Both {
    @location(0) people: vec4<f32>,
    @location(1) room: vec4<f32>,
}

@fragment
fn paint(place: Place) -> Both {
    let size = vec2<f32>(textureDimensions(picture));
    let step = vec2(dpdx(place.uv.x), dpdy(place.uv.y));
    var both = Both(vec4(0.0), vec4(0.0));
    for (var y = -1.5; y < 2.0; y += 1.0) {
        for (var x = -1.5; x < 2.0; x += 1.0) {
            let at = place.uv + vec2(x, y) / 4.0 * step;
            let colour = textureSampleLevel(picture, between, at, 0.0).rgb;
            let share = textureSampleLevel(found, between, at, 0.0).a;
            // Hardly anything of the other one is in these.
            both.people += vec4(colour, 1.0) * smoothstep(0.75, 1.0, share) / 16.0;
            both.room += vec4(colour, 1.0) * (1.0 - smoothstep(0.0, 0.25, share)) / 16.0;
        }
    }
    return both;
}
