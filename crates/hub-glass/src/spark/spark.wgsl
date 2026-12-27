// The assistant's icon: three lights of liquid glass that melt into each other. `moves.rs` says where they are, and this
// draws them, with the light on them and the glow around them.
//
// `spark.hlsl` is made from this file, see `examples/translate.rs`.

// Goes with `Drawn` in `spark.rs`. Lengths are in halves of the icon, counted from its middle, and up is more than 0.
struct Spark {
    // Left, top, right and bottom in pixels, with the room for the glow, and what of that may be drawn on.
    place: vec4f,
    clip: vec4f,
    // How large the window is, how much there is of the icon while it comes or goes, and how long a pixel is.
    room: vec4f,
    // Seconds, how loud it is, 1 on something dark, and 1 for an icon that is so small that it needs to be plain.
    now: vec4f,
    // How readily the lights melt together, how much their colours flow, and the radius of a picture that is in the place
    // of the big one.
    melts: vec4f,
    // Which way sound runs (1 to the middle, -1 out), how much the outline ripples, the glow around it, and the glint.
    waves: vec4f,
    // Where each light is, how large, and its form, from 0 for a drop to 1 for a sparkle. The first is the big one.
    lights: array<vec4f, 3>,
    // How far each has turned, how much it is stretched, how much it shines, and 1 behind a picture.
    turns: array<vec4f, 3>,
    // Its colours, at the lower right and at the upper left.
    deep: array<vec4f, 3>,
    pale: array<vec4f, 3>,
}

@group(0) @binding(0) var<uniform> spark: Spark;

// How far it is from the middle to the edge of what is drawn. Goes with `REACH` in `spark.rs`.
const REACH: f32 = 1.7;
const TURN: f32 = 6.2831853;

struct Corner {
    @builtin(position) position: vec4f,
    @location(0) place: vec2f,
}

@vertex
fn spark_corner(@builtin(vertex_index) index: u32) -> Corner {
    let corner = vec2f(f32(index & 1u), f32(index >> 1u));
    let start = max(spark.place.xy, spark.clip.xy);
    let place = mix(start, max(min(spark.place.zw, spark.clip.zw), start), corner);
    let at = place / spark.room.xy;
    return Corner(vec4f(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0), place);
}

fn part(x: f32) -> f32 {
    return clamp(x, 0.0, 1.0);
}

fn parts(color: vec3f) -> vec3f {
    return clamp(color, vec3f(0.0), vec3f(1.0));
}

fn turned(p: vec2f, angle: f32) -> vec2f {
    let s = sin(angle);
    let c = cos(angle);
    return vec2f(c * p.x + s * p.y, c * p.y - s * p.x);
}

// How far it is to a star with four tips that are `reach` away. Its sides are arcs, and the larger they are, the straighter.
fn star(p: vec2f, reach: f32, arc: f32) -> f32 {
    var q = abs(p);
    if (q.y > q.x) {
        q = q.yx;
    }
    let middle = reach * arc;
    let v = q - middle;
    let tip = vec2f(reach - middle, -middle);
    if (v.x * tip.y < v.y * tip.x) {
        return length(q - vec2f(reach, 0.0));
    }
    return length(tip) - length(v);
}

fn chance(p: vec2f) -> f32 {
    return fract(sin(dot(p, vec2f(127.1, 311.7))) * 43758.5453);
}

fn noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let below = mix(chance(i), chance(i + vec2f(1.0, 0.0)), u.x);
    return mix(below, mix(chance(i + vec2f(0.0, 1.0)), chance(i + vec2f(1.0, 1.0)), u.x), u.y);
}

// A voice moves the outline of the big light.
fn ripple(q: vec2f) -> f32 {
    let t = spark.now.x;
    let a = atan2(q.y, q.x + select(0.0, 0.0001, q.x == 0.0));
    let around = 0.50 * sin(a * 2.0 + t * 2.3) + 0.36 * sin(a * 3.0 - t * 3.7 + 1.0) + 0.22 * sin(a * 5.0 + t * 5.3);
    return spark.waves.y * around;
}

// How far it is to one of the lights.
fn light(p: vec2f, which: u32) -> f32 {
    let at = spark.lights[which];
    let turn = spark.turns[which];
    if (at.z < 0.012) {
        return 9.0;
    }
    let stretch = vec2f(1.0 + turn.y, 1.0 - turn.y);
    let q = turned(p - at.xy, turn.x) / stretch;
    let unit = min(stretch.x, stretch.y);
    // On its way from a sparkle to a drop the star gets smaller under a skin that gets thicker, and its sides get straight.
    let pointed = at.w;
    let reach = at.z * 0.945 * pointed;
    var skin = at.z * mix(0.74, 0.055, pointed);
    if (which == 0u && spark.waves.y > 0.0) {
        skin += ripple(p - at.xy);
    }
    if (reach < 0.004) {
        return length(q) * unit - skin;
    }
    return star(q, reach, min(1.52 / (pointed * pointed * pointed), 60.0)) * unit - skin;
}

fn melted(a: f32, b: f32) -> f32 {
    let reach = max(spark.melts.x, 0.001);
    let h = max(reach - abs(a - b), 0.0) / reach;
    return min(a, b) - h * h * h * reach / 6.0;
}

// How far it is to all of them together, less than nothing inside.
fn body(p: vec2f) -> f32 {
    let picture = spark.melts.z;
    if (picture > 0.0) {
        // The two small ones go around the picture, so it hides them while they are behind it.
        let hidden = picture - length(p);
        let one = select(light(p, 1u), max(light(p, 1u), hidden), spark.turns[1].w > 0.5);
        let other = select(light(p, 2u), max(light(p, 2u), hidden), spark.turns[2].w > 0.5);
        return min(one, other);
    }
    return melted(melted(light(p, 0u), light(p, 1u)), light(p, 2u));
}

fn over(top: vec4f, below: vec4f) -> vec4f {
    return top + below * (1.0 - top.a);
}

@fragment
fn spark_light(in: Corner) -> @location(0) vec4f {
    let half = (spark.place.zw - spark.place.xy) * 0.5;
    let p = (in.place - spark.place.xy - half) / half * vec2f(REACH, -REACH);
    let pixel = spark.room.w;
    let t = spark.now.x;
    let loud = spark.now.y;
    let dark = spark.now.z;
    let small = spark.now.w;
    let flow = spark.melts.y;
    let picture = spark.melts.z;
    let way = spark.waves.x;
    let big = spark.lights[0];

    let far = body(p);
    let e = max(pixel * 0.75, 0.012);
    let slope = vec2f(
        body(p + vec2f(e, 0.0)) - body(p - vec2f(e, 0.0)),
        body(p + vec2f(0.0, e)) - body(p - vec2f(0.0, e)),
    ) / (2.0 * e);
    let inside = part(0.5 - far / pixel);

    // It is as steep as a drop is here: upright at its edge, and flat in the middle.
    let steep = part(1.0 + far / (mix(0.66, 0.24, big.w) * max(big.z, 0.3)));
    let bent = slope * steep;

    // Sound runs through it in waves along its outline: from the edge to the middle while it listens, and from the middle
    // out and away while it speaks. They tilt the surface.
    let beat = far * 15.0 + way * t * 11.0;
    let run = loud * abs(way) * part(1.25 + far * 1.1);
    let wave = sin(beat) * run;
    let tilt = slope * cos(beat) * run * way;

    // The colours flow into each other where the lights meet.
    let stir = vec2f(noise(p * 1.9 + vec2f(t * 0.6, 0.0)), noise(p * 1.9 + vec2f(7.0, t * 0.5))) - 0.5;
    let q = p - bent * steep * 0.20 * flow + stir * 0.5 * flow - tilt * 0.07;
    var deep = vec3f(0.0);
    var pale = vec3f(0.0);
    var sum = 1e-30;
    var most = 0.0;
    var heat = 0.0;
    var upper = 0.0;
    var air = vec3f(0.0);
    var airs = 0.000001;
    for (var which = 0u; which < 3u; which++) {
        let at = spark.lights[which];
        if (at.z >= 0.012) {
            // What flows in the big one shows through it.
            let own = select(1.0, mix(1.0, 0.16, flow * (1.0 - big.w)), which == 0u);
            let much = exp(-mix(20.0, 15.0, flow) * light(q, which)) * own;
            deep += spark.deep[which].rgb * much;
            pale += spark.pale[which].rgb * much;
            sum += much;
            most = max(most, much);
            upper += much * dot(q - at.xy, vec2f(-0.6, 0.8)) / max(at.z, 0.05);
            let v = q - at.xy;
            heat += spark.turns[which].z * exp(-dot(v, v) / (at.z * at.z * 0.16));
            let glows = exp(-5.0 * light(p, which)) * at.z;
            air += mix(spark.deep[which].rgb, spark.pale[which].rgb, 0.35) * glows;
            airs += glows;
        }
    }
    deep /= sum;
    pale /= sum;

    // Each is pale at the upper left and deep at the lower right, as the icon is drawn.
    var color = mix(deep, pale, part(0.5 + upper / sum * 0.62));
    // Where two meet, they are brighter than either of them.
    let meet = part((1.0 - most / sum) * 2.0) * flow;
    color = mix(color, vec3f(1.0), pow(meet, 1.6) * 0.5);
    color = 1.0 - (1.0 - parts(color)) * exp(-(pale * 0.9 + 0.35) * (heat * 0.9 + max(wave, 0.0) * 0.8));

    // The edge catches light from above and a softer one from below, and takes a trace of the spectrum out of it.
    let bevel = mix(1.0, 0.4, small);
    let tilted = bent - tilt * 0.55;
    let upright = part(length(tilted));
    let out = tilted / max(length(tilted), 0.0001);
    let above = part(dot(out, vec2f(-0.45, 0.89)));
    let below = part(dot(out, vec2f(0.45, -0.89)));
    color += pow(upright, 5.0) * (above * 0.60 + below * 0.34 * pale) * bevel;
    let turn = atan2(out.y, out.x + select(0.0, 0.0001, out.x == 0.0)) / TURN + 0.1 + t * 0.04;
    let spectrum = 0.5 * cos(TURN * (vec3f(turn) - vec3f(0.0, 0.33, 0.67)));
    color += spectrum * pow(upright, 7.0) * 0.30 * bevel * flow;
    color -= pow(upright, 3.0) * (1.0 - above) * 0.09 * bevel;

    // A window is reflected in the drop.
    let from_big = p - big.xy;
    let shine = turned(from_big / max(big.z, 0.3) - vec2f(-0.27, 0.36), -0.62) * vec2f(4.2, 8.5);
    color += exp(-pow(dot(shine, shine), 1.6)) * 0.55 * (1.0 - big.w) * (1.0 - small) * select(1.0, 0.0, picture > 0.0);

    // It lights up what is around it. While it speaks, sound runs on out there.
    var beyond = max(far, 0.0);
    if (picture > 0.0) {
        beyond = max(min(far, length(p) - picture), 0.0);
    }
    let fade = part((REACH - 0.02 - length(p)) * 3.0);
    let halo = (exp(-beyond * 12.0) * 0.5 + exp(-beyond * 4.0) * 0.42) * spark.waves.z * mix(0.30, 0.62, dark) * fade;
    let sound = max(sin(beat), 0.0) * max(-way, 0.0) * loud * exp(-beyond * 3.2) * 0.55 * fade * step(0.0, far);

    // A glint, as the sun has one on glass.
    let g = abs(from_big);
    let glint = part(spark.waves.w * fade * (exp(-g.x * 3.0 - g.y * 34.0) + exp(-g.y * 3.0 - g.x * 34.0)));
    color = mix(parts(color), vec3f(1.0), glint);

    // Colours are multiplied with their alpha.
    let light = vec4f(parts(color), 1.0) * inside;
    let ray = vec4f(mix(pale, vec3f(1.0), 0.5 * dark), 1.0) * glint * 0.9;
    let around = over(ray, vec4f(air / airs, mix(1.0, 0.62, dark)) * part(halo + sound));
    return over(light, around) * spark.room.z;
}
