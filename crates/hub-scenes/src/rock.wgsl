// The moon and Mars: rock with mountains and craters, and around Mars a thin sky full of dust.
@group(0) @binding(1) var around: sampler;
@group(0) @binding(2) var colour_map: texture_2d<f32>;
@group(0) @binding(3) var slopes_east: texture_2d<f32>;
@group(0) @binding(4) var slopes_north: texture_2d<f32>;

// `light` in the view is 0 for the moon and 1 for Mars.

// Slopes are kept as their square root, because most of them are gentle.
fn slope(value: f32) -> f32 {
    let s = value * 2.0 - 1.0;
    return s * abs(s);
}

@fragment
fn ball(in: Corner) -> @location(0) vec4f {
    let is_mars = view.light;
    let eye = view.eye;
    let sun = view.sun;
    let ray = ray_to(in.at);
    let meet = meets(eye, ray, 1.0);
    let hits = meet.x < meet.y && meet.x > 0.0;
    let n = normalize(eye + ray * select(max(-dot(eye, ray), 0.0), meet.x, hits));
    let land = spot(n, 0.0);
    let cover = covers(eye, ray);

    // The map of the moon is only grey.
    let map = textureSampleGrad(colour_map, around, land.uv, land.dx, land.dy).rgb;
    let base = mix(pow(map.rrr, vec3f(1.55)) * 1.35, pow(map, vec3f(2.2)), is_mars);
    let tilt = vec2f(
        slope(textureSampleGrad(slopes_east, around, land.uv, land.dx, land.dy).r),
        slope(textureSampleGrad(slopes_north, around, land.uv, land.dx, land.dy).r));
    let east = normalize(vec3f(-n.y, n.x, 1e-5));
    let north = cross(n, east);
    // Closer than the maps reach, the ground goes on in the same way.
    let close = smoothstep(0.0022, 0.0004, length(land.dx) + length(land.dy));
    let p = n * 420.0;
    let rough = vec2f(noise(p + east * 0.5) - noise(p - east * 0.5), noise(p + north * 0.5) - noise(p - north * 0.5))
        + 0.6 * vec2f(noise(p * 2.7 + east) - noise(p * 2.7 - east), noise(p * 2.7 + north) - noise(p * 2.7 - north));
    let steep = tilt * mix(0.62, 1.5, is_mars) + rough * close * mix(0.07, 0.05, is_mars);
    let normal = normalize(n - east * steep.x - north * steep.y);

    let up = dot(n, sun);
    // Shadows of mountains have soft edges.
    let faces = dot(normal, sun);
    let into = 0.5 * (faces + sqrt(faces * faces + 0.006)) * smoothstep(-0.12, 0.04, up);
    // The sun is not a point, so the last light goes softly. High ground keeps it a little longer.
    let day = smoothstep(-0.035, 0.06, up + dot(normal - n, sun) * 0.12);
    let out = max(dot(normal, -ray), 0.0);
    // Dust sends light back to where it comes from, so a full moon is bright up to its edge.
    let dusty = 2.0 * into / (into + out + 0.05);
    let lit = mix(dusty * 0.62 + into * 0.5, into * 1.12, is_mars) * day;
    let warm = mix(vec3f(1.0, 0.985, 0.96), vec3f(1.0, 0.93, 0.85), is_mars);
    let ground = mix(base * 1.9, mix(base, dot(base, vec3f(0.3, 0.6, 0.1)) * vec3f(1.25, 0.92, 0.70), 0.42) * vec3f(1.24, 1.12, 0.95), is_mars);
    var light = ground * lit * warm * 1.75;
    // Light from the earth, so that the rest is not only black.
    light += ground * vec3f(0.55, 0.72, 1.0) * mix(0.011, 0.004, is_mars) * (0.35 + 0.65 * max(dot(n, -ray), 0.0));
    // Close to the ground it fills the picture, and words lie on it.
    light *= cover * mix(1.0, 0.62, smoothstep(2.4, 1.4, length(eye)));

    if is_mars > 0.5 {
        // Dust in the air is bright towards the edge, and blue close to where the sun sets.
        let away = length(eye - ray * dot(eye, ray)) - 1.0;
        let edge = select(exp(-max(away, 0.0) * 95.0), pow(1.0 - max(dot(n, -ray), 0.0), 3.6), hits);
        let sunny = smoothstep(-0.16, 0.30, up);
        let low = exp(-pow((up + 0.015) / 0.085, 2.0));
        let toward = pow(max(dot(ray, sun), 0.0), 3.0);
        let dust = mix(vec3f(0.86, 0.56, 0.36), vec3f(0.42, 0.58, 0.80), clamp(low * (0.40 + toward), 0.0, 0.9));
        light = mix(light, light * vec3f(0.98, 0.95, 0.92), edge);
        light += dust * edge * sunny * mix(0.20, 0.34, f32(!hits)) * mix(1.0, 1.5, toward);
        // Thin clouds of ice over the high ground, and in the morning.
        let q = n * 5.0 + vec3f(view.drift * 9.0, 0.0, 0.0);
        let ice = smoothstep(0.52, 0.86, noise(q * vec3f(1.0, 1.0, 2.6)) * 0.62 + noise(q * 3.1) * 0.38);
        light = mix(light, vec3f(0.62, 0.66, 0.74) * max(up, 0.0) * 1.1, ice * 0.09 * f32(hits));
        return developed(light, in.position.xy, max(cover, edge * sunny * 0.8));
    }
    return developed(light, in.position.xy, cover);
}
