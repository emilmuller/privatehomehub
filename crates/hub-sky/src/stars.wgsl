// The stars that people see without help, each as a small square of light.
struct Star {
    @builtin(position) position: vec4f,
    @location(0) at: vec2f,
    @location(1) light: vec3f,
}

@group(0) @binding(1) var<uniform> turned: vec4f;

// `place` holds right ascension and declination, `look` the magnitude and how red it is.
@vertex
fn star(@builtin(vertex_index) corner: u32, @builtin(instance_index) which: u32, @location(0) place: vec2f, @location(1) look: vec2f) -> Star {
    // Since it stood highest, and the height of the pole.
    let turn = turned.x - place.x * PI;
    let up_there = place.y * PI * 0.5;
    let pole = turned.y;
    let sin_height = sin(pole) * sin(up_there) + cos(pole) * cos(up_there) * cos(turn);
    let height = asin(clamp(sin_height, -1.0, 1.0));
    // From the middle of the picture, which is south, or north for whoever lives south of the equator.
    let aside = atan2(sin(turn), cos(turn) * sin(pole) - tan(up_there) * cos(pole));
    let away = select(aside, atan2(sin(aside + PI), cos(aside + PI)), pole < 0.0) * select(1.0, -1.0, pole < 0.0);
    let x = 0.5 + away / 2.5;
    let y = view.horizon * (1.0 - pow(max(height, 0.0) / HIGHEST, 1.0 / 1.3));

    let magnitude = look.x * 8.0 - 1.5;
    let bright = pow(10.0, -0.4 * (magnitude - 2.4));
    let size = (1.15 + 0.75 * clamp(bright, 0.0, 3.0)) * max(view.dot, 1.0);
    let spread = vec2f(f32(corner & 1u), f32(corner >> 1u)) * 2.0 - 1.0;
    // Low stars twinkle more, because their light comes through more air.
    let beat = sin(view.life * (3.0 + 5.0 * fract(f32(which) * 0.618)) + f32(which) * 2.4) * 0.5
        + sin(view.life * (7.0 + 4.0 * fract(f32(which) * 0.367)) + f32(which)) * 0.5;
    let twinkle = 1.0 + beat * mix(0.42, 0.14, saturate(height));
    let warm = mix(vec3f(0.74, 0.84, 1.0), vec3f(1.0, 0.80, 0.60), saturate(look.y * 1.47 - 0.12));
    var out: Star;
    out.at = spread;
    out.light = warm * min(bright, 3.2) * twinkle * smoothstep(0.02, 0.25, height) * view.night * 0.55;
    let middle = vec2f(x, y) * 2.0 - 1.0;
    out.position = vec4f(middle.x + spread.x * size * 2.0 / view.size.x, -middle.y + spread.y * size * 2.0 / view.size.y, 0.0, 1.0);
    if height <= 0.02 || view.night < 0.05 || y < 0.0 { out.position = vec4f(2.0, 2.0, 0.0, 1.0); }
    return out;
}

@fragment
fn speck(in: Star) -> @location(0) vec4f {
    let r = dot(in.at, in.at);
    return vec4f(in.light * max(exp(-r * 3.2) - 0.04, 0.0), 0.0);
}
