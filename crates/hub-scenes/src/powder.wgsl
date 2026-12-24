// Clouds of coloured powder that somebody has thrown into the air, as on Holi.
struct Powder {
    // The colours of the powder, and of what is behind it.
    first: vec4f,
    second: vec4f,
    third: vec4f,
    fourth: vec4f,
    behind: vec4f,
    // The width of the picture by its height, seconds, and where the pointer pulls it.
    frame: vec4f,
    // How far it has arrived, how close it is, how large a pixel is, and where most of it is.
    way: vec4f,
}

@group(0) @binding(0) var<uniform> powder: Powder;

struct Corner {
    @builtin(position) position: vec4f,
    @location(0) at: vec2f,
}

@vertex
fn corner(@builtin(vertex_index) index: u32) -> Corner {
    let at = vec2f(f32((index << 1u) & 2u), f32(index & 2u)) * 2.0 - 1.0;
    return Corner(vec4f(at, 0.0, 1.0), at);
}

fn chance2(p: vec2f) -> f32 {
    var q = fract(vec3f(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn chances(p: vec2f) -> vec2f {
    var q = fract(vec3f(p.xyx) * vec3f(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yzx + 33.33);
    return fract((q.xx + q.yz) * q.zy);
}

fn noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(chance2(i), chance2(i + vec2f(1.0, 0.0)), u.x),
        mix(chance2(i + vec2f(0.0, 1.0)), chance2(i + vec2f(1.0, 1.0)), u.x), u.y);
}

fn cloudy(p: vec2f) -> f32 {
    var q = p;
    var sum = 0.0;
    var part = 0.5;
    for (var i = 0; i < 6; i++) {
        sum += noise(q) * part;
        q = mat2x2f(1.6, 1.2, -1.2, 1.6) * q + 7.3;
        part *= 0.52;
    }
    return sum;
}

struct Puff {
    thick: f32,
    lit: f32,
}

// A cloud that was thrown up from below and hangs in the air, folding into itself.
fn puff(p: vec2f, middle: vec2f, size: vec2f, seed: f32, time: f32) -> Puff {
    let breathes = 1.0 + 0.05 * sin(time * 0.11 + seed);
    let q = (p - middle) / (size * breathes);
    let slow = time * 0.016;
    let fold = vec2f(cloudy(q * 1.5 + seed + vec2f(0.0, -slow * 1.4)), cloudy(q * 1.5 + seed * 1.7 + vec2f(5.2 + slow, 1.3)));
    let shape = cloudy(q * 1.9 + fold * 2.3 + seed + vec2f(slow * 0.5, -slow));
    let above = cloudy((q + vec2f(-0.10, 0.13)) * 1.9 + fold * 2.3 + seed + vec2f(slow * 0.5, -slow));
    let away = length(q * vec2f(1.0, 0.92));
    let thick = smoothstep(0.10, 0.62, shape * 1.25 - away * 0.62 + 0.10);
    return Puff(thick, clamp(0.52 + (shape - above) * 3.1, 0.0, 1.0));
}

@fragment
fn picture(in: Corner) -> @location(0) vec4f {
    let time = powder.frame.y;
    let focus = powder.way.w;
    let close = 1.0 - 0.16 * powder.way.y + 0.10 * (1.0 - powder.way.x);
    let p = vec2f(in.at.x * powder.frame.x, in.at.y) * close;
    let warm = exp(-length((p - vec2f(focus, -0.5)) * vec2f(0.7, 0.9)) * 1.1);
    var light = powder.behind.rgb * (0.55 + 1.3 * warm);
    let paints = array<vec3f, 7>(
        powder.fourth.rgb, powder.third.rgb, powder.second.rgb, powder.first.rgb, powder.third.rgb, powder.second.rgb, powder.first.rgb);
    let places = array<vec4f, 7>(
        vec4f(-0.55, 0.30, 0.85, 0.75), vec4f(0.72, 0.42, 0.85, 0.80), vec4f(-0.10, -0.25, 0.80, 0.85), vec4f(0.18, 0.40, 0.72, 0.85),
        vec4f(-0.42, -0.72, 0.80, 0.60), vec4f(0.62, -0.42, 0.78, 0.74), vec4f(0.10, -0.86, 0.95, 0.62));
    for (var i = 0; i < 7; i++) {
        let near = f32(i) / 6.0;
        let it = places[i];
        let rise = (1.0 - powder.way.x) * (0.5 + 0.5 * near);
        let middle = vec2f(focus + it.x, it.y - rise) + powder.frame.zw * vec2f(0.05, 0.03) * near;
        let puff = puff(p, middle, it.zw, f32(i) * 13.7 + 2.0, time);
        let paint = paints[i];
        // Powder glows where the light goes through, and it is darker and stronger in its folds.
        let lit = mix(pow(paint, vec3f(1.35)) * 0.34, paint * 1.12 + 0.05, puff.lit);
        light = mix(light, lit, puff.thick * (0.80 + 0.16 * near));
    }
    // Grains that fly around it.
    for (var i = 0; i < 4; i++) {
        let zoom = 26.0 - 5.2 * f32(i);
        var q = p + vec2f(sin(time * 0.10 + f32(i)) * 0.05, -time * 0.008 * (1.0 + f32(i))) + powder.frame.zw * 0.012 * f32(i);
        q = q * zoom + f32(i) * 9.0;
        let cell = floor(q);
        let luck = chances(cell + f32(i) * 41.0);
        let own = chances(cell * 1.3 + 7.0);
        let to = (q - cell - 0.2 - 0.6 * luck) / zoom;
        let size = (0.0012 + 0.0032 * own.x * own.x) * (1.0 + 0.25 * f32(i));
        let there = smoothstep(1.25, 0.2, length((p - vec2f(focus, -0.1)) * vec2f(0.8, 0.9))) * step(0.45, own.y);
        light = mix(light, paints[i32(own.x * 6.9)] * 1.25, exp(-dot(to, to) / (size * size)) * there * 0.9);
    }
    // The side with the words is calm.
    light *= mix(1.0, smoothstep(-1.5, 0.45, p.x - focus + 0.62) * 0.75 + 0.25, step(0.01, focus));
    let knee = vec3f(0.55);
    let high = knee + (1.0 - knee) * tanh((light - knee) / (1.0 - knee));
    let eye = pow(clamp(select(light, high, light > knee), vec3f(0.0), vec3f(1.0)), vec3f(1.0 / 2.2));
    return vec4f(eye + (chance2(in.position.xy + fract(time) * 61.0) - 0.5) / 255.0, 1.0);
}
