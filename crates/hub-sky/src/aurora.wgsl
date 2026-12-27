// The northern lights, and the southern ones: curtains of light far above the clouds, which hang from east to west and
// follow the magnetic field. Every dot looks through them from their lower edge to where they fade.
@group(0) @binding(1) var block: texture_3d<f32>;
@group(0) @binding(2) var around: sampler;

const STEPS = 44;
// How high they reach, when their lower edge is at 1.
const TOP = 2.1;

// How much light there is over a place on the map, and how far it is through a fold of the curtain.
fn curtain(place: vec2f, much: f32) -> f32 {
    let slow = view.life * mix(0.0035, 0.0080, much);
    // Far away, everything is so small that only its large shapes can be seen.
    let p = place / (1.0 + 0.11 * place.y);
    let bend = textureSampleLevel(block, around, vec3f(p * vec2f(0.052, 0.040), slow), 0.0).b - 0.5;
    let fold = textureSampleLevel(block, around, vec3f(p * vec2f(0.150, 0.070) + bend * 0.6, 0.4 + slow * 2.1), 0.0).b - 0.5;
    let ripple = textureSampleLevel(block, around, vec3f(p * vec2f(0.46, 0.10) - bend, 0.7 - slow * 3.4), 0.0).b - 0.5;
    let across = 1.25 * log2(1.0 + 0.6 * place.y) + bend * 2.6 + fold * mix(0.5, 1.5, much) + ripple * 0.26 * much;
    let which = floor(across);
    let away = across - which - 0.5;
    let own = hash(vec2f(which, 3.7));
    // One side is sharp, and the other one fades.
    let thin = mix(45.0, 110.0, own.x);
    let sheet = exp(-away * away * select(thin * 5.0, thin, away > 0.0));
    // Rays, which wander along the curtain. A weak one has none, and is a quiet arc.
    let along = p.x + fold * 2.2;
    let rays = textureSampleLevel(block, around, vec3f(along * 0.62 + slow * 2.0, own.y, slow * 5.0), 0.0).b;
    let patches = textureSampleLevel(block, around, vec3f(along * 0.085 - slow, own.z, 0.2 + slow * 1.7), 0.0).b;
    let lively = smoothstep(0.28, 0.66, patches) * mix(1.0, mix(0.30, 1.45, smoothstep(0.34, 0.70, rays)), 0.35 + 0.65 * much);
    // The weaker they are, the fewer of them there are.
    return sheet * lively * mix(0.35 + 0.65 * own.w, 1.0, much);
}

@fragment
fn aurora(in: Corner) -> @location(0) vec4f {
    let much = view.aurora.x;
    let dot_ = dot_of(in.position);
    let at = place_of(dot_);
    let height = up(at);
    let across = (at.x - 0.5) * aspect() * LENS;
    let ray = vec3f(across, max(height * view.horizon * LENS, 0.002), 1.0);
    // Weak ones stay low over the horizon.
    let reach = mix(0.45, 2.2, much);
    let seen = smoothstep(0.03, 0.24, height) * (1.0 - smoothstep(reach * 0.55, reach, height));
    if seen <= 0.0 { return vec4f(0.0); }
    let chance = fract(hash(dot_).x + floor(view.turn * 0.25) * 0.61803399);
    var light = vec3f(0.0);
    for (var i = 0; i < STEPS; i++) {
        let far = (f32(i) + chance) / f32(STEPS);
        let h = 1.0 + (TOP - 1.0) * far * far;
        let lit = curtain(ray.xz / ray.y * h * 1.5, much);
        if lit < 0.003 { continue; }
        // Oxygen shines green at first, and red where the air is thinnest. Nitrogen gives the lowest edge some pink.
        let rises = smoothstep(0.0, 0.05, h - 1.0);
        let green = vec3f(0.07, 1.0, 0.40) * exp(-(h - 1.0) * 4.4);
        let red = vec3f(0.60, 0.14, 0.66) * 0.30 * much * smoothstep(0.15, 0.55, h - 1.0) * exp(-(h - 1.3) * 2.2);
        let pink = vec3f(1.0, 0.25, 0.62) * 1.1 * much * much * exp(-(h - 1.0) * 40.0);
        light += (green + red + pink) * lit * rises * far;
    }
    light *= 2.0 * (TOP - 1.0) / f32(STEPS) / max(ray.y, 0.16);
    return vec4f(light * seen * mix(0.55, 1.9, much), 1.0);
}
