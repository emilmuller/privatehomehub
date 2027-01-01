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
    // 1 while drawing what it shows, 2 when `mirrored` has that, and 3 while drawing what is around a space. Then how large
    // one point of it is. Last, how many of the pictures in `around` are there.
    glass: vec4f,
    // Three for each space, beginning with what is outside: its lowest corner, its highest, and where it is seen from. Then
    // which is the first of those without a wall between them, how many they are, and whether there is a picture of it.
    spaces: array<vec4f, 96>,
}

@group(0) @binding(0) var<uniform> view: View;
// Four points for each face: paint, piece, kind and lamp that it is a part of; from, to and its space; its six lamps.
@group(0) @binding(1) var faces: texture_2d<f32>;
// Five for each paint: colour and shine; second colour and pattern; size, turned and clear; where the pattern begins; which
// of the photographed materials it is made of, how large that is, how deep its bumps are and how much its colour differs.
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

// A photographed material in each layer: how steep it is to the right and up, how rough, and how bright.
@group(0) @binding(11) var photos: texture_2d_array<f32>;
@group(0) @binding(12) var photo_sampler: sampler;
// What is around each space, in all directions. The smaller pictures are how rough surfaces mirror it, and the smallest is
// the light that comes from there.
@group(0) @binding(13) var around: texture_2d_array<f32>;

const MOST: f32 = 3.0;
// What is brighter than this is not in `around`.
const GLARE: f32 = 8.0;
// By day it is so much brighter outside than one sees it from a room, as eyes get used to both.
const OUTSIDE: f32 = 4.0;
// How many sizes it has.
const LEVELS: i32 = 6;
const METAL: i32 = -1;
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
    // Its last two lamps, and the space it is in: 0 outside.
    @location(6) @interpolate(flat, either) more: vec3i,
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
    out.more = vec3i(vec2i(more.xy), i32(face_part(face, 1).z));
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

struct Photo {
    slope: vec2f,
    rough: f32,
    // How much brighter than usual. Most points are between -1 and 1.
    bright: f32,
}

// The part of a photographed material that is at a point of it. `look` is the last part of a paint.
fn photo(at: vec2f, right: vec2f, up: vec2f, look: vec4f) -> Photo {
    var out: Photo;
    if look.x < 0.5 {
        return out;
    }
    let seen = textureSampleGrad(photos, photo_sampler, at / look.y, i32(look.x) - 1, right / look.y, up / look.y);
    out.slope = (seen.xy - 0.5) * (2.0 / 0.12) * look.z;
    out.rough = (seen.z - 0.5) * 2.0;
    out.bright = (seen.w - 0.5) / 0.16;
    return out;
}

// Turns by a quarter as often as `turns` says, so that no two tiles look the same.
fn turned(at: vec2f, turns: f32) -> vec2f {
    let way = i32(turns * 4.0);
    if way == 1 {
        return vec2f(-at.y, at.x);
    } else if way == 2 {
        return -at;
    } else if way == 3 {
        return vec2f(at.y, -at.x);
    }
    return at;
}

struct Surface {
    colour: vec3f,
    normal: vec3f,
    shine: f32,
    // From 0 for a mirror to 1 for cloth.
    rough: f32,
    metal: bool,
}

fn surface(in: Point, paint: i32) -> Surface {
    let one = textureLoad(paints, vec2i(0, paint), 0);
    let two = textureLoad(paints, vec2i(1, paint), 0);
    let three = textureLoad(paints, vec2i(2, paint), 0);
    let made_of = textureLoad(paints, vec2i(4, paint), 0);
    var out: Surface;
    out.colour = one.rgb;
    out.shine = one.a;
    out.metal = i32(made_of.x) == METAL;
    let normal = normalize(in.normal);
    out.normal = normal;
    // What is right and up on it.
    var right = vec3f(cos(three.z), sin(three.z), 0.0);
    var up = vec3f(-sin(three.z), cos(three.z), 0.0);
    if abs(normal.z) < 0.98 {
        right = normalize(cross(vec3f(0.0, 0.0, 1.0), normal));
        up = cross(normal, right);
    }
    let pattern = i32(two.a);
    let grows = pattern == 7 || pattern == 9;
    // What grows goes on around every edge, whichever way it looks there.
    let on = select(vec2f(dot(in.at, right), dot(in.at, up)), in.at.xy + vec2f(0.6, -0.8) * in.at.z, grows);
    let at = on - textureLoad(paints, vec2i(3, paint), 0).xy;
    let sharp = fwidth(at);
    let dx = dpdx(at);
    let dy = dpdy(at);
    let near = clamp(1.0 - max(sharp.x, sharp.y) * 60.0, 0.0, 1.0);
    let size = max(three.xy, vec2f(0.001));
    let second = two.rgb;
    var grain: Photo;
    var bend = vec2f(0.0);
    if pattern == 1 {
        // Planks beside each other, each row begins somewhere else, and each is from another part of the tree.
        let row = floor(at.x / size.x);
        let along = at.y / size.y + random(vec2f(row, 7.0));
        let plank = vec2f(row, floor(along));
        let tone = random(plank * 1.37 + 3.0);
        let flip = select(-1.0, 1.0, random(plank + 5.5) > 0.5);
        grain = photo(vec2f(at.x * flip, at.y) + vec2f(tone * 7.0, random(plank + 9.5) * 9.0), vec2f(dx.x * flip, dx.y), vec2f(dy.x * flip, dy.y), made_of);
        grain.slope.x *= flip;
        out.colour = mix(one.rgb, second, tone * 0.42 - grain.bright * made_of.w);
        let gap = vec2f(line(at.x / size.x, 0.0009 / size.x, sharp.x / size.x), line(along, 0.0007 / size.y, sharp.y / size.y));
        out.colour *= 1.0 - max(gap.x, gap.y) * 0.62;
    } else if pattern == 2 {
        let tile = at / size;
        let index = floor(tile);
        let tone = random(index + 0.5);
        let turn = random(index + 7.5);
        grain = photo(turned(at, turn) + vec2f(tone * 7.0, turn * 9.0), turned(dx, turn), turned(dy, turn), made_of);
        grain.slope = turned(grain.slope, 1.0 - turn);
        // Small tiles differ more from each other than large ones, and stones outside differ most.
        let outside = one.a < 0.1;
        let vary = select(mix(0.34, 0.1, smoothstep(0.06, 0.2, max(size.x, size.y))), 0.32, outside);
        out.colour = one.rgb * (1.0 + vary * (tone - 0.65)) * (1.0 + grain.bright * made_of.w);
        // They also lie further apart.
        let between = select(0.0016, 0.003, outside);
        let gap = vec2f(line(tile.x, between / size.x, sharp.x / size.x), line(tile.y, between / size.y, sharp.y / size.y));
        let joint = max(gap.x, gap.y);
        out.colour = mix(out.colour, second, joint * 0.85);
        out.shine *= 1.0 - joint;
        // The edges of a tile are a little round.
        let edge = (fract(tile) - 0.5) * 2.0;
        bend = sign(edge) * smoothstep(vec2f(1.0) - 0.008 / size, vec2f(1.0) - 0.002 / size, abs(edge)) * 0.35 * clamp(1.0 - sharp * 250.0, vec2f(0.0), vec2f(1.0));
    } else if pattern == 3 || pattern == 4 {
        let lying = pattern == 4;
        let across = select(at.x / size.x, at.y / size.y, lying);
        let step = select(size.x, size.y, lying);
        let edge = select(sharp.x, sharp.y, lying) / step;
        let board = floor(across);
        let tone = random(vec2f(board, 3.0));
        let other = random(vec2f(board, 8.0));
        let place = select(at, at.yx, lying) + vec2f(tone * 7.0, other * 9.0);
        grain = photo(place, select(dx, dx.yx, lying), select(dy, dy.yx, lying), made_of);
        grain.slope = select(grain.slope, grain.slope.yx, lying);
        // Boards differ from each other as much as what they are made of. Paint makes them all alike.
        out.colour = one.rgb * (1.0 + (1.8 * tone - 1.2) * made_of.w) * (1.0 + grain.bright * made_of.w);
        // Wide gaps are seen from further away.
        let wide = select(size.x, size.y, !lying);
        let joint = line(across, select(0.005, wide / 2.0, wide > 0.0015) / step, edge);
        out.colour = mix(out.colour, second, joint * 0.9);
        // Each board catches the light a little at its edges.
        let side = (fract(across) - 0.5) * 2.0;
        let round = pow(abs(side), 7.0) * sign(side) * 0.35 * clamp(1.0 - edge * 4.0, 0.0, 1.0);
        bend = select(vec2f(round, 0.0), vec2f(0.0, round), lying);
    } else if pattern == 5 {
        let along = at.x / size.x;
        let wave = sin(along * 6.2832);
        // The lower edge of a tile follows its wave.
        let row = at.y / size.y + 0.07 * wave;
        let tile = vec2f(floor(along), floor(row));
        let tone = random(tile + 0.5);
        let edge = sharp / size;
        let far = clamp(1.0 - max(edge.x, edge.y) * 1.2, 0.0, 1.0);
        grain = photo(at + vec2f(tone * 7.0, random(tile + 8.5) * 9.0), dx, dy, made_of);
        out.colour = mix(one.rgb, second, tone * 0.22 + 0.25 * noise(at * 1.3)) * (1.0 + grain.bright * made_of.w);
        // The edge of a row throws a shadow on the one below it.
        let shade = smoothstep(0.02, 0.3, fract(row));
        out.colour *= mix(0.86, mix(0.36, 1.0, shade), far) * mix(0.84, 0.72 + 0.28 * wave, far);
        bend = vec2f(cos(along * 6.2832) * 0.5, 0.2 - 0.3 * fract(row)) * far;
    } else if pattern == 6 {
        grain = photo(at, dx, dy, made_of);
        out.colour = mix(second, one.rgb, 0.62 + grain.bright * made_of.w);
    } else if pattern == 7 {
        // The same picture twice, at sizes that don't fit each other, so that one doesn't see it repeat.
        grain = photo(at, dx, dy, made_of);
        let again = photo(at.yx * 0.37 + 0.3, dx.yx * 0.37, dy.yx * 0.37, made_of);
        let spots = noise(at * 0.23) * 0.3 + noise(at * 0.7) * 0.3 + noise(at * 2.9) * 0.22 + noise(at * 13.0) * 0.18;
        let blade = grain.bright * 0.65 + again.bright * 0.35;
        out.colour = mix(second, one.rgb, clamp(spots * 0.9 + 0.1, 0.0, 1.0)) * max(1.0 + blade * made_of.w, 0.15);
    } else if pattern == 8 {
        // Every tile is another part of the same stone.
        let tile = at / size;
        let index = floor(tile);
        let tone = random(index + 0.5);
        let turn = random(index + 9.5);
        grain = photo(turned(at, turn) + vec2f(tone * 7.0, turn * 9.0), turned(dx, turn), turned(dy, turn), made_of);
        grain.slope = turned(grain.slope, 1.0 - turn);
        out.colour = mix(second, one.rgb, 0.5 + (tone - 0.5) * 0.24 + grain.bright * made_of.w);
        let gap = vec2f(line(tile.x, 0.0013 / size.x, sharp.x / size.x), line(tile.y, 0.0013 / size.y, sharp.y / size.y));
        out.colour *= 1.0 - max(gap.x, gap.y) * 0.45;
    } else if pattern == 9 {
        let clump = in.at / size.x;
        let large = space_noise(clump) * 0.5 + space_noise(clump * 2.7 + 5.0) * 0.3 + space_noise(clump * 6.1) * 0.2;
        // Leaves that are smaller than a point would only flicker.
        let coarse = max(sharp.x, sharp.y);
        let fine = vec3f(space_noise(in.at * 9.0), space_noise(in.at * 24.0), space_noise(in.at * 61.0)) - 0.5;
        let seen = clamp(1.4 - coarse * vec3f(9.0, 24.0, 61.0) * 2.6, vec3f(0.0), vec3f(1.0)) * vec3f(0.45, 0.5, 0.5);
        grain = photo(at, dx, dy, made_of);
        let leaf = dot(fine, seen) + grain.bright * made_of.w;
        // It is as dark between the leaves as the second colour is darker.
        let deep = clamp(1.6 - 1.6 * dot(second, vec3f(1.0)) / dot(one.rgb, vec3f(1.0)), 0.0, 0.8);
        out.colour = mix(second, one.rgb, clamp(0.5 + (large - 0.5) * 1.5 + leaf * 0.7, 0.0, 1.0)) * (1.0 + leaf * deep);
    } else {
        grain = photo(at, dx, dy, made_of);
        out.colour *= 1.0 + grain.bright * made_of.w;
    }
    out.colour = max(out.colour, vec3f(0.0));
    out.rough = clamp(1.0 - 1.25 * out.shine + grain.rough * 0.45, 0.04, 1.0);
    let slope = grain.slope + bend;
    out.normal = normalize(normal + right * slope.x + up * slope.y);
    return out;
}

// A picture of all directions: eight triangles of a globe, folded flat to a square. Each of its sizes has one point more on
// every side, so that it goes on evenly there.
fn around_at(direction: vec3f, space: i32, level: i32) -> vec3f {
    let flat = direction / (abs(direction.x) + abs(direction.y) + abs(direction.z));
    let folded = (1.0 - abs(flat.yx)) * select(vec2f(-1.0), vec2f(1.0), flat.xy >= vec2f(0.0));
    let place = select(flat.xy, folded, flat.z < 0.0) * 0.5 + 0.5;
    let size = f32(textureDimensions(around, level).x);
    return textureSampleLevel(around, smooth_light, (place * (size - 2.0) + 1.0) / size, space, f32(level)).rgb * GLARE;
}

// Which two spaces a point is in, and how much of the second one. Only where there is no wall between two rooms, a point is
// in both of them.
struct Within {
    spaces: vec2i,
    second: f32,
}

fn within(at: vec3f, space: i32) -> Within {
    var out: Within;
    out.spaces = vec2i(space);
    if space < 1 {
        return out;
    }
    let first = i32(view.spaces[space * 3].w);
    var most = vec2f(-1.0);
    for (var one = first; one < first + i32(view.spaces[space * 3 + 1].w); one++) {
        let off = max(max(view.spaces[one * 3].xy - at.xy, at.xy - view.spaces[one * 3 + 1].xy), vec2f(0.0));
        let share = 1.0 - length(off) / 1.2 + select(0.0, 0.001, one == space);
        if share > most.x {
            most = vec2f(share, most.x);
            out.spaces = vec2i(one, out.spaces.x);
        } else if share > most.y {
            most.y = share;
            out.spaces.y = one;
        }
    }
    let shares = max(most, vec2f(0.0));
    out.second = shares.y / max(shares.x + shares.y, 0.001);
    return out;
}

// The light that comes to a surface from all directions it looks at.
fn light_around(normal: vec3f, here: Within) -> f32 {
    var light = around_at(normal, here.spaces.x, LEVELS - 1);
    if here.second > 0.01 {
        light = mix(light, around_at(normal, here.spaces.y, LEVELS - 1), here.second);
    }
    return dot(light, vec3f(0.2126, 0.7152, 0.0722));
}

// What a surface mirrors. The picture was taken in the middle of its space, so that what is at its walls has to be moved.
fn mirrored_in(at: vec3f, to: vec3f, rough: f32, space: i32) -> vec3f {
    var direction = to;
    if space > 0 {
        let safe = select(to, vec3f(1e-5), abs(to) < vec3f(1e-5));
        let ends = max((view.spaces[space * 3].xyz - at) / safe, (view.spaces[space * 3 + 1].xyz - at) / safe);
        direction = at + to * max(min(ends.x, min(ends.y, ends.z)), 0.0) - view.spaces[space * 3 + 2].xyz;
    }
    let level = sqrt(rough) * f32(LEVELS - 2);
    let low = i32(floor(level));
    return mix(around_at(direction, space, low), around_at(direction, space, min(low + 1, LEVELS - 2)), fract(level));
}

fn mirrored_at(at: vec3f, to: vec3f, rough: f32, here: Within) -> vec3f {
    let first = mirrored_in(at, to, rough, here.spaces.x);
    if here.second < 0.01 {
        return first;
    }
    return mix(first, mirrored_in(at, to, rough, here.spaces.y), here.second);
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
    var soft = light;
    let normal = normalize(in.normal);
    let space = in.more.z;
    // Whether there is already a picture of what is around it.
    let known = space >= 0 && f32(space) < view.glass.w && view.spaces[space * 3 + 2].w > 0.5;
    let here = within(in.at, space);
    if !bare {
        let bright_one = one * one * MOST;
        let bright_two = two * two * MOST;
        light = day * day * MOST * view.sky.rgb;
        light += lamp(in.lamps.x) * bright_one.r + lamp(in.lamps.y) * bright_one.g + lamp(in.lamps.z) * bright_one.b;
        light += lamp(in.lamps.w) * bright_two.r + lamp(in.more.x) * bright_two.g + lamp(in.more.y) * bright_two.b;
        // Bumps are brighter on the side where the light comes from.
        if known {
            light *= clamp(light_around(paint.normal, here) / max(light_around(normal, here), 1e-4), 0.5, 1.6);
        } else {
            light *= 1.0 + 0.5 * dot(paint.normal - normal, vec3f(0.4, 0.3, 0.6));
        }
        soft = light;
        let faces_sun = dot(paint.normal, view.sun.xyz);
        if view.sun.w > 0.0 && dot(normal, view.sun.xyz) > 0.0 && faces_sun > 0.0 {
            let reaches = sun_reaches(in.at, normal);
            light += view.sun_colour.rgb * (view.sun.w * faces_sun * reaches);
            let half = normalize(look + view.sun.xyz);
            let wide = pow(max(paint.rough, 0.12), 4.0);
            let facing = max(dot(paint.normal, half), 0.0);
            let spread = facing * facing * (wide - 1.0) + 1.0;
            gloss = min(wide / (spread * spread) * 0.25, 40.0) * faces_sun * reaches * view.sun.w;
        }
    } else if in.look.w == 0 && kind == CAP {
        light = view.cut.rgb * 0.9;
    }
    if kind == CLEAR {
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
            var around = sky_towards(to) * vec3f(0.36, 0.38, 0.41);
            if view.glass.w > 0.0 && view.spaces[2].w > 0.5 {
                around = mirrored_in(in.at, to, 0.0, 0) * 0.32;
                around = mix(vec3f(dot(around, vec3f(0.2126, 0.7152, 0.0722))), around, 0.7);
            }
            return vec4f(developed(around), clamp(0.7 * smoothstep(0.05, 0.5, view.sky.g) + mirrored, 0.08, 0.95));
        }
        // By day it is so much brighter outside that one hardly sees the room in the glass.
        let day = smoothstep(0.05, 0.5, view.sky.g);
        let share = clamp(0.08 + mirrored, 0.0, 0.85) * mix(1.0, 0.25, day);
        if known && space > 0 {
            return vec4f(developed(mirrored_at(in.at, to, 0.0, here) * mix(1.0, 0.7, day)), share);
        }
        return vec4f(developed(sky_towards(to)), share);
    }
    var colour = paint.colour * light;
    if in.look.z >= 0 {
        // The bulb itself. It is white when it is off.
        let on = view.lamps[in.look.z].rgb;
        let facing = abs(dot(normalize(in.normal), look));
        colour = paint.colour * (view.sky.rgb * (0.72 + 0.42 * facing) + on * (0.95 + 0.8 * facing));
    } else if !bare {
        let facing = max(dot(paint.normal, look), 0.001);
        // How much is mirrored from straight ahead. Metal has no colour but that of what it mirrors.
        let least = select(vec3f(0.04), paint.colour, paint.metal);
        // How much of it there is when a surface is rough: a fit to what was measured, by Brian Karis.
        let r = paint.rough * vec4f(-1.0, -0.0275, -0.572, 0.022) + vec4f(1.0, 0.0425, 1.04, -0.04);
        let bend = min(r.x * r.x, exp2(-9.28 * facing)) * r.x + r.y;
        let share = vec2f(-1.04, 1.04) * bend + r.zw;
        let mirrors = least * share.x + share.y;
        let to = reflect(-look, paint.normal);
        var seen = vec3f(dot(soft, vec3f(0.333)));
        if known {
            // Where little light gets to, there is also less to mirror.
            let dark = clamp(dot(soft, vec3f(0.2126, 0.7152, 0.0722)) / max(light_around(normal, here), 1e-4) * 1.6, 0.0, 1.0);
            seen = mirrored_at(in.at, to, paint.rough, here) * mix(1.0, dark, 0.35 + 0.65 * paint.rough);
        } else if space <= 0 {
            seen = mix(seen, sky_towards(to), 0.35) * min(seen.r, 1.0);
        }
        colour = select(colour, vec3f(0.0), paint.metal) * (1.0 - share.y) + seen * mirrors + view.sun_colour.rgb * gloss * least;
    }
    let far = length(in.at.xy - view.middle.xy);
    let fade = smoothstep(view.middle.z, view.middle.w, far);
    if view.glass.x == 3.0 {
        return vec4f(colour / GLARE * select(1.0, OUTSIDE, in.more.z == 0 && view.sky.w > 0.5), 1.0 - fade);
    }
    return vec4f(developed(colour), 1.0 - fade);
}
