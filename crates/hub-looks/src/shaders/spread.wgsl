// Carries the colours of people and of their room a little over the edge, first to the sides, then up and down.

struct Spreading {
    direction: vec2<f32>,
    unused: vec2<f32>,
}

@group(0) @binding(0) var<uniform> spreading: Spreading;
@group(0) @binding(1) var people: texture_2d<f32>;
@group(0) @binding(2) var room: texture_2d<f32>;
@group(0) @binding(3) var between: sampler;

struct Both {
    @location(0) people: vec4<f32>,
    @location(1) room: vec4<f32>,
}

@fragment
fn paint(place: Place) -> Both {
    let one = spreading.direction / vec2<f32>(textureDimensions(people));
    var both = Both(vec4(0.0), vec4(0.0));
    for (var i = -8.0; i <= 8.0; i += 1.0) {
        let weight = exp(-i * i / 24.0) / 8.6;
        both.people += textureSampleLevel(people, between, place.uv + i * one, 0.0) * weight;
        both.room += textureSampleLevel(room, between, place.uv + i * one, 0.0) * weight;
    }
    return both;
}
