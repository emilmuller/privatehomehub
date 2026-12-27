// Looking through frosted glass, every place gets a little of what is around it.
@group(0) @binding(1) var small: texture_2d<f32>;
@group(0) @binding(2) var edge: sampler;

const MANY = 40;
// How far around, in heights of the picture.
const WIDE = 0.075;

@fragment
fn frost(in: Corner) -> @location(0) vec4f {
    var light = vec3f(0.0);
    for (var i = 0; i < MANY; i++) {
        let r = sqrt((f32(i) + 0.5) / f32(MANY)) * WIDE;
        let a = f32(i) * 2.39996;
        light += textureSampleLevel(small, edge, in.at + vec2f(cos(a) / aspect(), sin(a)) * r, 0.0).rgb;
    }
    return vec4f(light / f32(MANY), 1.0);
}
