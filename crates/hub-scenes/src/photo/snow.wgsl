// Snow in front of a photograph. Every layer is made of squares, and most of them have a flake somewhere.

struct Flake {
    @builtin(position) place: vec4f,
    // From -1 to 1 where it is sharp, and further where it is not.
    @location(0) away: vec2f,
    @location(1) @interpolate(flat) edge: f32,
    @location(2) @interpolate(flat) light: f32,
}

@vertex
fn flake(@builtin(vertex_index) index: u32, @builtin(instance_index) number: u32) -> Flake {
    var found = 0;
    while found < 5 && f32(number) >= shown.snow[found + 1].before { found++; }
    let layer = shown.snow[found];
    let near = layer.near;
    let within = f32(number) - layer.before;
    let square = vec2f(within % layer.across, floor(within / layer.across));
    let cell = (layer.first + square) % 256.0;
    let luck = chances(cell + near * 57.0);
    let more = chances(cell + near * 57.0 + 19.0);
    if more.x > 0.42 * shown.air.w { return Flake(vec4f(0.0), vec2f(0.0), 1.0, 0.0); }

    let life = shown.gives.w;
    let sway = 0.12 * sin(life * (0.5 + luck.y) + luck.x * 40.0);
    let middle = vec2f(0.28 + 0.44 * luck.x + sway, 0.25 + 0.5 * luck.y);
    let size = mix(0.030, 0.095, near) * (0.65 + 0.7 * more.y);
    // Flakes close by are out of focus.
    let edge = mix(0.55, 0.75, near);
    let corner = (vec2f(f32(index & 1u), f32(index >> 1u)) * 2.0 - 1.0) * (1.0 + edge * 0.6);
    let at = (square - layer.gone + middle + corner * size) / layer.many * vec2f(1.0 / shown.lies.y, 1.0);
    let seen = (at - shown.part.xy) / shown.part.zw;
    let light = mix(0.62, 0.17, near) * (0.6 + 0.4 * luck.y);
    return Flake(vec4f(seen.x * 2.0 - 1.0, 1.0 - seen.y * 2.0, 0.0, 1.0), corner, edge, light);
}

@fragment
fn melt(flake: Flake) -> @location(0) vec4f {
    let light = (1.0 - smoothstep(1.0 - flake.edge, 1.0 + flake.edge * 0.6, length(flake.away))) * flake.light;
    return vec4f(vec3f(0.83, 0.89, 0.97), 1.0) * light;
}
