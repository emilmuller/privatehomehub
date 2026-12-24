// Snow falls on a forest at dusk, and somebody is at home in the cabin.

// How much of a fir is here: `middle` and `ground` are where it stands.
fn fir(at: vec2<f32>, middle: f32, ground: f32, tall: f32, soft: f32) -> f32 {
    let up = (at.y - ground) / tall;
    // Branches hang down in steps, each of them shorter than the one below.
    let steps = fract(up * 7.0 + middle * 3.0);
    let wide = (1.0 - up) * (0.19 + 0.075 * (1.0 - steps)) * tall;
    return smoothstep(-soft, soft, wide - abs(at.x - middle)) * step(up, 1.0);
}

fn forest(at: vec2<f32>, ground: f32, scale: f32, seed: f32) -> f32 {
    let p = at.x * scale;
    var inside = 0.0;
    for (var i = -1.0; i <= 1.0; i += 1.0) {
        let one = floor(p) + i;
        let odds = two_chances(vec2(one, seed));
        let middle = (one + 0.5 + (odds.y - 0.5) * 0.6) / scale;
        inside = max(inside, fir(at, middle, ground, (1.4 + 1.4 * odds.x) / scale, 0.0025));
    }
    return inside;
}

fn flakes(at: vec2<f32>, scale: f32, speed: f32, seed: f32) -> f32 {
    let sway = 0.12 * sin(scene.time * 0.35 + at.y * 2.2 + seed * 2.0);
    let p = vec2(at.x + sway + scene.time * 0.012, at.y + scene.time * speed) * scale + seed * 17.0;
    let cell = floor(p);
    let odds = two_chances(cell);
    let size = 0.05 + 0.09 * chance(cell + 3.0);
    let away = length(p - cell - 0.2 - 0.6 * odds);
    return smoothstep(size, size * 0.25, away) * step(0.25, odds.x);
}

fn seen(at: vec2<f32>, aspect: f32) -> vec3<f32> {
    var light = mix(vec3(0.30, 0.26, 0.36), vec3(0.055, 0.085, 0.185), smoothstep(0.28, 0.98, at.y));
    light += vec3(0.26, 0.10, 0.07) * exp(-pow((at.y - 0.36) * 5.5, 2.0));
    light += vec3(0.06, 0.05, 0.07) * (clouds(vec2(at.x * 1.6 + scene.time * 0.008, at.y * 4.0), 4) - 0.4);
    let mist = vec3(0.21, 0.20, 0.30);

    let far = 0.33 + 0.10 * clouds(vec2(at.x * 1.3, 3.0), 3);
    light = mix(light, mist * 0.82, max(forest(at, far - 0.01, 15.0, 1.0), smoothstep(0.003, -0.003, at.y - far)) * 0.75);
    let middle = 0.24 + 0.10 * clouds(vec2(at.x * 1.1, 8.0), 3);
    light = mix(light, mist * 0.36, max(forest(at, middle - 0.01, 9.0, 2.0), smoothstep(0.003, -0.003, at.y - middle)) * 0.93);

    // The cabin, whose window lights up the snow in front of it.
    let ground = 0.165 + 0.035 * sin(at.x * 2.1 + 0.6);
    let home = vec2(at.x - (aspect * 0.5 + 0.50), at.y - 0.190);
    let soft = 0.0022;
    let side = smoothstep(-soft, soft, 0.115 - abs(home.x));
    let roof = 0.140 - abs(home.x) * 0.60;
    let below = smoothstep(-soft, soft, roof - home.y);
    light = mix(light, vec3(0.024, 0.014, 0.015), side * below * step(-0.04, home.y));
    // Snow lies thick on the roof.
    let lies = below * smoothstep(-soft, soft, home.y - roof + 0.030) * smoothstep(-soft, soft, 0.142 - abs(home.x));
    light = mix(light, vec3(0.42, 0.44, 0.60), lies);
    let pane = max(abs(home.x + 0.045) - 0.026, abs(home.y - 0.032) - 0.024);
    let door = max(abs(home.x - 0.055) - 0.020, abs(home.y - 0.012) - 0.040);
    let flicker = 1.0 + 0.06 * sin(scene.time * 2.3) * sin(scene.time * 3.7);
    light += vec3(2.4, 1.05, 0.32) * smoothstep(0.004, -0.002, pane) * flicker;
    light += vec3(0.30, 0.11, 0.035) * smoothstep(0.004, -0.002, door);
    light += vec3(0.75, 0.29, 0.08) * exp(-length(home - vec2(-0.045, 0.032)) * 9.0) * 0.55 * flicker;

    let snow = mix(vec3(0.17, 0.20, 0.34), vec3(0.42, 0.42, 0.60), smoothstep(0.0, 0.2, at.y))
        + vec3(0.05, 0.05, 0.07) * (hills(vec2(at.x * 5.0, at.y * 22.0)) - 0.5);
    let glow = vec3(0.95, 0.40, 0.13) * exp(-length((home + vec2(0.045, 0.055)) * vec2(1.0, 2.6)) * 6.5) * 0.65 * flicker;
    light = mix(light, snow + glow, smoothstep(0.003, -0.003, at.y - ground));
    // Two firs stand close by at the sides, where nobody sits in front of them.
    let near = max(fir(at, 0.10, -0.10, 0.88, 0.006), fir(at, aspect - 0.03, -0.12, 1.02, 0.006));
    light = mix(light, vec3(0.016, 0.022, 0.042), near);
    light += vec3(0.10, 0.11, 0.17) * near * smoothstep(0.55, 0.95, clouds(at * vec2(16.0, 30.0), 2) + 0.12);

    var falling = flakes(at, 26.0, 0.035, 1.0) * 0.30 + flakes(at, 17.0, 0.05, 2.0) * 0.42;
    falling += flakes(at, 10.0, 0.075, 3.0) * 0.50 + flakes(at, 5.5, 0.11, 4.0) * 0.45;
    return light + vec3(0.62, 0.66, 0.82) * falling;
}
