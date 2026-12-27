// A photograph in which only that moves what moved when it was taken: the sky behind everything, water, twigs and lamps.
// Everything else stays exactly as the camera saw it.

@group(0) @binding(1) var smoothly: sampler;
@group(0) @binding(2) var again: sampler;
@group(0) @binding(3) var photo: texture_2d<f32>;
@group(0) @binding(4) var air: texture_2d<f32>;
@group(0) @binding(5) var parts: texture_2d<f32>;
@group(0) @binding(6) var in_the_air: texture_2d<f32>;
@group(0) @binding(7) var in_the_wind: texture_2d<f32>;
@group(0) @binding(8) var bumps: texture_2d<f32>;

fn sky(at: vec2f) -> vec3f {
    return textureSampleLevel(air, smoothly, at, 0.0).rgb;
}

// What clouds change about the sky as the wind takes them along. They begin again now and then, each part of the sky at
// another time, and fade into themselves meanwhile.
fn clouds(at: vec2f) -> vec3f {
    let wind = vec2f(0.0952, -0.0056);
    let turn = shown.lies.z + textureSampleLevel(in_the_air, smoothly, at, 0.0).r;
    let first = fract(turn);
    let second = fract(turn + 0.5);
    let share = smoothstep(0.0, 1.0, abs(first * 2.0 - 1.0));
    return mix(sky(at - wind * (first - 0.5)), sky(at - wind * (second - 0.5)), share) - sky(at);
}

// How much the surface leans to the side here, from about -1 to 1. Waves far away look small, and are gone where they
// would be smaller than a pixel.
fn waves(at: vec2f, line: f32) -> vec2f {
    let down = max(at.y - shown.lies.x, 0.0);
    let far = 1.0 / (down + 0.045);
    let place = vec2f((at.x - 0.5) * shown.lies.y * far * 2.2, far * 5.0) * (1.0 / 32.0);
    // How many bumps the next line of the picture is away, of which there are 8 dots for each.
    let level = log2(max(5.0 * far * far, 2.2 * far) * line * 8.0);
    let one = textureSampleLevel(bumps, again, place * 1.3 + shown.waves.xy, level + 0.4).rg;
    let two = textureSampleLevel(bumps, again, place * 3.1 + shown.waves.zw, level + 1.6).rg;
    return ((one - 0.5) * 1.2 + (two - 0.5) * 0.8) * smoothstep(0.0, 0.03, down);
}

@fragment
fn picture(corner: Corner) -> @location(0) vec4f {
    let at = shown.part.xy + corner.at * shown.part.zw;
    let part = textureSampleLevel(parts, smoothly, at, 0.0).rgb;
    let wind = textureSampleLevel(in_the_wind, smoothly, at, 0.0).rgb;

    // Water shows what is above it from another angle with every wave, and twigs give way to the wind.
    var seen = at + wind.xy * part.g;
    var lean = vec2f(0.0);
    if shown.gives.x * part.g > 0.0 {
        lean = waves(at, shown.lies.w) * part.g;
        let reach = shown.gives.x * (0.25 + min((at.y - shown.lies.x) * 2.5, 1.0));
        seen += lean * vec2f(0.0035, 0.0130) * reach;
    }
    // A little sharper than a screen would show it by itself.
    var color = textureSampleBias(photo, smoothly, seen, -0.6).rgb;
    color *= 1.0 + lean.y * 0.16 * shown.gives.x;

    if shown.air.x > 0.0 {
        let light = textureSampleLevel(in_the_air, smoothly, at, 0.0).rgb;
        if part.r > 0.0 {
            // The glow along the horizon is brighter than the sky behind it as well, but only stars twinkle.
            let behind = sky(at);
            let stars = max(color - behind - 0.05, vec3f(0.0)) * (1.0 - smoothstep(0.22, 0.42, behind.g));
            let twinkle = chance(floor(at * vec2f(420.0, 280.0)));
            color += stars * part.r * (sin(shown.gives.w * (0.6 + twinkle * 1.7) + twinkle * 40.0) * 0.35);
            color += light * part.r;
        }
        // The lake shows the same lights upside down.
        if part.g > 0.0 {
            let above = vec2f(seen.x, shown.lies.x * 2.0 - 0.09 - seen.y);
            color += textureSampleLevel(in_the_air, smoothly, above, 0.0).rgb * part.g * 0.62;
        }
    }
    if shown.air.y * part.r > 0.0 {
        color += clouds(at) * part.r * shown.air.y;
    }
    if shown.air.z * part.r > 0.0 {
        // More mist takes away what is behind it, and less brings it out.
        let more = textureSampleLevel(in_the_air, smoothly, at, 0.0).r * part.r;
        let veil = sky(at) * 1.10 + 0.015;
        color = mix(color, veil, max(more, 0.0));
        color += (color - veil) * max(-more, 0.0) * 0.45;
    }
    // What is white stays white.
    color *= 1.0 + part.b * wind.z;
    // So little noise that nobody sees it, but the sky gets no stripes.
    let grain = (chance(corner.place.xy) + chance(corner.place.yx + 13.0) - 1.0) / 255.0;
    return vec4f(clamp(color + grain, vec3f(0.0), vec3f(1.0)), 1.0);
}
