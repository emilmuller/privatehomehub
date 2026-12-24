// Puts everything together: the person in front, whatever is behind them, and the light on both.

struct Dressing {
    // The part of the picture that is shown: its upper left corner and its size.
    part: vec4<f32>,
    // The part of what is behind that is shown.
    behind: vec4<f32>,
    // 0: the room as it is. 1: the room, blurred. 2: something else.
    kind: u32,
    // How much of small spots on skin is gone.
    soft: f32,
    // How many times as bright the dark parts become.
    light: f32,
    light_behind: f32,
    // Where a soft light shines on somebody: its middle, how far it reaches, and how strong it is.
    lamp: vec4<f32>,
    // How much of the noise of a camera in the dark is gone.
    grain: f32,
    moment: f32,
    unused: vec2<f32>,
}

@group(0) @binding(0) var<uniform> dressing: Dressing;
@group(0) @binding(1) var between: sampler;
@group(0) @binding(2) var picture: texture_2d<f32>;
@group(0) @binding(3) var edge: texture_2d<f32>;
@group(0) @binding(4) var people: texture_2d<f32>;
@group(0) @binding(5) var room: texture_2d<f32>;
@group(0) @binding(6) var calm: texture_2d<f32>;
@group(0) @binding(7) var behind: texture_2d<f32>;

// As if there were more light: dark places get as much brighter as this says, and bright ones less and less, so that white
// stays white. The colours stay what they are.
fn lit(colour: vec3<f32>, gain: f32) -> vec3<f32> {
    let light = to_light(colour);
    let old = brightness(light);
    let brighter = light * gain / (1.0 + (gain - 1.0) * old);
    // Whatever would be more than white turns paler instead of changing its hue.
    let new_ = old * gain / (1.0 + (gain - 1.0) * old);
    let most = max(brighter.r, max(brighter.g, brighter.b));
    return to_colour(mix(brighter, vec3(new_), saturate((most - 1.0) / max(most - new_, 1e-4))));
}

fn calmed(colour: vec3<f32>, skin: vec4<f32>, how_much: f32) -> vec3<f32> {
    let bright = brightness(colour);
    return colour * mix(1.0, (skin.r * bright + skin.g) / max(bright, 1e-3), how_much);
}

@fragment
fn paint(place: Place) -> @location(0) vec4<f32> {
    let at = dressing.part.xy + place.uv * dressing.part.zw;
    let colour = textureSampleLevel(picture, between, at, 0.0).rgb;
    let line = textureSampleLevel(edge, between, at, 0.0);
    let share = smoothstep(0.04, 0.96, dot(line.rgb, colour) + line.a);

    // At the edge, the camera saw a mix of somebody and their room. Both are around there without the other one, which
    // tells what the person's part of the mix was.
    let near_people = textureSampleLevel(people, between, at, 0.0);
    let near_room = textureSampleLevel(room, between, at, 0.0);
    let own = near_people.rgb / max(near_people.a, 1e-3);
    let other = near_room.rgb / max(near_room.a, 1e-3);
    let unmixed = clamp(own + share * (colour - share * own - (1.0 - share) * other), vec3(0.0), vec3(1.0));
    let sure = smoothstep(0.02, 0.1, near_people.a) * smoothstep(0.02, 0.1, near_room.a);
    var person = mix(colour, unmixed, sure);

    let skin = textureSampleLevel(calm, between, at, 0.0);
    person = calmed(person, skin, max(dressing.soft * skin.b, dressing.grain));

    let aspect = vec2<f32>(textureDimensions(picture));
    let away = (at - dressing.lamp.xy) * vec2(aspect.x / aspect.y, 1.0) / max(dressing.lamp.z, 1e-3);
    let lamp = dressing.lamp.w * exp(-dot(away, away));
    person = lit(person, dressing.light * (1.0 + lamp));

    var back = lit(calmed(colour, skin, dressing.grain), dressing.light_behind);
    if dressing.kind > 0u {
        let from_ = select(dressing.behind.xy + place.uv * dressing.behind.zw, at, dressing.kind == 1u);
        let there = textureSampleLevel(behind, between, from_, 0.0);
        back = lit(to_colour(there.rgb / max(there.a, 1e-6)), dressing.light_behind);
        // Light from behind comes around the edge a little.
        person = mix(person, max(person, back), 0.25 * (1.0 - share));
    }
    // Without a grain finer than one step of brightness, a blurred wall would show stripes.
    let grain = fract(52.9829189 * fract(dot(place.at.xy + dressing.moment, vec2(0.06711056, 0.00583715)))) - 0.5;
    return vec4(mix(back, person, share) + grain / 255.0, 1.0);
}
