// Fairy lights far behind somebody on a winter evening.

fn discs(at: vec2<f32>, scale: f32, radius: f32, seed: f32) -> vec3<f32> {
    let p = at * scale + vec2(seed * 7.3, seed * 3.1) + scene.time * vec2(0.006, 0.004) * (1.0 + seed);
    let cell = floor(p);
    var sum = vec3(0.0);
    for (var y = -1.0; y <= 1.0; y += 1.0) {
        for (var x = -1.0; x <= 1.0; x += 1.0) {
            let one = cell + vec2(x, y);
            let odds = two_chances(one + seed * 13.0);
            let kind = chance(one + seed * 29.0);
            let slow = scene.time * (0.10 + 0.15 * odds.x) + odds.y * 6.28;
            let middle = one + 0.2 + 0.6 * odds + 0.06 * vec2(sin(slow), cos(slow * 0.8));
            let size = radius * (0.7 + 0.5 * kind);
            let away = length(p - middle) / size;
            // A disc with a slightly brighter rim, the way a good lens draws a small lamp.
            let disc = (1.0 - smoothstep(0.88, 1.02, away)) * (0.65 + 0.35 * smoothstep(0.55, 0.95, away));
            let alive = step(0.35, kind) * (0.55 + 0.45 * sin(slow * 2.0 + kind * 40.0));
            let warm = mix(vec3(1.0, 0.42, 0.10), vec3(1.0, 0.72, 0.38), odds.x);
            let colour = select(warm, vec3(1.0, 0.26, 0.20), kind > 0.93);
            sum += colour * disc * alive * (0.4 + 0.6 * odds.y);
        }
    }
    return sum;
}

fn seen(at: vec2<f32>, aspect: f32) -> vec3<f32> {
    let middle = vec2(0.5 * aspect, 0.55);
    let away = length((at - middle) * vec2(0.55, 0.9));
    var light = mix(vec3(0.085, 0.035, 0.022), vec3(0.010, 0.007, 0.012), smoothstep(0.0, 0.85, away));
    light += vec3(0.05, 0.018, 0.006) * clouds(at * 1.7 + scene.time * 0.01, 3);
    light += discs(at, 3.1, 0.30, 1.0) * 0.10;
    light += discs(at, 5.0, 0.30, 2.0) * 0.22;
    light += discs(at, 8.0, 0.26, 3.0) * 0.42;
    return light;
}
