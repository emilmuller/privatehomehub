// Clouds move so slowly that nobody sees it when only one dot out of four is new in each picture. The others stay as they
// were, and every dot gets finer each time that it has its turn.
@group(0) @binding(1) var fresh: texture_2d<f32>;
@group(0) @binding(2) var before: texture_2d<f32>;
@group(0) @binding(3) var edge: sampler;

fn woven(in: Corner, much: vec2f) -> vec4f {
    let dot_ = floor(in.position.xy);
    let was = textureLoad(before, vec2i(dot_), 0);
    let aside = whose_turn();
    let has_turn = all((vec2u(dot_) & vec2u(1u)) == vec2u(aside));
    if has_turn { return mix(was, textureLoad(fresh, vec2i(dot_ * 0.5), 0), much.x); }
    if much.y <= 0.0 { return was; }
    // Something else is there all of a sudden, so what is new next to this one is better than what was here.
    let between = ((dot_ - aside) * 0.5 + 0.5) / vec2f(textureDimensions(fresh));
    return mix(was, textureSampleLevel(fresh, edge, between, 0.0), much.y);
}

@fragment
fn weave_clouds(in: Corner) -> @location(0) vec4f {
    return woven(in, view.weave.xy);
}

@fragment
fn weave_aurora(in: Corner) -> @location(0) vec4f {
    return woven(in, view.weave.zw);
}
