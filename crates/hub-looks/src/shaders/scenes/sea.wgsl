// The sea on a warm evening, with the sun just above it.

const SHORE: f32 = 0.40;

fn sky(at: vec2<f32>, sun: vec2<f32>) -> vec3<f32> {
    let up = clamp((at.y - SHORE) / (1.0 - SHORE), 0.0, 1.0);
    var light = mix(vec3(0.98, 0.42, 0.17), vec3(0.62, 0.27, 0.27), smoothstep(0.0, 0.32, up));
    light = mix(light, vec3(0.115, 0.135, 0.30), smoothstep(0.18, 0.95, up));
    let away = length((at - sun) * vec2(0.8, 1.0));
    light += vec3(1.0, 0.46, 0.16) * (0.55 * exp(-away * 5.5) + 0.35 * exp(-away * 16.0));
    // Long thin clouds, lit from below.
    let p = vec2(at.x * 1.15 + scene.time * 0.004, up * 5.2);
    let thick = clouds(p + vec2(clouds(p * 1.7, 3) * 0.9, 0.0), 4);
    let cloud = smoothstep(0.46, 0.74, thick) * smoothstep(0.02, 0.22, up) * 0.75;
    let lit = mix(vec3(1.05, 0.42, 0.22), vec3(0.34, 0.20, 0.30), smoothstep(0.05, 0.75, up + thick * 0.25));
    light = mix(light, lit * (0.75 + 0.6 * exp(-away * 3.0)), cloud);
    return light;
}

fn seen(at: vec2<f32>, aspect: f32) -> vec3<f32> {
    let sun = vec2(aspect * 0.5 + 0.42, SHORE + 0.085);
    if at.y >= SHORE {
        return sky(at, sun) + vec3(1.0, 0.80, 0.50) * 4.0 * (1.0 - smoothstep(0.029, 0.034, length(at - sun)));
    }
    let deep = (SHORE - at.y) / SHORE;
    // Waves come closer together towards the horizon.
    let far = 1.0 / (deep + 0.035);
    let p = vec2((at.x - aspect * 0.5) * far * 1.4, far * 5.0);
    let swell = clouds(p * vec2(0.8, 1.6) + vec2(scene.time * 0.10, scene.time * 0.42), 3) - 0.44;
    let small = clouds(p * vec2(2.6, 5.0) + vec2(-scene.time * 0.25, scene.time * 0.75), 2) - 0.375;
    let slope = swell * 0.55 + small * 0.45;
    let mirrored = vec2(at.x + slope * 0.10, SHORE + (SHORE - at.y) * 0.85 + abs(slope) * 0.30 + 0.01);
    let shine = clamp(0.80 - deep * 0.50 + slope * 0.9, 0.05, 1.0);
    var light = mix(vec3(0.020, 0.045, 0.085), sky(mirrored, sun), shine * 0.72);
    // The path of light below the sun breaks up into sparks.
    let path = exp(-pow((at.x - sun.x) / (0.030 + deep * 0.16), 2.0));
    light += vec3(1.5, 0.85, 0.40) * path * smoothstep(0.0, 0.20, slope + 0.07 * (1.0 - deep)) * (1.7 - deep);
    return mix(light, vec3(0.90, 0.42, 0.20), exp(-deep * 38.0) * 0.55);
}
