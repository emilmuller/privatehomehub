// Draws a home. The light is worked out before, see light.rs, so there is only little to do for each point: how bright the
// day is there and how bright each lamp, times how bright both are right now. Only the sun is drawn anew when it moves.

struct View {
    clip: mat4x4f,
    // From a place to the picture of what the sun sees, all from 0 to 1.
    sun_sees: mat4x4f,
    // Where the eye is, and 1 when nothing is cut.
    eye: vec4f,
    // Where the sun is, and how strong.
    sun: vec4f,
    sun_colour: vec4f,
    // The light of the sky, and how much one is inside, from 0 to 1. There the day only comes in through the windows.
    sky: vec4f,
    // The light on what is cut.
    cut: vec4f,
    // The middle of the house, and from how far away on everything fades into what was drawn before.
    middle: vec4f,
    // How high each piece reaches: -100 if it is gone, 1000 if it is whole, and 2000 if there is also something on top of it.
    heights: array<vec4f, 128>,
    lamps: array<vec4f, 32>,
    // The plane of the mirror that one looks into.
    mirror: vec4f,
    // 1 while drawing what it shows, and 2 when `mirrored` has that. Then how large one point of it is.
    glass: vec4f,
}

@group(0) @binding(0) var<uniform> view: View;
// Four points for each face: paint, piece, kind and lamp that it is a part of; from and to; its six lamps.
@group(0) @binding(1) var faces: texture_2d<f32>;
// Four for each paint: colour and shine; second colour and pattern; size, turned and clear; where the pattern begins.
@group(0) @binding(2) var paints: texture_2d<f32>;
@group(0) @binding(3) var day_light: texture_2d<f32>;
@group(0) @binding(4) var lamps_one: texture_2d<f32>;
@group(0) @binding(5) var lamps_two: texture_2d<f32>;
@group(0) @binding(6) var smooth_light: sampler;
@group(0) @binding(7) var sun_depth: texture_depth_2d;
@group(0) @binding(8) var sun_sampler: sampler_comparison;
@group(0) @binding(9) var room_light: texture_2d<f32>;
// What the mirror shows, drawn from behind it, so that each point is where one sees it.
@group(0) @binding(10) var mirrored: texture_2d<f32>;

const MOST: f32 = 3.0;
const PLAIN: i32 = 0;
const CAP: i32 = 1;
const LINTEL: i32 = 2;
const CEILING: i32 = 3;
const JOINT: i32 = 4;
const CLEAR: i32 = 5;

struct Point {
    @builtin(position) clip: vec4f,
    // Within the triangle also at its edges. Otherwise the sun shines on points that are already behind a wall.
    @location(0) @interpolate(perspective, centroid) at: vec3f,
    @location(1) normal: vec3f,
    @location(2) @interpolate(perspective, centroid) light: vec2f,
    // How high its piece reaches.
    @location(3) @interpolate(flat, either) height: f32,
    // Paint, kind, lamp that it is a part of, whether it is cut here.
    @location(4) @interpolate(flat, either) look: vec4i,
    @location(5) @interpolate(flat, either) lamps: vec4i,
    @location(6) @interpolate(flat, either) more_lamps: vec2i,
}

fn face_part(face: u32, part: i32) -> vec4f {
    let place = i32(face) * 4 + part;
    return textureLoad(faces, vec2i(place % 1024, place / 1024), 0);
}

@vertex
fn point(@location(0) at: vec3f, @location(1) normal: vec4f, @location(2) light: vec2f, @location(3) face: u32) -> Point {
    let look = face_part(face, 0);
    let kind = i32(look.z);
    let piece = i32(look.y);
    let height = view.heights[piece / 4][piece % 4];
    var here = at;
    var cut = 0;
    if kind == CAP || kind == LINTEL {
        let gap = face_part(face, 1);
        if height < at.z {
            here.z = height;
            cut = 1;
        }
        if kind == LINTEL && height < gap.y {
            here.z = min(height, gap.x - 0.01);
        }
    }
    // Something else is on top of it. Otherwise its edge would show through the outside of the wall.
    let covered = height > 1500.0 && (kind == LINTEL || kind == CAP && i32(look.x) == 0);
    // A pane that is in a room mirrors what is around it instead of the sky.
    if kind == CLEAR && face_part(face, 1).x > 0.5 {
        cut = 1;
    }
    let lamps = face_part(face, 2);
    let more = face_part(face, 3);
    var out: Point;
    out.clip = view.clip * vec4f(here, 1.0);
    if height < -50.0 || covered || kind == JOINT && view.eye.w > 0.5 {
        out.clip = vec4f(0.0, 0.0, 2.0, 1.0);
    }
    out.at = here;
    out.normal = normal.xyz;
    out.light = light * (65535.0 / 16.0);
    out.height = select(height, 1000.0, kind == CAP || kind == LINTEL);
    // Everything that is cut looks the same there, like the walls. That is the first paint.
    out.look = vec4i(select(i32(look.x), 0, cut == 1 && kind != CLEAR), kind, i32(look.w), cut);
    out.lamps = vec4i(lamps);
    out.more_lamps = vec2i(more.xy);
    return out;
}

// What the sun sees of the whole house, with its roof on.
@vertex
fn sun_point(@location(0) at: vec3f) -> @builtin(position) vec4f {
    return view.clip * vec4f(at, 1.0);
}

@fragment
fn sun_shade() {}

fn random(at: vec2f) -> f32 {
    var p = fract(at * vec2f(0.1031, 0.1030));
    p += dot(p, p.yx + 33.33);
    return fract((p.x + p.y) * p.x);
}

// The same in space: what grows looks alike from every side.
fn space_noise(at: vec3f) -> f32 {
    let layer = floor(at.z);
    let between = smoothstep(0.0, 1.0, at.z - layer);
    return mix(noise(at.xy + layer * vec2f(17.3, 31.7)), noise(at.xy + (layer + 1.0) * vec2f(17.3, 31.7)), between);
}

fn noise(at: vec2f) -> f32 {
    let cell = floor(at);
    let share = fract(at);
    let soft = share * share * (3.0 - 2.0 * share);
    let low = mix(random(cell), random(cell + vec2f(1.0, 0.0)), soft.x);
    let high = mix(random(cell + vec2f(0.0, 1.0)), random(cell + vec2f(1.0, 1.0)), soft.x);
    return mix(low, high, soft.y);
}

// How much of a thin line at every whole number is in a point. `sharp` is how far it is from one point to the next.
fn line(at: f32, half: f32, sharp: f32) -> f32 {
    let far = abs(fract(at + 0.5) - 0.5);
    let edge = max(sharp, 1e-5);
    let inside = clamp((half - far) / edge + 0.5, 0.0, 1.0);
    return inside * clamp(half * 2.0 / edge, 0.0, 1.0);
}

struct Surface {
    colour: vec3f,
    normal: vec3f,
    shine: f32,
}

fn surface(in: Point, paint: i32) -> Surface {
    let one = textureLoad(paints, vec2i(0, paint), 0);
    let two = textureLoad(paints, vec2i(1, paint), 0);
    let three = textureLoad(paints, vec2i(2, paint), 0);
    var out: Surface;
    out.colour = one.rgb;
    out.shine = one.a;
    let normal = normalize(in.normal);
    out.normal = normal;
    // What is right and up on it.
    var right = vec3f(cos(three.z), sin(three.z), 0.0);
    var up = vec3f(-sin(three.z), cos(three.z), 0.0);
    if abs(normal.z) < 0.98 {
        right = normalize(cross(vec3f(0.0, 0.0, 1.0), normal));
        up = cross(normal, right);
    }
    let grows = i32(two.a) == 7 || i32(two.a) == 9;
    // What grows goes on around every edge, whichever way it looks there.
    let on = select(vec2f(dot(in.at, right), dot(in.at, up)), in.at.xy + vec2f(0.6, -0.8) * in.at.z, grows);
    let at = on - textureLoad(paints, vec2i(3, paint), 0).xy;
    let sharp = fwidth(at);
    let near = clamp(1.0 - max(sharp.x, sharp.y) * 60.0, 0.0, 1.0);
    let size = max(three.xy, vec2f(0.001));
    let pattern = i32(two.a);
    let second = two.rgb;
    if pattern == 1 {
        // Planks beside each other, each row begins somewhere else.
        let row = floor(at.x / size.x);
        let along = at.y / size.y + random(vec2f(row, 7.0));
        let plank = vec2f(row, floor(along));
        let tone = random(plank * 1.37 + 3.0);
        let grain = noise(vec2f(at.x * 90.0 + tone * 40.0, at.y * 3.0)) * 0.6 + noise(vec2f(at.x * 260.0, at.y * 9.0 + tone * 9.0)) * 0.4;
        out.colour = mix(one.rgb, second, tone * 0.42 + (grain - 0.5) * 0.35 * near);
        let joint = max(line(at.x / size.x, 0.0012 / size.x, sharp.x / size.x), line(along, 0.0012 / size.y, sharp.y / size.y));
        out.colour *= 1.0 - joint * 0.5;
        out.shine *= 0.8 + 0.4 * grain;
    } else if pattern == 2 {
        let tile = at / size;
        let tone = random(floor(tile) + 0.5);
        let cloud = noise(at * 5.0 + tone * 30.0) * 0.6 + noise(at * 17.0 + tone * 70.0) * 0.4;
        // Small tiles differ more from each other than large ones.
        let vary = mix(0.34, 0.1, smoothstep(0.06, 0.2, max(size.x, size.y)));
        out.colour = one.rgb * (1.0 + vary * (tone - 0.65)) * (0.9 + 0.2 * cloud);
        let joint = max(line(tile.x, 0.002 / size.x, sharp.x / size.x), line(tile.y, 0.002 / size.y, sharp.y / size.y));
        out.colour = mix(out.colour, second, joint * 0.85);
        out.shine *= 1.0 - joint;
    } else if pattern == 3 || pattern == 4 {
        let across = select(at.x / size.x, at.y / size.y, pattern == 4);
        let step = select(size.x, size.y, pattern == 4);
        let edge = select(sharp.x, sharp.y, pattern == 4) / step;
        let long = select(at.y, at.x, pattern == 4);
        let tone = random(vec2f(floor(across), 3.0));
        let grain = noise(vec2f(across * step * 70.0 + tone * 50.0, long * 2.5));
        out.colour = one.rgb * (0.88 + 0.18 * tone) * (0.93 + 0.14 * mix(0.5, grain, near));
        // Wide gaps are seen from further away.
        let joint = line(across, 0.005 / step, edge);
        out.colour = mix(out.colour, second, joint * 0.9);
        // Each board catches the light a little at its edges.
        let bend = (fract(across) - 0.5) * 2.0;
        let turn = select(right, up, pattern == 4);
        out.normal = normalize(normal + turn * pow(abs(bend), 7.0) * sign(bend) * 0.35 * clamp(1.0 - edge * 4.0, 0.0, 1.0));
    } else if pattern == 5 {
        let row = at.y / size.y;
        let along = at.x / size.x + 0.5 * (floor(row) % 2.0) * 0.0;
        let tile = vec2f(floor(along), floor(row));
        let tone = random(tile + 0.5);
        let wave = sin(along * 6.2832);
        let edge = sharp / size;
        let far = clamp(1.0 - max(edge.x, edge.y) * 1.2, 0.0, 1.0);
        out.colour = mix(one.rgb, second, tone * 0.22 + 0.25 * noise(at * 1.3));
        // The edge of a row throws a shadow on the one below it.
        let shade = smoothstep(0.02, 0.3, fract(row));
        out.colour *= mix(0.86, mix(0.36, 1.0, shade), far) * mix(0.9, 0.8 + 0.2 * wave, far);
        out.normal = normalize(normal + right * cos(along * 6.2832) * 0.32 * far + up * (0.2 - 0.3 * fract(row)) * far);
    } else if pattern == 6 {
        let cloud = noise(at * 3.0 / size.x) * 0.5 + noise(at * 11.0 / size.x) * 0.3 + noise(at * 47.0 / size.x) * 0.2 * near + 0.1 * (1.0 - near);
        out.colour = mix(second, one.rgb, clamp(0.25 + cloud, 0.0, 1.0));
    } else if pattern == 7 {
        let spots = noise(at * 0.23) * 0.3 + noise(at * 0.7) * 0.3 + noise(at * 2.9) * 0.22 + noise(at * 13.0) * 0.18;
        let blade = mix(0.5, noise(at * vec2f(70.0, 55.0)), near);
        out.colour = mix(second, one.rgb, clamp(spots * 0.9 + blade * 0.3 - 0.05, 0.0, 1.0)) * (0.85 + 0.3 * blade);
    } else if pattern == 8 {
        // Every tile is another part of the same stone.
        let tile = at / size;
        let index = floor(tile);
        let tone = random(index + 0.5);
        let here = at + vec2f(tone * 37.0, random(index + 9.5) * 53.0);
        let bent = here + 0.11 * vec2f(noise(here * 3.1), noise(here * 2.7 + 11.0));
        let cloud = noise(bent * 2.1) * 0.34 + noise(bent * 5.3) * 0.26 + noise(bent * 13.0) * 0.21 + noise(bent * 34.0) * 0.19;
        // The grain: every size of it fades out before it gets smaller than a point.
        let coarse = max(sharp.x, sharp.y);
        let grains = vec3f(noise(here * 47.0), noise(here * 110.0), noise(here * 240.0)) - 0.5;
        let grain = dot(grains, clamp(1.5 - coarse * vec3f(47.0, 110.0, 240.0) * 2.2, vec3f(0.0), vec3f(1.0)) * vec3f(0.5, 0.45, 0.35));
        out.colour = mix(second, one.rgb, clamp((cloud - 0.5) * 1.15 + 0.5 + (tone - 0.5) * 0.3 + grain, 0.0, 1.0));
        let joint = max(line(tile.x, 0.0015 / size.x, sharp.x / size.x), line(tile.y, 0.0015 / size.y, sharp.y / size.y));
        out.colour *= 1.0 - joint * 0.4;
        out.shine *= 0.7 + 0.6 * cloud;
    } else if pattern == 9 {
        let clump = in.at / size.x;
        let large = space_noise(clump) * 0.5 + space_noise(clump * 2.7 + 5.0) * 0.3 + space_noise(clump * 6.1) * 0.2;
        // Leaves that are smaller than a point would only flicker.
        let coarse = max(sharp.x, sharp.y);
        let fine = vec3f(space_noise(in.at * 9.0), space_noise(in.at * 24.0), space_noise(in.at * 61.0)) - 0.5;
        let seen = clamp(1.4 - coarse * vec3f(9.0, 24.0, 61.0) * 2.6, vec3f(0.0), vec3f(1.0)) * vec3f(0.45, 0.5, 0.5);
        let leaf = dot(fine, seen);
        // It is as dark between the leaves as the second colour is darker.
        let deep = clamp(1.6 - 1.6 * dot(second, vec3f(1.0)) / dot(one.rgb, vec3f(1.0)), 0.0, 0.8);
        out.colour = mix(second, one.rgb, clamp(0.5 + (large - 0.5) * 1.5 + leaf * 0.7, 0.0, 1.0)) * (1.0 + leaf * deep);
    }
    return out;
}

fn sun_reaches(at: vec3f, normal: vec3f) -> f32 {
    let slope = 1.0 - max(dot(normal, view.sun.xyz), 0.0);
    let seen = view.sun_sees * vec4f(at + normal * (0.015 + 0.03 * slope), 1.0);
    let place = seen.xyz / seen.w;
    if place.x < 0.0 || place.y < 0.0 || place.x > 1.0 || place.y > 1.0 {
        return 1.0;
    }
    let step = 1.0 / vec2f(textureDimensions(sun_depth));
    var sum = 0.0;
    for (var x = -1; x <= 1; x++) {
        for (var y = -1; y <= 1; y++) {
            sum += textureSampleCompareLevel(sun_depth, sun_sampler, place.xy + vec2f(f32(x), f32(y)) * step * 1.3, place.z);
        }
    }
    return sum / 9.0;
}

fn sky_towards(direction: vec3f) -> vec3f {
    let up = clamp(direction.z, 0.0, 1.0);
    return mix(vec3f(0.95, 0.97, 1.0), vec3f(0.45, 0.62, 0.9), up) * view.sky.rgb;
}

// Keeps the colours of the paints true, and only bends what is brighter than white.
fn developed(light: vec3f) -> vec3f {
    let start = 0.76;
    let low = min(light.r, min(light.g, light.b));
    let offset = select(0.04, low - 6.25 * low * low, low < 0.08);
    var colour = light - offset;
    let peak = max(colour.r, max(colour.g, colour.b));
    if peak >= start {
        let rest = 1.0 - start;
        let bent = 1.0 - rest * rest / (peak + rest - start);
        colour *= bent / peak;
        colour = mix(colour, vec3f(bent), 1.0 - 1.0 / (0.15 * (peak - bent) + 1.0));
    }
    return select(1.055 * pow(max(colour, vec3f(0.0)), vec3f(1.0 / 2.4)) - 0.055, colour * 12.92, colour < vec3f(0.0031308));
}

fn lamp(index: i32) -> vec3f {
    return select(vec3f(0.0), view.lamps[max(index, 0)].rgb, index >= 0);
}

@fragment
fn shade(in: Point) -> @location(0) vec4f {
    if in.at.z > in.height + 0.0005 {
        discard;
    }
    let kind = in.look.y;
    let before = dot(vec4f(in.at, 1.0), view.mirror);
    if view.glass.x == 1.0 && before < 0.001 {
        discard;
    }
    let look = normalize(view.eye.xyz - in.at);
    let paint = surface(in, in.look.x);
    let is_mirror = paint.shine > 0.99 && in.look.w == 0;
    if is_mirror && view.glass.x > 0.5 && abs(before) < 0.06 && dot(normalize(in.normal), view.mirror.xyz) > 0.9 {
        if view.glass.x < 1.5 {
            discard;
        }
        return vec4f(textureSampleLevel(mirrored, smooth_light, in.clip.xy * view.glass.yz, 0.0).rgb * vec3f(0.94, 0.96, 0.955), 1.0);
    }
    let bare = kind == LINTEL || kind == JOINT || kind == CAP && in.look.x == 0 || kind == CLEAR && in.look.w == 0;
    var light = view.cut.rgb;
    let size = vec2f(textureDimensions(day_light));
    let above = textureSampleLevel(day_light, smooth_light, in.light / size, 0.0).rgb;
    let room = textureSampleLevel(room_light, smooth_light, in.light / size, 0.0).rgb;
    let day = mix(above, room, view.sky.w);
    let one = textureSampleLevel(lamps_one, smooth_light, in.light / size, 0.0).rgb;
    let two = textureSampleLevel(lamps_two, smooth_light, in.light / size, 0.0).rgb;
    var gloss = 0.0;
    if !bare {
        let bright_one = one * one * MOST;
        let bright_two = two * two * MOST;
        light = day * day * MOST * view.sky.rgb;
        light += lamp(in.lamps.x) * bright_one.r + lamp(in.lamps.y) * bright_one.g + lamp(in.lamps.z) * bright_one.b;
        light += lamp(in.lamps.w) * bright_two.r + lamp(in.more_lamps.x) * bright_two.g + lamp(in.more_lamps.y) * bright_two.b;
        let faces_sun = dot(paint.normal, view.sun.xyz);
        if view.sun.w > 0.0 && dot(normalize(in.normal), view.sun.xyz) > 0.0 && faces_sun > 0.0 {
            let reaches = sun_reaches(in.at, normalize(in.normal));
            light += view.sun_colour.rgb * (view.sun.w * faces_sun * reaches);
            let half = normalize(look + view.sun.xyz);
            gloss = pow(max(dot(paint.normal, half), 0.0), 60.0) * reaches * view.sun.w;
        } else {
            // Bent boards on the shady side still differ a little.
            light *= 1.0 + 0.5 * dot(paint.normal - normalize(in.normal), vec3f(0.4, 0.3, 0.6));
        }
    } else if in.look.w == 0 && kind == CAP {
        light = view.cut.rgb * 0.9;
    }
    if kind == CLEAR {
        let normal = normalize(in.normal);
        let facing = abs(dot(normal, look));
        let mirrored = 0.05 + 0.95 * pow(1.0 - facing, 5.0);
        if in.look.w == 1 {
            // Its own colour shows the more, the less one sees through it.
            let own = pow(1.0 - textureLoad(paints, vec2i(2, in.look.x), 0).w, 2.0);
            let around = clamp(mirrored, 0.0, 0.6);
            let all = own + around * (1.0 - own);
            let seen = paint.colour * light * own + light * vec3f(0.62, 0.68, 0.68) * (around * (1.0 - own));
            return vec4f(developed(seen / max(all, 0.001)), all);
        }
        let to = reflect(-look, select(-normal, normal, dot(normal, look) > 0.0));
        // From outside one sees less of a room than of what is around the house. At night it is the other way round.
        if dot(normal, look) < 0.0 {
            let trees = vec3f(0.1, 0.108, 0.058) * (0.55 + 0.9 * noise(vec2f(atan2(to.y, to.x) * 9.0, to.z * 16.0)));
            let over = smoothstep(0.05, 0.4, to.z + 0.15 * noise(vec2f(atan2(to.y, to.x) * 14.0, 3.0)) - 0.05);
            let around = mix(trees * view.sky.rgb, sky_towards(to) * vec3f(0.36, 0.38, 0.41), over);
            return vec4f(developed(around), clamp(0.7 * smoothstep(0.05, 0.5, view.sky.g) + mirrored, 0.08, 0.95));
        }
        return vec4f(developed(sky_towards(to)), clamp(0.08 + mirrored, 0.0, 0.85));
    }
    var colour = paint.colour * light;
    if in.look.z >= 0 {
        // The bulb itself. It is white when it is off.
        let on = view.lamps[in.look.z].rgb;
        let facing = abs(dot(normalize(in.normal), look));
        colour = paint.colour * (view.sky.rgb * (0.72 + 0.42 * facing) + on * (0.95 + 0.8 * facing));
    } else if paint.shine > 0.01 {
        let facing = max(dot(paint.normal, look), 0.0);
        let mirrored = paint.shine * (0.04 + 0.96 * pow(1.0 - facing, 5.0)) + 0.55 * max(paint.shine - 0.6, 0.0);
        let bright = dot(light, vec3f(0.333));
        let around = mix(vec3f(bright), sky_towards(reflect(-look, paint.normal)), 0.35) * min(bright, 1.0);
        colour = mix(colour, around, clamp(mirrored, 0.0, 1.0) * 0.6) + view.sun_colour.rgb * gloss * paint.shine * 0.6;
    }
    let far = length(in.at.xy - view.middle.xy);
    let fade = smoothstep(view.middle.z, view.middle.w, far);
    return vec4f(developed(colour), 1.0 - fade);
}
