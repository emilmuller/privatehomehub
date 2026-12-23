struct Star {
    // Right ascension and declination, from -1 to 1.
    @location(0) place: vec2f,
    // Magnitude and colour index, from 0 to 1.
    @location(1) look: vec2f,
}

struct Speck {
    @builtin(position) position: vec4f,
    @location(0) at: vec2f,
    @location(1) light: vec3f,
}

@vertex
fn star(star: Star, @builtin(vertex_index) index: u32) -> Speck {
    let away = star.place.x * PI - view.turned;
    let north = star.place.y * PI / 2.0;
    let ray = vec3f(cos(north) * cos(away), cos(north) * sin(away), sin(north));
    let depth = dot(ray, view.ahead);
    let sky = meets(view.eye, ray, 1.0 + 40.0 / 6371.0 * THICKER);
    if depth <= 0.0 || (sky.x < sky.y && sky.y > 0.0) {
        return Speck(vec4f(0.0, 0.0, -1.0, 1.0), vec2f(0.0), vec3f(0.0));
    }
    let faint = star.look.x * 8.0 - 1.5;
    let bright = pow(10.0, -0.4 * (faint - 3.4));
    // The brightest ones are not only brighter but larger, as in a photo.
    let size = (1.5 + 1.5 * smoothstep(0.6, 18.0, bright)) * max(view.pixel, 1.0 / 1400.0);
    let at = vec2f(f32(index & 1u), f32(index >> 1u)) * 2.0 - 1.0;
    let place = vec2f(dot(ray, view.right) / view.wide, dot(ray, view.up) / view.high) / depth + view.middle;
    let warm = clamp(star.look.y * 2.5 - 0.4, -0.3, 1.8);
    let colour = mix(mix(vec3f(0.68, 0.80, 1.0), vec3f(1.0, 0.97, 0.92), smoothstep(-0.2, 0.55, warm)), vec3f(1.0, 0.74, 0.5), smoothstep(0.7, 1.7, warm));
    return Speck(
        vec4f(place + at * size * 4.0 * vec2f(view.high / view.wide, 1.0), 0.0, 1.0),
        at * 2.6,
        colour * (1.0 - exp(-pow(bright, 0.75) * 0.75)),
    );
}

@fragment
fn speck(in: Speck) -> @location(0) vec4f {
    let away = dot(in.at, in.at);
    return vec4f(in.light * (exp(-away * 3.0) + 0.05 * exp(-away * 0.7)), 0.0);
}
