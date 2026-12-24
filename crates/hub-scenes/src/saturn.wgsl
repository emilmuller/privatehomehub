// Saturn: a ball that is flat at the poles, bands of clouds, and rings that throw their shadow on it and get its own.
const FLAT = 0.902;

// The rings from the inside to the outside, in radii of the planet: how much of them is ice, and how bright it is.
fn rings(r: f32, pixel: f32) -> vec2f {
    if r < 1.11 || r > 2.29 { return vec2f(0.0); }
    let soft = max(pixel, 0.0009);
    let from_to = vec4f(1.239, 1.527, 1.951, 2.027);
    let c = smoothstep(from_to.x - soft, from_to.x + soft, r) * smoothstep(from_to.y + soft, from_to.y - soft, r);
    let b = smoothstep(from_to.y - soft, from_to.y + soft * 2.0, r) * smoothstep(from_to.z + soft, from_to.z - soft, r);
    let gap = smoothstep(from_to.z - soft, from_to.z + soft, r) * smoothstep(from_to.w + soft, from_to.w - soft, r);
    let a = smoothstep(from_to.w - soft, from_to.w + soft, r) * smoothstep(2.269 + soft, 2.269 - soft, r);
    // Fine lines, as many as the picture can show.
    let fine = clamp(0.0035 / soft, 0.0, 1.0);
    let lines = noise(vec3f(r * 46.0, 1.0, 2.0)) * 0.55 + noise(vec3f(r * 150.0, 5.0, 2.0)) * 0.30 * clamp(0.010 / soft, 0.0, 1.0) + noise(vec3f(r * 520.0, 3.0, 9.0)) * 0.22 * fine;
    let encke = 1.0 - smoothstep(0.0032 + soft, 0.0016, abs(r - 2.214)) * clamp(0.004 / soft, 0.0, 1.0);
    let keeler = 1.0 - smoothstep(0.0016 + soft, 0.0006, abs(r - 2.264)) * clamp(0.0015 / soft, 0.0, 1.0);
    let ice = c * (0.10 + 0.22 * lines) + b * (0.74 + 0.34 * lines) + gap * (0.06 + 0.07 * lines) + a * (0.50 + 0.22 * lines) * encke * keeler;
    let bright = c * 0.36 + b * (0.70 + 0.34 * lines) + gap * 0.40 + a * (0.60 + 0.16 * lines);
    return vec2f(clamp(ice, 0.0, 0.97), bright);
}

// Where a line meets the ball, which is round once everything is stretched along the axis.
fn meets_planet(from_: vec3f, along: vec3f) -> vec2f {
    let stretch = vec3f(1.0, 1.0, 1.0 / FLAT);
    let o = from_ * stretch;
    let d = along * stretch;
    let a = dot(d, d);
    let b = dot(o, d);
    let c = dot(o, o) - 1.0;
    let e = b * b - a * c;
    if e < 0.0 { return vec2f(1.0, -1.0); }
    return vec2f(-b - sqrt(e), -b + sqrt(e)) / a;
}

fn bands(n: vec3f) -> vec3f {
    let turn = view.life * 0.004;
    let latitude = asin(clamp(n.z, -1.0, 1.0));
    let along = atan2(n.y, n.x) + turn * (1.0 + 0.4 * cos(latitude * 9.0));
    let round_ = vec3f(cos(along), sin(along), 0.0);
    // Winds pull the edges of the bands into waves.
    let waves = (noise(vec3f(round_.xy * 9.0, latitude * 26.0)) - 0.5) * 0.016 + (noise(vec3f(round_.xy * 26.0, latitude * 70.0)) - 0.5) * 0.007;
    let y = latitude + waves;
    let wide = noise(vec3f(y * 11.0, 3.0, 1.0));
    let narrow = noise(vec3f(y * 37.0, 7.0, 1.0));
    let fine = noise(vec3f(y * 120.0, 9.0, 1.0));
    let mixed = wide * 0.55 + narrow * 0.30 + fine * 0.15;
    var colour = mix(vec3f(0.60, 0.40, 0.21), vec3f(0.92, 0.76, 0.51), smoothstep(0.25, 0.72, mixed));
    colour = mix(colour, vec3f(0.98, 0.87, 0.66), exp(-pow(y / 0.13, 2.0)) * 0.55);
    // Towards the poles there is less haze, and it is blue there in the winter.
    colour = mix(colour, vec3f(0.50, 0.52, 0.47), smoothstep(0.75, 1.25, abs(y)) * 0.6);
    let clouds = noise(vec3f(round_.xy * 34.0, y * 150.0)) * smoothstep(0.35, 0.7, narrow);
    return colour * (0.94 + 0.10 * clouds);
}

@fragment
fn ball(in: Corner) -> @location(0) vec4f {
    let eye = view.eye;
    let sun = view.sun;
    let ray = ray_to(in.at);
    let meet = meets_planet(eye, ray);
    let hits = meet.x < meet.y && meet.x > 0.0;
    var light = vec3f(0.0);
    var cover = 0.0;
    if hits {
        let p = eye + ray * meet.x;
        let n = normalize(p * vec3f(1.0, 1.0, 1.0 / (FLAT * FLAT)));
        let up = dot(n, sun);
        // The rings keep the sun away from a part of it.
        var shade = 1.0;
        let t = -p.z / sun.z;
        if t > 0.0 {
            let there = p + sun * t;
            shade = 1.0 - rings(length(there.xy), 0.006).x * 0.90;
        }
        let out = max(dot(n, -ray), 0.0);
        let into = smoothstep(-0.05, 1.0, up) * max(up + 0.05, 0.0);
        let colour = bands(normalize(p * vec3f(1.0, 1.0, 1.0 / FLAT)));
        light = colour * into * mix(0.55, 1.0, pow(out, 0.35)) * shade * vec3f(1.12, 1.0, 0.84) * 0.98;
        // The rings are bright, and shine back onto the dark side.
        light += colour * vec3f(0.95, 0.9, 0.8) * 0.030 * (1.0 - abs(n.z)) * smoothstep(0.3, -0.4, up);
        // A haze above the clouds.
        light += vec3f(0.95, 0.80, 0.55) * pow(1.0 - out, 5.0) * smoothstep(-0.05, 0.4, up) * 0.10;
        let q = (eye + ray * (-dot(eye, ray))) * vec3f(1.0, 1.0, 1.0 / FLAT);
        let pixel = view.pixel * view.high * length(eye);
        cover = clamp((1.0 - length(q)) / pixel + 0.5, 0.0, 1.0);
        cover = max(cover, smoothstep(0.0, 0.08, out));
        light *= cover;
    }
    let t = -eye.z / ray.z;
    if t > 0.0 && (!hits || t < meet.x) {
        let p = eye + ray * t;
        let r = length(p.xy);
        let pixel = view.pixel * view.high * t / max(abs(ray.z), 0.03) * mix(0.35, 1.0, abs(ray.z));
        let ring = rings(r, pixel);
        if ring.x > 0.0 {
            // The planet throws its shadow far across them.
            let behind = meets_planet(p, sun);
            let along = dot(p, sun);
            let miss = length((p - sun * along) * vec3f(1.0, 1.0, 1.0 / FLAT));
            let dark = f32(behind.x < behind.y && behind.y > 0.0) * smoothstep(1.0, 0.985, miss) + 0.0;
            let same_side = sign(eye.z) == sign(sun.z);
            // From the dark side only the light that comes through is to be seen.
            let through = select(1.0 - ring.x * 0.75, 1.0, same_side);
            let facing = 0.60 + 0.55 * pow(max(dot(-ray, sun), 0.0), 3.0);
            let ice = vec3f(0.92, 0.77, 0.58) * ring.y * facing * through * (1.0 - dark * 0.985) * 0.74;
            light = mix(light, ice, ring.x);
            cover = 1.0 - (1.0 - cover) * (1.0 - ring.x);
        }
    }
    return developed(light, in.position.xy, cover);
}
