// Glass over what a window has drawn so far. What is behind is made smaller and smaller, and the glass looks at the size
// that is as soft as it should be. Its edge is round, and bends and reflects light the way real glass of that shape does.
//
// `glass.hlsl` is made from this file, see `examples/translate.rs`.

// Goes with `Pane` in `pane.rs`.
struct Pane {
    // Left, top, right and bottom in pixels, and what of that may be drawn on.
    place: vec4f,
    clip: vec4f,
    // The radius of each corner: upper left, upper right, lower right, lower left.
    corners: vec4f,
    // The colour of the glass, and how much of it there is.
    tint: vec4f,
    // What is behind it where the window has nothing.
    ground: vec4f,
    // The most and the least light that comes through, how much of light and dark the frosted part lets through, and how
    // many times what is behind was halved.
    tone: vec4f,
    // How much of red, green and blue the frosted part lets through, and what the light that it holds back becomes, from 0
    // for black to 1 for white.
    through: vec4f,
    // How wide the round edge is, how much higher the middle is than the edge, how thick the edge itself is, and how much
    // it shines.
    edge: vec4f,
    // How far down the shadow falls, how soft and how dark it is, and how dark the line around the glass.
    shadow: vec4f,
    // Where light falls on it, counted from the upper left corner, how far that reaches, and how bright it is.
    light: vec4f,
    // The colour of that light, and how much there is of all of this.
    glow: vec4f,
    // Pixels for each unit of length, what is behind it (0 for the window, 1 for nothing, 2 for the screen), how much more
    // it slows down blue light than red, and how much of the sky it reflects.
    unit: vec4f,
    // How large the window is, and the picture that the halves are made from.
    room: vec4f,
}

// Goes with `Step` in `pane.rs`.
struct Step {
    // How large the picture before is, and how much of it the window fills.
    size: vec2f,
    filled: vec2f,
}

@group(0) @binding(0) var<uniform> pane: Pane;
// What the window has drawn, and the same in steps, each half as large as the one before.
@group(0) @binding(1) var sharp: texture_2d<f32>;
@group(0) @binding(2) var soft: texture_2d<f32>;
@group(0) @binding(3) var smoothly: sampler;

@group(1) @binding(0) var<uniform> step_from: Step;
@group(1) @binding(1) var before: texture_2d<f32>;
@group(1) @binding(2) var between: sampler;

const LUMINANCE: vec3f = vec3f(0.2126, 0.7152, 0.0722);

fn to_light(color: vec3f) -> vec3f {
    let low = color / 12.92;
    let high = pow((max(color, vec3f(0.0)) + 0.055) / 1.055, vec3f(2.4));
    return select(high, low, color <= vec3f(0.04045));
}

fn to_screen(light: vec3f) -> vec3f {
    let low = light * 12.92;
    let high = 1.055 * pow(max(light, vec3f(0.0)), vec3f(1.0 / 2.4)) - 0.055;
    return select(high, low, light <= vec3f(0.0031308));
}

// Colours are multiplied with their alpha, and light has to be worked out without it.
fn light_of(color: vec4f) -> vec4f {
    return vec4f(to_light(color.rgb / max(color.a, 0.0001)) * color.a, color.a);
}

// ---- Half as large ----

@vertex
fn whole(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let at = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0);
}

// Four looks between the pixels see sixteen of them, with weights of 1, 3, 3 and 1 in each direction. That is wide enough
// that nothing flickers when it moves.
fn half(place: vec2f) -> vec4f {
    let middle = place * 2.0;
    var sum = vec4f(0.0);
    for (var i = 0u; i < 4u; i++) {
        let corner = vec2f(f32(i & 1u), f32(i >> 1u)) * 1.5 - 0.75;
        let at = clamp(middle + corner, vec2f(0.5), step_from.filled - 0.5);
        sum += textureSampleLevel(before, between, at / step_from.size, 0.0);
    }
    return sum * 0.25;
}

@fragment
fn first_half(@builtin(position) place: vec4f) -> @location(0) vec4f {
    return light_of(half(place.xy));
}

@fragment
fn next_half(@builtin(position) place: vec4f) -> @location(0) vec4f {
    return half(place.xy);
}

// ---- The glass ----

struct Corner {
    @builtin(position) position: vec4f,
    @location(0) place: vec2f,
}

@vertex
fn glass_corner(@builtin(vertex_index) index: u32) -> Corner {
    let corner = vec2f(f32(index & 1u), f32(index >> 1u));
    // The shadow lies around the glass.
    let reach = select(0.0, pane.shadow.y * 3.0 + abs(pane.shadow.x), pane.shadow.z > 0.0) + 2.0 * pane.unit.x;
    let start = max(pane.place.xy - reach, pane.clip.xy);
    let end = max(min(pane.place.zw + reach, pane.clip.zw), start);
    let place = mix(start, end, corner);
    let at = place / pane.room.xy;
    return Corner(vec4f(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0), place);
}

// How far it is to the edge of a rectangle with round corners, which is less than nothing inside, and which way is out.
fn edge_of(at: vec2f, middle: vec2f, corners: vec4f) -> vec3f {
    let upper = select(corners.y, corners.x, at.x < 0.0);
    let lower = select(corners.z, corners.w, at.x < 0.0);
    let radius = min(select(lower, upper, at.y < 0.0), min(middle.x, middle.y));
    let side = select(vec2f(1.0), vec2f(-1.0), at < vec2f(0.0));
    let q = abs(at) - middle + radius;
    if (q.x > 0.0 && q.y > 0.0) {
        let far = length(q);
        return vec3f(far - radius, q / max(far, 0.0001) * side);
    }
    if (q.x > q.y) {
        return vec3f(q.x - radius, side.x, 0.0);
    }
    return vec3f(q.y - radius, 0.0, side.y);
}

// One of the halves, with weights that make it look round and not like a grid.
fn half_at(place: vec2f, halved: i32) -> vec4f {
    let smaller = exp2(-f32(halved));
    let size = pane.room.zw * smaller;
    // The window may end before this picture does.
    let last = max(pane.room.xy * smaller - 0.5, vec2f(0.5));
    let at = clamp(place * smaller, vec2f(0.5), last) - 0.5;
    let cell = floor(at);
    let f = at - cell;
    let g = 1.0 - f;
    let w0 = g * g * g / 6.0;
    let w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    let w3 = f * f * f / 6.0;
    let w2 = 1.0 - w0 - w1 - w3;
    let near = w0 + w1;
    let far = w2 + w3;
    let a = clamp(cell - 0.5 + w1 / near, vec2f(0.5), last) / size;
    let b = clamp(cell + 1.5 + w3 / far, vec2f(0.5), last) / size;
    let l = f32(halved - 1);
    return textureSampleLevel(soft, smoothly, a, l) * near.x * near.y
        + textureSampleLevel(soft, smoothly, vec2f(b.x, a.y), l) * far.x * near.y
        + textureSampleLevel(soft, smoothly, vec2f(a.x, b.y), l) * near.x * far.y
        + textureSampleLevel(soft, smoothly, b, l) * far.x * far.y;
}

fn sharp_at(place: vec2f) -> vec4f {
    let at = clamp(place, vec2f(0.5), pane.room.xy - 0.5) / pane.room.xy;
    return light_of(textureSampleLevel(sharp, smoothly, at, 0.0));
}

fn behind(place: vec2f, halved: f32) -> vec4f {
    let less = floor(halved);
    let share = halved - less;
    var nearer: vec4f;
    if (less < 1.0) {
        nearer = sharp_at(place);
    } else {
        nearer = half_at(place, i32(less));
    }
    if (share < 0.004) {
        return nearer;
    }
    return mix(nearer, half_at(place, i32(less) + 1), share);
}

// From 0 to 1 for whatever is not less than 0. What is `most` becomes 1, and dark and light keep their distance.
fn settle(light: f32, most: f32) -> f32 {
    return light * (1.0 + light / (most * most)) / (1.0 + light);
}

// Brings the light into the range that words on the glass need, and keeps the colour. However bright or dark it is
// behind, no more than `most` comes through, and no less than `least`.
fn calm(color: vec3f, most: f32, least: f32) -> vec3f {
    var calmed = clamp(color, vec3f(0.0), vec3f(1.0));
    let light = dot(calmed, LUMINANCE);
    if (most < 1.0) {
        calmed *= most * settle(light / most, 1.0 / most) / max(light, 0.0001);
    }
    let now = dot(calmed, LUMINANCE);
    if (least > 0.0) {
        let room = 1.0 - least;
        let dark = room * settle((1.0 - now) / room, 1.0 / room);
        calmed = 1.0 - (1.0 - calmed) * dark / max(1.0 - now, 0.0001);
    }
    return calmed;
}

// How much of a soft shadow there is `far` from its edge.
fn shade(far: f32, soft_by: f32) -> f32 {
    let x = abs(far) / (soft_by * 1.4142);
    let a = 1.0 + x * (0.278393 + x * (0.230389 + x * (0.000972 + x * 0.078108)));
    let whole = 1.0 - 1.0 / (a * a * a * a);
    return 0.5 - 0.5 * select(whole, -whole, far < 0.0);
}

// Moves each pixel by less than one step of the screen, so that soft colours have no bands.
fn grain(place: vec2f) -> f32 {
    return (fract(52.9829189 * fract(dot(place, vec2f(0.06711056, 0.00583715)))) - 0.5) / 255.0;
}

// How steep the glass is this far from its edge, from 0 to 1 across the round part, and how high it is there. Its outline
// is a superellipse, which is flat in the middle and gets round so softly that nobody sees where that begins. That is
// what light shines on.
fn surface(x: f32) -> vec2f {
    let left = 1.0 - clamp(x, 0.004, 1.0);
    let squared = left * left;
    let round = 1.0 - squared * squared;
    let steep = pane.edge.y / pane.edge.x * left * squared * pow(round, -0.75);
    return vec2f(steep, pane.edge.z + pane.edge.y * pow(round, 0.25));
}

// The same for the light that comes through, on a parabola. The other one begins upright and would show what is behind it
// upside down there. The same as `Edge::bend`.
fn lens_of(x: f32) -> vec2f {
    let left = 1.0 - clamp(x, 0.0, 1.0);
    return vec2f(2.0 * pane.edge.y / pane.edge.x * left, pane.edge.z + pane.edge.y * (1.0 - left * left));
}

// How far light that falls straight on glass of this shape is moved until it has come through, by the law of Snell. The
// glass slows it down by `index`.
fn bend(shape: vec2f, index: f32) -> f32 {
    let level = inverseSqrt(1.0 + shape.x * shape.x);
    let tilted = shape.x * level;
    let inside = tilted / index;
    let onward = sqrt(1.0 - inside * inside);
    return shape.y * (tilted * onward - level * inside) / (level * onward + tilted * inside);
}

const INDEX: f32 = 1.5;

// How much of its tone the glass has right at the edge, and how many of the halves that make it soft. `at_edge` in
// `pane.rs` and `blur.rs` say the same.
const CALM_AT_EDGE: f32 = 0.6;
const SOFT_AT_EDGE: f32 = 0.5;

// What a round edge reflects of what is above the window: a wide bright sky over its upper end, and one lamp. The lamp
// stands still, so what shines on a pane changes with where that is.
fn reflected(normal: vec3f, place: vec2f) -> vec2f {
    // Glass reflects the more, the flatter one looks at it.
    let glancing = 1.0 - normal.z;
    let squared = glancing * glancing;
    let share = 0.04 + 0.96 * squared * squared * glancing;
    // Where somebody who looks straight at the window sees that light come from.
    let came_from = 2.0 * normal.z * normal - vec3f(0.0, 0.0, 1.0);
    let sky = smoothstep(-0.35, 1.0, -came_from.y) + 0.22 * smoothstep(0.2, 1.0, came_from.y);
    let size = max(pane.room.x, pane.room.y);
    let lamp = normalize(vec3f(vec2f(0.38, -0.2) * pane.room.xy - place, 0.55 * size));
    let half_way = normalize(lamp + vec3f(0.0, 0.0, 1.0));
    let spark = pow(max(dot(normal, half_way), 0.0), 90.0);
    return vec2f(share * sky, spark);
}

@fragment
fn glass(in: Corner) -> @location(0) vec4f {
    let u = pane.unit.x;
    let middle = max((pane.place.zw - pane.place.xy) * 0.5, vec2f(0.5));
    let at = in.place - pane.place.xy - middle;
    let shape = edge_of(at, middle, pane.corners);
    let inside = clamp(0.5 - shape.x, 0.0, 1.0);

    // The shadow and the line around it are only where the glass is not, because one could see them through it.
    var dark = 0.0;
    if (inside < 1.0) {
        if (pane.shadow.z > 0.0) {
            let below = edge_of(at - vec2f(0.0, pane.shadow.x), middle, pane.corners).x;
            let near = edge_of(at - vec2f(0.0, u), middle, pane.corners).x;
            dark = pane.shadow.z * max(shade(below, pane.shadow.y), 0.55 * shade(near, 2.5 * u));
        }
        let line = clamp(0.5 + u - shape.x, 0.0, 1.0);
        dark = max(dark, pane.shadow.w * line);
    }
    dark *= 1.0 - inside;
    if (inside <= 0.0) {
        return vec4f(0.0, 0.0, 0.0, dark * pane.glow.a);
    }

    // The round part has rounder corners than the glass where those are sharp, so that nothing breaks along the diagonal.
    let width = clamp(pane.edge.x, 0.001, min(middle.x, middle.y));
    let lens = edge_of(at, middle, max(pane.corners, vec4f(width)));
    let dome = surface(-lens.x / width);
    var color = pane.tint.rgb;
    var covered = pane.tint.a;
    // The edge is a little clearer, so that one sees how it bends light. From there on the glass gets the rest of its
    // tone, which words need, and more slowly it gets as soft as it is where it is flat. So it is one piece, and nobody
    // sees where one ends and the other begins.
    let calmed = mix(CALM_AT_EDGE, 1.0, smoothstep(0.0, 0.55, -lens.x / width));
    let frosted = mix(SOFT_AT_EDGE, 1.0, smoothstep(0.0, 1.0, -lens.x / width));
    let toned = pane.tint.a * calmed;
    if (pane.unit.y > 1.5) {
        covered = toned;
    }
    if (pane.unit.y < 0.5) {
        let curve = lens_of(-lens.x / width);
        let bent = bend(curve, INDEX);
        let halved = pane.tone.w * frosted;
        var seen = behind(in.place - lens.yz * bent, halved);
        if (pane.unit.z > 0.0 && bent > 0.5 * u) {
            seen.r = behind(in.place - lens.yz * bend(curve, INDEX - 0.5 * pane.unit.z), halved).r;
            seen.b = behind(in.place - lens.yz * bend(curve, INDEX + 0.5 * pane.unit.z), halved).b;
        }

        // Where the window has nothing, the ground is behind the glass.
        let ground = pane.ground.a * (1.0 - seen.a);
        let there = seen.a + ground;
        color = (seen.rgb + to_light(pane.ground.rgb) * ground) / max(there, 0.0001);
        color = to_screen(color);
        let grey = dot(color, LUMINANCE);
        let through = mix(pane.through.w, grey, pane.tone.z) + (color - grey) * pane.through.rgb;
        color = mix(color, clamp(through, vec3f(0.0), vec3f(1.0)), calmed);
        color = to_light(mix(color, pane.tint.rgb, toned));
        color = to_screen(mix(color, calm(color, pane.tone.x, pane.tone.y), calmed));
        covered = there + toned * (1.0 - there);
    }

    let level = inverseSqrt(1.0 + dome.x * dome.x);
    let shines = reflected(vec3f(lens.yz * dome.x * level, level), in.place);
    // The very edge is cut, and that thin line catches light. It comes from the upper left, gets into the glass there and
    // out again at the opposite corner, so those two are bright and the others are hardly there.
    let inward = -shape.x / u;
    let rim = 1.0 - smoothstep(0.3, 1.3, inward);
    let along = dot(at / middle, vec2f(-0.5, -0.5));
    let caught = pow(min(abs(along) * 1.25, 1.0), 1.6) * select(0.62, 1.0, along > 0.0);
    // Next to it the glass is the steepest and lets the least through. That sets it off from what is around it.
    let held = pane.edge.w * 0.2 * exp(-max(inward - 0.6, 0.0) / 3.2) * (1.0 - 0.6 * caught);
    let bright = clamp(pane.edge.w * (rim * mix(0.16, 0.9, caught) + 0.12 * caught * exp(-inward / 5.0)
        + 0.35 * pane.unit.w * shines.x + 0.12 * shines.y), 0.0, 1.0);

    // The light under the pointer. It is brightest on the edge, which it makes shine.
    let far = length(in.place - pane.place.xy - pane.light.xy) / max(pane.light.z, 0.001);
    let spot = exp(-far * far * 2.0) * pane.light.w;
    let glow = clamp(spot * (0.20 + 0.55 * rim), 0.0, 1.0);

    // Each lies on the one before, and colours are multiplied with their alpha.
    var over = vec4f((color + grain(in.place)) * covered, covered);
    over = over * (1.0 - held) + vec4f(0.0, 0.0, 0.0, held);
    over = over * (1.0 - glow) + vec4f(pane.glow.rgb, 1.0) * glow;
    over = over * (1.0 - bright) + vec4f(bright);
    let body = over.a * inside;
    return vec4f(clamp(over.rgb, vec3f(0.0), vec3f(over.a)) * inside, body + dark * (1.0 - body)) * pane.glow.a;
}
