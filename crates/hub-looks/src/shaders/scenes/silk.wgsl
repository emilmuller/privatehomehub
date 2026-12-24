// Soft colours that flow into each other, for when the background should say nothing at all.

fn seen(at: vec2<f32>, aspect: f32) -> vec3<f32> {
    let time = scene.time * 0.035;
    let p = at * vec2(0.62, 0.85);
    let first = vec2(clouds(p + vec2(time, 0.3), 2), clouds(p + vec2(5.2, 1.3 - time), 2));
    let second = vec2(clouds(p + 1.6 * first + vec2(1.7, 9.2 + time), 2), clouds(p + 1.6 * first + vec2(8.3 - time, 2.8), 2));
    let flow = clouds(p + 1.7 * second, 2);
    var light = mix(vec3(0.030, 0.055, 0.170), vec3(0.120, 0.300, 0.560), smoothstep(0.18, 0.72, flow));
    light = mix(light, vec3(0.600, 0.190, 0.300), smoothstep(0.32, 0.72, first.x) * 0.72);
    light = mix(light, vec3(0.950, 0.470, 0.230), smoothstep(0.45, 0.82, second.y) * 0.68);
    // Folds catch the light like cloth.
    let fold = sin((flow * 3.4 + first.y * 2.0 + p.x) * 3.14);
    return light * (0.82 + 0.24 * fold * fold);
}
