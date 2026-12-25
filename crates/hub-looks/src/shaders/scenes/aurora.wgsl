// Northern lights over a lake between mountains.

fn sky(direction: vec2<f32>) -> vec3<f32> {
    let up = max(direction.y, 0.0);
    var light = mix(vec3(0.010, 0.030, 0.050), vec3(0.002, 0.005, 0.016), smoothstep(0.0, 0.8, up));
    // Curtains hang in the sky and get thinner towards the top. Seen from below, every height of them is a little
    // further to the side than the one before.
    var curtain = vec3(0.0);
    for (var i = 0.0; i < 18.0; i += 1.0) {
        let high = i / 18.0;
        let far = (1.0 + high * 0.75) / (up + 0.16);
        let p = vec2(direction.x * far * 0.75, far * 0.55);
        let bend = clouds(p * 0.55 + vec2(scene.time * 0.020, scene.time * 0.011), 2) * 3.2;
        let fold = abs(fract(p.y * 0.50 + bend + p.x * 0.12) - 0.5) * 2.0;
        // Rays stand upright in the curtains and wander along them.
        let along = direction.x * 9.0 + bend * 2.5;
        let rays = hills(vec2(along * 1.3, scene.time * 0.10)) * 0.6 + hills(vec2(along * 4.1, scene.time * 0.23)) * 0.4;
        let glow = pow(1.0 - fold, 5.0) * (0.25 + 1.5 * rays * rays);
        let colour = mix(vec3(0.05, 0.95, 0.38), vec3(0.42, 0.16, 0.85), smoothstep(0.1, 0.85, high));
        curtain += colour * glow * exp(-high * 2.6);
    }
    light += curtain * 0.15 * smoothstep(0.02, 0.22, up);
    return light;
}

fn stars(at: vec2<f32>) -> f32 {
    let p = at * 34.0;
    let cell = floor(p);
    let odds = two_chances(cell);
    let bright = step(0.86, chance(cell + 5.0)) * (0.7 + 0.3 * sin(scene.time * (0.5 + odds.x) + odds.y * 6.28));
    let away = length(p - cell - 0.2 - 0.6 * odds);
    return bright * exp(-away * away * 90.0) * (0.12 + odds.y * odds.y * 0.9);
}

fn ridge(x: f32, seed: f32, rough: f32) -> f32 {
    return clouds(vec2(x * rough + seed, seed * 3.0), 5);
}

fn seen(at: vec2<f32>, aspect: f32) -> vec3<f32> {
    let shore = 0.24;
    let x = at.x - aspect * 0.5;
    let is_lake = at.y < shore;
    // The lake shows everything upside down, with small waves.
    let ripple = (hills(vec2(at.x * 9.0, at.y * 70.0 - scene.time * 0.5)) - 0.5) * 0.035;
    let y = select(at.y - shore, (shore - at.y) * 1.25 + ripple, is_lake);
    var light = sky(vec2(x, y * 1.15));
    light += stars(vec2(at.x, y)) * vec3(0.55, 0.65, 0.8) * smoothstep(0.05, 0.25, y) * exp(-light.g * 9.0);
    let far = 0.03 + 0.20 * ridge(at.x, 4.0, 1.9);
    let near = -0.045 + 0.24 * ridge(at.x, 9.0, 2.6);
    light = mix(vec3(0.004, 0.011, 0.018) + light * 0.12, light, smoothstep(far - 0.004, far + 0.004, y));
    light = mix(vec3(0.0015, 0.0035, 0.006), light, smoothstep(near - 0.004, near + 0.004, y));
    if is_lake {
        light = light * 0.62 + vec3(0.0006, 0.002, 0.003);
    }
    return light + vec3(0.002, 0.010, 0.010) * exp(-abs(at.y - shore) * 45.0);
}
