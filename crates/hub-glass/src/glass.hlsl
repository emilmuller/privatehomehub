// Made from glass.wgsl by `cargo run -p hub-glass --example translate`.

struct Pane {
    float4 place;
    float4 clip_;
    float4 corners;
    float4 tint;
    float4 ground;
    float4 tone;
    float4 through;
    float4 edge;
    float4 shadow;
    float4 light;
    float4 glow;
    float4 unit;
    float4 room;
};

struct Step {
    float2 size;
    float2 filled;
};

struct Corner {
    float4 position : SV_Position;
    float2 place : LOC0;
};

static const float3 LUMINANCE = float3(0.2126, 0.7152, 0.0722);
static const float INDEX = 1.5;

cbuffer pane : register(b4) { Pane pane; }
Texture2D<float4> sharp : register(t8);
Texture2D<float4> soft : register(t9);
SamplerState smoothly : register(s4);
cbuffer step_from : register(b5) { Step step_from; }
Texture2D<float4> before : register(t10);
SamplerState between : register(s4);

struct FragmentInput_first_half {
    float4 place_8 : SV_Position;
};

struct FragmentInput_next_half {
    float4 place_9 : SV_Position;
};

struct VertexOutput_glass_corner {
    float2 place_10 : LOC0;
    float4 position : SV_Position;
};

struct FragmentInput_glass {
    float2 place_11 : LOC0;
    float4 position_1 : SV_Position;
};

float3 to_light(float3 color_1)
{
    float3 low = (color_1 / (12.92).xxx);
    float3 high = pow(((max(color_1, (0.0).xxx) + (0.055).xxx) / (1.055).xxx), (2.4).xxx);
    return ((color_1 <= (0.04045).xxx) ? low : high);
}

float3 to_screen(float3 light)
{
    float3 low_1 = (light * 12.92);
    float3 high_1 = ((1.055 * pow(max(light, (0.0).xxx), (0.41666666).xxx)) - (0.055).xxx);
    return ((light <= (0.0031308).xxx) ? low_1 : high_1);
}

float4 light_of(float4 color_2)
{
    const float3 _e7 = to_light((color_2.xyz / (max(color_2.w, 0.0001)).xxx));
    return float4((_e7 * color_2.w), color_2.w);
}

float4 half_(float2 place_2)
{
    float4 sum = (0.0).xxxx;
    uint i = 0u;

    float2 middle_1 = (place_2 * 2.0);
    bool loop_init = true;
    while(true) {
        if (!loop_init) {
            uint _e46 = i;
            i = (_e46 + 1u);
        }
        loop_init = false;
        uint _e8 = i;
        if ((_e8 < 4u)) {
        } else {
            break;
        }
        {
            uint _e11 = i;
            uint _e15 = i;
            float2 corner = ((float2(float((_e11 & 1u)), float((_e15 >> 1u))) * 1.5) - (0.75).xx);
            float2 _e30 = step_from.filled;
            float2 at_1 = clamp((middle_1 + corner), (0.5).xx, (_e30 - (0.5).xx));
            float4 _e35 = sum;
            float2 _e40 = step_from.size;
            float4 _e43 = before.SampleLevel(between, (at_1 / _e40), 0.0);
            sum = (_e35 + _e43);
        }
    }
    float4 _e48 = sum;
    return (_e48 * 0.25);
}

float3 edge_of(float2 at, float2 middle, float4 corners)
{
    bool local_1 = (bool)0;

    float upper = ((at.x < 0.0) ? corners.x : corners.y);
    float lower = ((at.x < 0.0) ? corners.w : corners.z);
    float radius = min(((at.y < 0.0) ? upper : lower), min(middle.x, middle.y));
    float2 side = ((at < (0.0).xx) ? (-1.0).xx : (1.0).xx);
    float2 q = ((abs(at) - middle) + (radius).xx);
    if ((q.x > 0.0)) {
        local_1 = (q.y > 0.0);
    } else {
        local_1 = false;
    }
    bool _e44 = local_1;
    if (_e44) {
        float far_1 = length(q);
        return float3((far_1 - radius), ((q / (max(far_1, 0.0001)).xx) * side));
    }
    if ((q.x > q.y)) {
        return float3((q.x - radius), side.x, 0.0);
    }
    return float3((q.y - radius), 0.0, side.y);
}

float4 half_at(float2 place_3, int halved)
{
    float smaller = exp2(-(float(halved)));
    float4 _e7 = pane.room;
    float2 size = (_e7.zw * smaller);
    float4 _e12 = pane.room;
    float2 last = max(((_e12.xy * smaller) - (0.5).xx), (0.5).xx);
    float2 at_2 = (clamp((place_3 * smaller), (0.5).xx, last) - (0.5).xx);
    float2 cell = floor(at_2);
    float2 f = (at_2 - cell);
    float2 g = ((1.0).xx - f);
    float2 w0_ = (((g * g) * g) / (6.0).xx);
    float2 w1_ = ((((4.0).xx - ((6.0 * f) * f)) + (((3.0 * f) * f) * f)) / (6.0).xx);
    float2 w3_ = (((f * f) * f) / (6.0).xx);
    float2 w2_ = ((((1.0).xx - w0_) - w1_) - w3_);
    float2 near = (w0_ + w1_);
    float2 far_2 = (w2_ + w3_);
    float2 a = (clamp(((cell - (0.5).xx) + (w1_ / near)), (0.5).xx, last) / size);
    float2 b = (clamp(((cell + (1.5).xx) + (w3_ / far_2)), (0.5).xx, last) / size);
    float l = float(asint(asuint(halved) - asuint(int(1))));
    float4 _e87 = soft.SampleLevel(smoothly, a, l);
    float4 _e97 = soft.SampleLevel(smoothly, float2(b.x, a.y), l);
    float4 _e108 = soft.SampleLevel(smoothly, float2(a.x, b.y), l);
    float4 _e116 = soft.SampleLevel(smoothly, b, l);
    return (((((_e87 * near.x) * near.y) + ((_e97 * far_2.x) * near.y)) + ((_e108 * near.x) * far_2.y)) + ((_e116 * far_2.x) * far_2.y));
}

float4 sharp_at(float2 place_4)
{
    float4 _e5 = pane.room;
    float4 _e13 = pane.room;
    float2 at_3 = (clamp(place_4, (0.5).xx, (_e5.xy - (0.5).xx)) / _e13.xy);
    float4 _e19 = sharp.SampleLevel(smoothly, at_3, 0.0);
    const float4 _e20 = light_of(_e19);
    return _e20;
}

int naga_f2i32(float value) {
    return int(clamp(value, -2147483600.0, 2147483500.0));
}

float4 behind(float2 place_5, float halved_1)
{
    float4 nearer = (float4)0;

    float less = floor(halved_1);
    float share = (halved_1 - less);
    if ((less < 1.0)) {
        const float4 _e7 = sharp_at(place_5);
        nearer = _e7;
    } else {
        const float4 _e9 = half_at(place_5, naga_f2i32(less));
        nearer = _e9;
    }
    if ((share < 0.004)) {
        float4 _e12 = nearer;
        return _e12;
    }
    float4 _e13 = nearer;
    const float4 _e17 = half_at(place_5, asint(asuint(naga_f2i32(less)) + asuint(int(1))));
    return lerp(_e13, _e17, share);
}

float settle(float light_1, float most)
{
    return ((light_1 * (1.0 + (light_1 / (most * most)))) / (1.0 + light_1));
}

float3 calm(float3 color_3, float most_1, float least)
{
    float3 calmed = (float3)0;

    calmed = clamp(color_3, (0.0).xxx, (1.0).xxx);
    float3 _e9 = calmed;
    float light_2 = dot(_e9, LUMINANCE);
    if ((most_1 < 1.0)) {
        float3 _e14 = calmed;
        const float _e18 = settle((light_2 / most_1), (1.0 / most_1));
        calmed = (_e14 * ((most_1 * _e18) / max(light_2, 0.0001)));
    }
    float3 _e24 = calmed;
    float now = dot(_e24, LUMINANCE);
    if ((least > 0.0)) {
        float room = (1.0 - least);
        const float _e36 = settle(((1.0 - now) / room), (1.0 / room));
        float dark_1 = (room * _e36);
        float3 _e38 = calmed;
        calmed = ((1.0).xxx - ((((1.0).xxx - _e38) * dark_1) / (max((1.0 - now), 0.0001)).xxx));
    }
    float3 _e52 = calmed;
    return _e52;
}

float shade(float far, float soft_by)
{
    float x_2 = (abs(far) / (soft_by * 1.4142));
    float a_1 = (1.0 + (x_2 * (0.278393 + (x_2 * (0.230389 + (x_2 * (0.000972 + (x_2 * 0.078108))))))));
    float whole_1 = (1.0 - (1.0 / (((a_1 * a_1) * a_1) * a_1)));
    return (0.5 - (0.5 * ((far < 0.0) ? -(whole_1) : whole_1)));
}

float grain(float2 place_6)
{
    return ((frac((52.982918 * frac(dot(place_6, float2(0.06711056, 0.00583715))))) - 0.5) / 255.0);
}

float2 surface(float x)
{
    float left = (1.0 - clamp(x, 0.004, 1.0));
    float squared = (left * left);
    float round_ = (1.0 - (squared * squared));
    float _e13 = pane.edge.y;
    float _e17 = pane.edge.x;
    float steep = ((((_e13 / _e17) * left) * squared) * pow(round_, -0.75));
    float _e27 = pane.edge.z;
    float _e31 = pane.edge.y;
    return float2(steep, (_e27 + (_e31 * pow(round_, 0.25))));
}

float2 lens_of(float x_1)
{
    float left_1 = (1.0 - clamp(x_1, 0.0, 1.0));
    float _e9 = pane.edge.y;
    float _e15 = pane.edge.x;
    float _e21 = pane.edge.z;
    float _e25 = pane.edge.y;
    return float2((((2.0 * _e9) / _e15) * left_1), (_e21 + (_e25 * (1.0 - (left_1 * left_1)))));
}

float bend(float2 shape, float index_2)
{
    float level = rsqrt((1.0 + (shape.x * shape.x)));
    float tilted = (shape.x * level);
    float inside = (tilted / index_2);
    float onward = sqrt((1.0 - (inside * inside)));
    return ((shape.y * ((tilted * onward) - (level * inside))) / ((level * onward) + (tilted * inside)));
}

float2 reflected(float3 normal, float2 place_7)
{
    float glancing = (1.0 - normal.z);
    float squared_1 = (glancing * glancing);
    float share_1 = (0.04 + (((0.96 * squared_1) * squared_1) * glancing));
    float3 came_from = (((2.0 * normal.z) * normal) - float3(0.0, 0.0, 1.0));
    float sky = (smoothstep(-0.35, 1.0, -(came_from.y)) + (0.22 * smoothstep(0.2, 1.0, came_from.y)));
    float _e36 = pane.room.x;
    float _e40 = pane.room.y;
    float size_1 = max(_e36, _e40);
    float4 _e47 = pane.room;
    float3 lamp = normalize(float3(((float2(0.38, -0.2) * _e47.xy) - place_7), (0.55 * size_1)));
    float3 half_way = normalize((lamp + float3(0.0, 0.0, 1.0)));
    float spark = pow(max(dot(normal, half_way), 0.0), 90.0);
    return float2((share_1 * sky), spark);
}

float4 whole(uint index : SV_VertexID) : SV_Position
{
    float2 at_4 = float2(float(((index << 1u) & 2u)), float((index & 2u)));
    return float4(((at_4.x * 2.0) - 1.0), (1.0 - (at_4.y * 2.0)), 0.0, 1.0);
}

float4 first_half(FragmentInput_first_half fragmentinput_first_half) : SV_Target0
{
    float4 place = float4(fragmentinput_first_half.place_8.xyz, 1.0 / fragmentinput_first_half.place_8.w);
    const float4 _e2 = half_(place.xy);
    const float4 _e3 = light_of(_e2);
    return _e3;
}

float4 next_half(FragmentInput_next_half fragmentinput_next_half) : SV_Target0
{
    float4 place_1 = float4(fragmentinput_next_half.place_9.xyz, 1.0 / fragmentinput_next_half.place_9.w);
    const float4 _e2 = half_(place_1.xy);
    return _e2;
}

Corner ConstructCorner(float4 arg0, float2 arg1) {
    Corner ret = (Corner)0;
    ret.position = arg0;
    ret.place = arg1;
    return ret;
}

VertexOutput_glass_corner glass_corner(uint index_1 : SV_VertexID)
{
    float2 corner_1 = float2(float((index_1 & 1u)), float((index_1 >> 1u)));
    float _e11 = pane.shadow.y;
    float _e17 = pane.shadow.x;
    float _e23 = pane.shadow.z;
    float _e31 = pane.unit.x;
    float reach = (((_e23 > 0.0) ? ((_e11 * 3.0) + abs(_e17)) : 0.0) + (2.0 * _e31));
    float4 _e37 = pane.place;
    float4 _e43 = pane.clip_;
    float2 start = max((_e37.xy - (reach).xx), _e43.xy);
    float4 _e48 = pane.place;
    float4 _e54 = pane.clip_;
    float2 end = max(min((_e48.zw + (reach).xx), _e54.zw), start);
    float2 place_12 = lerp(start, end, corner_1);
    float4 _e61 = pane.room;
    float2 at_5 = (place_12 / _e61.xy);
    const Corner corner_2 = ConstructCorner(float4(((at_5.x * 2.0) - 1.0), (1.0 - (at_5.y * 2.0)), 0.0, 1.0), place_12);
    const VertexOutput_glass_corner corner_2_ = { corner_2.place, corner_2.position };
    return corner_2_;
}

float4 glass(FragmentInput_glass fragmentinput_glass) : SV_Target0
{
    Corner in_ = { float4(fragmentinput_glass.position_1.xyz, 1.0 / fragmentinput_glass.position_1.w), fragmentinput_glass.place_11 };
    float dark = 0.0;
    float3 color = (float3)0;
    float covered = (float)0;
    float4 seen = (float4)0;
    bool local = (bool)0;
    float4 over = (float4)0;

    float u = pane.unit.x;
    float4 _e7 = pane.place;
    float4 _e11 = pane.place;
    float2 middle_2 = max(((_e7.zw - _e11.xy) * 0.5), (0.5).xx);
    float4 _e22 = pane.place;
    float2 at_6 = ((in_.place - _e22.xy) - middle_2);
    float4 _e28 = pane.corners;
    const float3 _e29 = edge_of(at_6, middle_2, _e28);
    float inside_1 = clamp((0.5 - _e29.x), 0.0, 1.0);
    if ((inside_1 < 1.0)) {
        float _e43 = pane.shadow.z;
        if ((_e43 > 0.0)) {
            float _e49 = pane.shadow.x;
            float4 _e55 = pane.corners;
            const float3 _e56 = edge_of((at_6 - float2(0.0, _e49)), middle_2, _e55);
            float below = _e56.x;
            float4 _e63 = pane.corners;
            const float3 _e64 = edge_of((at_6 - float2(0.0, u)), middle_2, _e63);
            float near_1 = _e64.x;
            float _e69 = pane.shadow.z;
            float _e73 = pane.shadow.y;
            const float _e74 = shade(below, _e73);
            const float _e77 = shade(near_1, (2.5 * u));
            dark = (_e69 * max(_e74, (0.55 * _e77)));
        }
        float line_ = clamp(((0.5 + u) - _e29.x), 0.0, 1.0);
        float _e89 = dark;
        float _e93 = pane.shadow.w;
        dark = max(_e89, (_e93 * line_));
    }
    float _e96 = dark;
    dark = (_e96 * (1.0 - inside_1));
    if ((inside_1 <= 0.0)) {
        float _e102 = dark;
        float _e106 = pane.glow.w;
        return float4(0.0, 0.0, 0.0, (_e102 * _e106));
    }
    float _e115 = pane.edge.x;
    float width = clamp(_e115, 0.001, min(middle_2.x, middle_2.y));
    float4 _e123 = pane.corners;
    const float3 _e126 = edge_of(at_6, middle_2, max(_e123, (width).xxxx));
    const float2 _e130 = surface((-(_e126.x) / width));
    float4 _e133 = pane.tint;
    color = _e133.xyz;
    float _e139 = pane.tint.w;
    covered = _e139;
    float frosted = smoothstep(0.08, 0.72, (-(_e126.x) / width));
    float _e150 = pane.tint.w;
    float toned = (_e150 * lerp(0.3, 1.0, frosted));
    float _e158 = pane.unit.y;
    if ((_e158 > 1.5)) {
        covered = toned;
    }
    float _e164 = pane.unit.y;
    if ((_e164 < 0.5)) {
        const float2 _e170 = lens_of((-(_e126.x) / width));
        const float _e172 = bend(_e170, INDEX);
        float _e176 = pane.tone.w;
        float halved_2 = (_e176 * frosted);
        const float4 _e182 = behind((in_.place - (_e126.yz * _e172)), halved_2);
        seen = _e182;
        float _e187 = pane.unit.z;
        if ((_e187 > 0.0)) {
            local = (_e172 > (0.5 * u));
        } else {
            local = false;
        }
        bool _e196 = local;
        if (_e196) {
            float _e204 = pane.unit.z;
            const float _e208 = bend(_e170, (INDEX - (0.5 * _e204)));
            const float4 _e211 = behind((in_.place - (_e126.yz * _e208)), halved_2);
            seen.x = _e211.x;
            float _e220 = pane.unit.z;
            const float _e224 = bend(_e170, (INDEX + (0.5 * _e220)));
            const float4 _e227 = behind((in_.place - (_e126.yz * _e224)), halved_2);
            seen.z = _e227.z;
        }
        float _e232 = pane.ground.w;
        float _e234 = seen.w;
        float ground = (_e232 * (1.0 - _e234));
        float _e239 = seen.w;
        float there = (_e239 + ground);
        float4 _e241 = seen;
        float4 _e245 = pane.ground;
        const float3 _e247 = to_light(_e245.xyz);
        color = ((_e241.xyz + (_e247 * ground)) / (max(there, 0.0001)).xxx);
        float3 _e254 = color;
        const float3 _e255 = to_screen(_e254);
        color = _e255;
        float3 _e256 = color;
        float grey = dot(_e256, LUMINANCE);
        float _e262 = pane.through.w;
        float _e266 = pane.tone.z;
        float3 _e268 = color;
        float4 _e273 = pane.through;
        float3 through = ((lerp(_e262, grey, _e266)).xxx + ((_e268 - (grey).xxx) * _e273.xyz));
        float3 _e278 = color;
        color = lerp(_e278, clamp(through, (0.0).xxx, (1.0).xxx), frosted);
        float3 _e285 = color;
        float4 _e288 = pane.tint;
        const float3 _e291 = to_light(lerp(_e285, _e288.xyz, toned));
        color = _e291;
        float3 _e292 = color;
        float3 _e293 = color;
        float _e297 = pane.tone.x;
        float _e301 = pane.tone.y;
        const float3 _e302 = calm(_e293, _e297, _e301);
        const float3 _e307 = to_screen(lerp(_e292, _e302, lerp(0.35, 1.0, frosted)));
        color = _e307;
        covered = (there + (toned * (1.0 - there)));
    }
    float level_1 = rsqrt((1.0 + (_e130.x * _e130.x)));
    const float2 _e324 = reflected(float3(((_e126.yz * _e130.x) * level_1), level_1), in_.place);
    float rim = (1.0 - smoothstep((0.55 * u), (1.75 * u), -(_e29.x)));
    float cut = ((0.24 + (0.76 * pow(max(-(_e29.z), 0.0), 1.5))) + (0.34 * pow(max(_e29.z, 0.0), 2.0)));
    float _e355 = pane.edge.w;
    float _e362 = pane.unit.w;
    float bright = clamp((_e355 * ((((0.9 * rim) * cut) + (_e362 * _e324.x)) + (0.34 * _e324.y))), 0.0, 1.0);
    float4 _e377 = pane.place;
    float4 _e382 = pane.light;
    float _e389 = pane.light.z;
    float far_3 = (length(((in_.place - _e377.xy) - _e382.xy)) / max(_e389, 0.001));
    float _e401 = pane.light.w;
    float spot = (exp(((-(far_3) * far_3) * 2.0)) * _e401);
    float glow = clamp((spot * (0.2 + (0.55 * rim))), 0.0, 1.0);
    float3 _e411 = color;
    const float _e413 = grain(in_.place);
    float _e416 = covered;
    float _e418 = covered;
    over = float4(((_e411 + (_e413).xxx) * _e416), _e418);
    float4 _e421 = over;
    float4 _e427 = pane.glow;
    over = ((_e421 * (1.0 - glow)) + (float4(_e427.xyz, 1.0) * glow));
    float4 _e433 = over;
    over = ((_e433 * (1.0 - bright)) + (bright).xxxx);
    float _e440 = over.w;
    float body = (_e440 * inside_1);
    float4 _e442 = over;
    float _e447 = over.w;
    float _e451 = dark;
    float _e460 = pane.glow.w;
    return (float4((clamp(_e442.xyz, (0.0).xxx, (_e447).xxx) * inside_1), (body + (_e451 * (1.0 - body)))) * _e460);
}
