// Puts it all together: the clouds before the sky, then what falls out of them, and the glass in front.
@group(0) @binding(1) var behind: texture_2d<f32>;
@group(0) @binding(2) var clouds: texture_2d<f32>;
@group(0) @binding(3) var edge: sampler;
@group(0) @binding(4) var block: texture_3d<f32>;
@group(0) @binding(5) var around: sampler;

fn scene(at: vec2f) -> vec3f {
    let cloud = textureSampleLevel(clouds, edge, at, 0.0);
    return textureSampleLevel(behind, edge, at, 0.0).rgb * cloud.a + cloud.rgb;
}

// What the light is like all around, for drops, flakes and fog.
fn everywhere() -> vec3f {
    return (scene(vec2f(0.2, 0.35)) + scene(vec2f(0.5, 0.2)) + scene(vec2f(0.8, 0.35)) + scene(vec2f(0.5, 0.55))) * 0.25;
}

fn fogged(at: vec2f, light: vec3f, all: vec3f) -> vec3f {
    let fog = view.flash.w;
    if fog < 0.005 { return light; }
    let p = vec2f(at.x * aspect(), at.y);
    let slow = view.life * 0.006;
    let a = textureSampleLevel(block, around, vec3f(p.x * 0.30 - slow, p.y * 0.55, slow * 0.7), 0.0).b;
    let b = textureSampleLevel(block, around, vec3f(p.x * 0.62 + slow * 1.4, p.y * 1.1, 0.4 + slow), 0.0).b;
    let banks = smoothstep(0.25, 0.80, a * 0.65 + b * 0.35);
    let low = smoothstep(-0.25, 0.75, at.y);
    let much = saturate(fog * (0.62 + 0.75 * low) * (0.72 + 0.55 * banks));
    let grey = dot(all, vec3f(0.3, 0.5, 0.2)) * vec3f(0.97, 1.0, 1.03);
    return mix(light, mix(all, grey, 0.88) * mix(1.45, 1.15, at.y) * (0.80 + 0.40 * banks), much);
}

fn rain(at: vec2f, all: vec3f, light: vec3f) -> vec3f {
    let much = view.falls.x;
    if much < 0.01 { return light; }
    var seen = light;
    let drop = mix(all, vec3f(dot(all, vec3f(0.33))), 0.35) * 1.7 + vec3f(0.060, 0.070, 0.085);
    // Far rain is a veil that the wind waves.
    let wave = textureSampleLevel(block, around, vec3f((at.x * aspect() + at.y * view.falls.z) * 0.8 - view.life * 0.05, at.y * 0.12 - view.life * 0.09, 0.3), 0.0).b;
    seen = mix(seen, all * 0.92, much * 0.30 * smoothstep(0.3, 0.75, wave) * smoothstep(0.0, 0.6, at.y));
    for (var i = 0; i < 5; i++) {
        let near = f32(i) / 4.0;
        // Near drops are large, fast and few.
        let wide = mix(0.0075, 0.036, near * near);
        let long = mix(0.17, 0.62, near);
        let fast = mix(1.25, 2.7, near);
        var p = vec2f(at.x * aspect(), at.y);
        p.x += p.y * view.falls.z * mix(0.85, 1.1, near) + f32(i) * 3.17;
        let column = floor(p.x / wide);
        let own = hash(vec2f(column, f32(i) * 17.0));
        let y = p.y - view.life * fast * (0.86 + 0.28 * own.x) + own.y * 9.0;
        let row = floor(y / long);
        let chance = hash(vec2f(column + 0.5, row + f32(i) * 31.0));
        if chance.x > much * mix(0.80, 0.46, near) + 0.05 { continue; }
        let x = (fract(p.x / wide) - 0.2 - 0.6 * chance.y) * wide;
        let thick = max(mix(0.00055, 0.00155, near), 0.55 / view.size.y);
        let along = fract(y / long);
        let len = mix(0.35, 0.8, chance.z);
        let tail = smoothstep(0.0, len * 0.85, along) * (1.0 - smoothstep(len * 0.94, len, along));
        let body = exp(-x * x / (thick * thick)) * tail;
        seen = mix(seen, drop, body * mix(0.26, 0.55, near) * (0.55 + 0.45 * chance.w));
    }
    return seen;
}

fn snow(at: vec2f, all: vec3f, light: vec3f) -> vec3f {
    let much = view.falls.y;
    if much < 0.01 { return light; }
    var seen = light;
    let flake = max(all, vec3f(dot(all, vec3f(0.33)))) * 2.1 + vec3f(0.12, 0.125, 0.135);
    for (var i = 0; i < 7; i++) {
        let near = f32(i) / 6.0;
        let cell = mix(0.030, 0.20, near * near);
        let fast = mix(0.045, 0.20, near);
        var p = vec2f(at.x * aspect(), at.y);
        p.x += p.y * view.falls.z * 0.9 + f32(i) * 1.73;
        p.y -= view.life * fast;
        p.x += sin(view.life * 0.45 + p.y * 3.0 + f32(i) * 1.9) * mix(0.006, 0.030, near) * (1.0 + view.falls.w);
        let q = p / cell;
        let which = floor(q);
        let own = hash(which + f32(i) * 13.0);
        if own.x > much * 0.75 + 0.10 { continue; }
        let size = mix(0.0016, 0.0085, near * near) * (0.65 + 0.7 * own.y);
        let sway = 0.13 * sin(view.life * (0.7 + own.w) + own.z * 6.28);
        let middle = vec2f(0.5 + (own.z - 0.5) * 0.45 + sway, 0.5 + (own.w - 0.5) * 0.55);
        let away = length((q - which - middle) * cell);
        // The nearest ones are out of focus.
        let soft = mix(0.55, 1.5, smoothstep(0.55, 1.0, near));
        let body = 1.0 - smoothstep(size * (1.0 - 0.6 * min(soft, 1.0)), size * (1.0 + soft * 0.7), away);
        seen = mix(seen, flake, body * mix(0.9, 0.50, smoothstep(0.5, 1.0, near)));
    }
    return seen;
}

// How far a place is under the list on the left side, from 0 to 1. There is no line where it ends.
fn under_list(position: vec2f) -> f32 {
    let wide = view.flash.z;
    if wide < 1.0 { return 0.0; }
    let far = shares(position.x, wide * 0.72, wide + 90.0 * view.dot);
    return 1.0 - far * far * (3.0 - 2.0 * far);
}

// Looking through frosted glass, every place gets a little of what is around it.
fn frosted(in: Corner, wide: f32) -> vec3f {
    var light = vec3f(0.0);
    let turn = hash(in.position.xy).x * 6.2832;
    for (var i = 0; i < 14; i++) {
        let r = sqrt((f32(i) + 0.5) / 14.0) * wide;
        let a = f32(i) * 2.39996 + turn * 0.12;
        let at = in.at + vec2f(cos(a) / aspect(), sin(a)) * r;
        light += min(scene(clamp(at, vec2f(0.002), vec2f(0.998))), vec3f(2.0));
    }
    return light / 14.0;
}

fn eye(light: vec3f) -> vec3f {
    // After "AgX" and others: bright light turns white instead of to the nearest strong colour.
    let x = max(light, vec3f(0.0));
    let peak = max(max(x.r, x.g), max(x.b, 1e-5));
    let pressed = 1.0 - exp(-peak * 1.15);
    let kept = x / peak * pressed;
    let white = smoothstep(1.3, 4.5, peak);
    return pow(mix(kept, vec3f(pressed), white * 0.75), vec3f(1.0 / 2.2));
}

fn to_glass(pixel: vec2f) -> f32 {
    let middle = (view.glass.xy + view.glass.zw) * 0.5;
    let half_ = (view.glass.zw - view.glass.xy) * 0.5;
    let q = abs(pixel - middle) - half_ + view.round;
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - view.round;
}

@fragment
fn finish(in: Corner) -> @location(0) vec4f {
    let all = everywhere() * (1.0 + view.flash.y * 0.5);
    let list = under_list(in.position.xy);
    var away = 1.0;
    if view.glass.z > view.glass.x { away = to_glass(in.position.xy); }
    var light: vec3f;
    if away < 0.0 {
        light = fogged(in.at, frosted(in, 0.075), all);
    } else {
        var seen = scene(in.at);
        if list > 0.0 { seen = mix(seen, frosted(in, 0.075 * list), min(list * 3.0, 1.0)); }
        light = fogged(in.at, seen, all);
        // Nothing falls in front of the names in the list.
        light = mix(snow(in.at, all, rain(in.at, all, light)), light, list);
    }
    light += vec3f(0.55, 0.65, 1.0) * view.flash.y * 0.05;
    var colour = eye(light);
    // Words are white, so it has to be dark enough behind them wherever the sky is bright.
    let left = (1.0 - list) * (1.0 - smoothstep(0.5, 1.0, in.at.x / max(view.words.x, 0.01))) * (1.0 - smoothstep(0.5, 1.0, in.at.y / max(view.words.y, 0.01)));
    // There are more of them at the very top and right over the glass.
    let top = 0.7 * (1.0 - smoothstep(10.0, 130.0, in.position.y / view.dot));
    let low = 1.0 - smoothstep(30.0, 170.0, (view.glass.y - in.position.y) / view.dot);
    let bright = dot(colour, vec3f(0.3, 0.59, 0.11));
    colour *= 1.0 - 0.45 * view.shade * max(max(left, top), low) * smoothstep(0.22, 0.80, bright);
    // In the list, small and pale words have to be easy to read as well.
    let lit = dot(colour, vec3f(0.3, 0.59, 0.11));
    let calm = 0.37 * (1.0 - exp(-lit / 0.37)) / max(lit, 1e-3);
    colour *= mix(1.0, calm, list);
    if away < 1.0 {
        let glass = mix(colour, vec3f(dot(colour, vec3f(0.3, 0.59, 0.11))), 0.15) * 0.42 + vec3f(0.012, 0.018, 0.032);
        // Light catches on its upper edge.
        let rim = smoothstep(-1.6 * view.dot, -0.2 * view.dot, away) * mix(0.13, 0.035, saturate((in.position.y - view.glass.y) / max(view.glass.w - view.glass.y, 1.0)));
        colour = mix(colour, glass + rim, saturate(0.5 - away));
    }
    // Without this, a dark sky would show stripes.
    colour += (hash(in.position.xy + fract(view.life) * 61.0).xyz - 0.5) / 255.0;
    return vec4f(colour, 1.0);
}
