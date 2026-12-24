// A network looks at every picture anew, so the edge of a person trembles a little even when they sit still. Where the
// picture itself has not changed, what was found before still counts.

struct Settling {
    size: vec2<u32>,
    // How much what was found before counts at most.
    kept: f32,
    unused: f32,
}

@group(0) @binding(0) var<uniform> settling: Settling;
@group(0) @binding(1) var<storage, read> picture: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> share: array<vec4<f32>>;
@group(0) @binding(3) var before: texture_2d<f32>;

@fragment
fn paint(place: Place) -> @location(0) vec4<f32> {
    let here = vec2<i32>(place.at.xy);
    let last = vec2<i32>(settling.size) - 1;
    var change = vec3(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let at = clamp(here + vec2(x, y), vec2(0), last);
            change += picture[u32(at.y) * settling.size.x + u32(at.x)].rgb - textureLoad(before, at, 0).rgb;
        }
    }
    let index = u32(here.y) * settling.size.x + u32(here.x);
    let moved = length(change) / 9.0;
    let kept = settling.kept * (1.0 - smoothstep(0.01, 0.05, moved));
    return vec4(picture[index].rgb, mix(share[index].x, textureLoad(before, here, 0).a, kept));
}
