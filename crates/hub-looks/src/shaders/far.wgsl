// The light that comes from the room alone. Lamps and windows are brighter than a camera can say, which is why they shine
// as discs behind somebody in a good photo.

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var found: texture_2d<f32>;
@group(0) @binding(2) var between: sampler;

@fragment
fn paint(place: Place) -> @location(0) vec4<f32> {
    let step = vec2(dpdx(place.uv.x), dpdy(place.uv.y));
    var sum = vec4(0.0);
    for (var y = -0.5; y < 1.0; y += 1.0) {
        for (var x = -0.5; x < 1.0; x += 1.0) {
            let at = place.uv + vec2(x, y) / 2.0 * step;
            let light = to_light(textureSampleLevel(picture, between, at, 0.0).rgb);
            let shining = smoothstep(0.7, 1.0, max(light.r, max(light.g, light.b)));
            sum += vec4(light * (1.0 + 0.8 * shining), 1.0) / 4.0;
        }
    }
    // A little more than the people themselves is left out, so that nothing of them shines around them.
    let one = 1.5 / vec2<f32>(textureDimensions(found));
    var share = textureSampleLevel(found, between, place.uv, 0.0).a;
    for (var i = 0; i < 4; i++) {
        let aside = select(vec2(0.0, 1.0), vec2(1.0, 0.0), i < 2) * select(-one, one, i % 2 == 0);
        share = max(share, textureSampleLevel(found, between, place.uv + aside, 0.0).a);
    }
    return sum * (1.0 - smoothstep(0.02, 0.3, share)) + vec4(sum.rgb, 1.0) * 1e-5;
}
