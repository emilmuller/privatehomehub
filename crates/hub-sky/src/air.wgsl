// The light in the air. It depends only on the sun, so a small picture is enough: from left to right as in the large one,
// and from the horizon at the bottom to the top.
const GROUND = 6360.0;
const TOP = 6460.0;
const BLUE = vec3f(5.802e-3, 13.558e-3, 33.1e-3);
const HAZE = 3.996e-3;
const OZONE = vec3f(0.650e-3, 1.881e-3, 0.085e-3);

// How much air, haze and ozone there is at a height in kilometres.
fn air_at(p: vec3f) -> vec3f {
    let height = max(length(p) - GROUND, 0.0);
    return vec3f(exp(-height / 8.0), exp(-height / 1.2), max(0.0, 1.0 - abs(height - 25.0) / 15.0));
}

fn out_of(p: vec3f, along: vec3f, radius: f32) -> f32 {
    let b = dot(p, along);
    let d = b * b - dot(p, p) + radius * radius;
    return select(-b + sqrt(d), 0.0, d < 0.0);
}

fn swallows(air: vec3f) -> vec3f {
    return BLUE * air.x + HAZE * 1.11 * air.y + OZONE * air.z;
}

// How much of the sunlight gets to a point.
fn sunlight(p: vec3f, sun: vec3f) -> vec3f {
    let b = dot(p, sun);
    let nearest = sqrt(max(dot(p, p) - b * b, 0.0));
    // The edge of the earth is soft, because the sun is not a point.
    let free = select(smoothstep(GROUND - 14.0, GROUND + 10.0, nearest), 1.0, b > 0.0);
    if free <= 0.0 { return vec3f(0.0); }
    let far = out_of(p, sun, TOP);
    var sum = vec3f(0.0);
    let step = far / 10.0;
    for (var i = 0; i < 10; i++) {
        sum += swallows(air_at(p + sun * step * (f32(i) + 0.5))) * step;
    }
    return exp(-sum) * free;
}

@fragment
fn air(in: Corner) -> @location(0) vec4f {
    let sun_up = view.sun.z;
    let eye = vec3f(0.0, GROUND + 0.3, 0.0);
    let sun = vec3f(0.0, sin(sun_up), cos(sun_up));

    let above = 1.0 - in.at.y;
    let height = max(height_of(above), 0.004);
    let aside = (in.at.x - view.sun.x) * 2.3;
    let ray = vec3f(sin(aside) * cos(height), sin(height), cos(aside) * cos(height));

    let far = out_of(eye, ray, TOP);
    let towards = dot(ray, sun);
    let even = 3.0 / (16.0 * PI) * (1.0 + towards * towards);
    const G = 0.78;
    let forward = 3.0 / (8.0 * PI) * (1.0 - G * G) * (1.0 + towards * towards)
        / ((2.0 + G * G) * pow(1.0 + G * G - 2.0 * G * towards, 1.5));

    var light = vec3f(0.0);
    var gone = vec3f(0.0);
    var before = 0.0;
    for (var i = 0; i < 28; i++) {
        let to = far * pow((f32(i) + 1.0) / 28.0, 2.0);
        let step = to - before;
        let p = eye + ray * (before + step * 0.5);
        before = to;
        let here = air_at(p);
        let sunny = sunlight(p, sun);
        let lost = swallows(here) * step;
        let through = exp(-gone - lost * 0.5);
        // Light that was turned around more than once comes from everywhere. High up it is still day.
        let all_around = sunlight(vec3f(0.0, GROUND + 22.0, 0.0), sun) * vec3f(0.55, 0.75, 1.0) * 0.045;
        light += through * step * (BLUE * here.x * (sunny * even + all_around) + HAZE * here.y * (sunny * forward + all_around));
        gone += lost;
    }
    // Around a low sun the light is too strong for a screen. The eye gets used to it, so it is held back there.
    var seen = light * 20.0 * view.eye;
    // The blue hour: the air high above us is still lit when the sun is gone, by light that ozone has made blue.
    let blue_hour = smoothstep(-0.27, -0.13, sun_up) * (1.0 - smoothstep(-0.09, 0.03, sun_up));
    seen += mix(vec3f(0.115, 0.165, 0.330), vec3f(0.022, 0.052, 0.170), pow(above, 0.55)) * blue_hour;
    // Close to the horizon there is so much air that every colour is in it.
    let pale = dot(seen, vec3f(0.35, 0.45, 0.20)) * vec3f(0.98, 1.0, 1.05);
    seen = mix(seen, pale, 0.55 * exp(-above * 7.0) * smoothstep(0.12, 0.45, sun_up));
    let peak = max(max(seen.r, seen.g), seen.b);
    let held = select(peak, 0.8 + (1.0 - exp(-(peak - 0.8) * 0.7)) * 0.75, peak > 0.8);
    return vec4f(seen * held / max(peak, 1e-5), 1.0);
}

// Two dots: the light of the sun on low clouds, and on high ones.
@fragment
fn on_clouds(in: Corner) -> @location(0) vec4f {
    let height = select(9.0, 1.6, in.at.x < 0.5);
    let sun = vec3f(0.0, sin(view.sun.z), cos(view.sun.z));
    let light = sunlight(vec3f(0.0, GROUND + height, 0.0), sun);
    return vec4f(light * 20.0 * view.eye / (4.0 * PI), 1.0);
}
