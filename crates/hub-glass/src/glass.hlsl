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

cbuffer pane : register(b4) { Pane pane; }
Texture2D<float4> sharp : register(t8);
Texture2D<float4> soft : register(t9);
SamplerState smoothly : register(s4);
cbuffer step_from : register(b5) { Step step_from; }
Texture2D<float4> before : register(t10);
SamplerState between : register(s4);

struct FragmentInput_first_half {
    float4 place_7 : SV_Position;
};

struct FragmentInput_next_half {
    float4 place_8 : SV_Position;
};

struct VertexOutput_glass_corner {
    float2 place_9 : LOC0;
    float4 position : SV_Position;
};

struct FragmentInput_glass {
    float2 place_10 : LOC0;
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

float settle(float light_1)
{
    float more = max((light_1 - 0.5), 0.0);
    return (min(light_1, 0.5) + ((0.5 * more) / (0.5 + more)));
}

float strength(float3 color_3)
{
    return (0.5 * (dot(color_3, LUMINANCE) + max(color_3.x, max(color_3.y, color_3.z))));
}

float3 calm(float3 color_4, float most, float least)
{
    float3 calmed = (float3)0;

    calmed = clamp(color_4, (0.0).xxx, (1.0).xxx);
    if ((most < 1.0)) {
        float3 _e11 = calmed;
        const float _e12 = strength(_e11);
        float light_2 = max(_e12, 0.0001);
        float3 _e15 = calmed;
        const float _e17 = settle((light_2 / most));
        calmed = (_e15 * ((most * _e17) / light_2));
    }
    if ((least > 0.0)) {
        float room = (1.0 - least);
        float3 _e25 = calmed;
        const float _e29 = strength(((1.0).xxx - _e25));
        float dark_1 = max(_e29, 0.0001);
        float3 _e32 = calmed;
        const float _e38 = settle((dark_1 / room));
        calmed = ((1.0).xxx - (((((1.0).xxx - _e32) * room) * _e38) / (dark_1).xxx));
    }
    float3 _e45 = calmed;
    return _e45;
}

float shade(float far, float soft_by)
{
    float x_1 = (abs(far) / (soft_by * 1.4142));
    float a_1 = (1.0 + (x_1 * (0.278393 + (x_1 * (0.230389 + (x_1 * (0.000972 + (x_1 * 0.078108))))))));
    float whole_1 = (1.0 - (1.0 / (((a_1 * a_1) * a_1) * a_1)));
    return (0.5 - (0.5 * ((far < 0.0) ? -(whole_1) : whole_1)));
}

float grain(float2 place_6)
{
    return ((frac((52.982918 * frac(dot(place_6, float2(0.06711056, 0.00583715))))) - 0.5) / 255.0);
}

float steep(float x)
{
    float left = (1.0 - clamp(x, 0.06, 1.0));
    return (left / sqrt((1.0 - (left * left))));
}

float4 whole(uint index : SV_VertexID) : SV_Position
{
    float2 at_4 = float2(float(((index << 1u) & 2u)), float((index & 2u)));
    return float4(((at_4.x * 2.0) - 1.0), (1.0 - (at_4.y * 2.0)), 0.0, 1.0);
}

float4 first_half(FragmentInput_first_half fragmentinput_first_half) : SV_Target0
{
    float4 place = float4(fragmentinput_first_half.place_7.xyz, 1.0 / fragmentinput_first_half.place_7.w);
    const float4 _e2 = half_(place.xy);
    const float4 _e3 = light_of(_e2);
    return _e3;
}

float4 next_half(FragmentInput_next_half fragmentinput_next_half) : SV_Target0
{
    float4 place_1 = float4(fragmentinput_next_half.place_8.xyz, 1.0 / fragmentinput_next_half.place_8.w);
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
    float2 place_11 = lerp(start, end, corner_1);
    float4 _e61 = pane.room;
    float2 at_5 = (place_11 / _e61.xy);
    const Corner corner_2 = ConstructCorner(float4(((at_5.x * 2.0) - 1.0), (1.0 - (at_5.y * 2.0)), 0.0, 1.0), place_11);
    const VertexOutput_glass_corner corner_2_ = { corner_2.place, corner_2.position };
    return corner_2_;
}

float4 glass(FragmentInput_glass fragmentinput_glass) : SV_Target0
{
    Corner in_ = { float4(fragmentinput_glass.position_1.xyz, 1.0 / fragmentinput_glass.position_1.w), fragmentinput_glass.place_10 };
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
    float inside = clamp((0.5 - _e29.x), 0.0, 1.0);
    if ((inside < 1.0)) {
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
        float line_ = clamp(((0.5 + max((0.5 * u), 1.0)) - _e29.x), 0.0, 1.0);
        float _e96 = pane.unit.w;
        float sides = (_e96 * pow(abs(_e29.y), 16.0));
        float _e102 = dark;
        float _e106 = pane.shadow.w;
        dark = max(_e102, (max(_e106, sides) * line_));
    }
    float _e110 = dark;
    dark = (_e110 * (1.0 - inside));
    if ((inside <= 0.0)) {
        float _e116 = dark;
        float _e120 = pane.glow.w;
        return float4(0.0, 0.0, 0.0, (_e116 * _e120));
    }
    float _e129 = pane.edge.x;
    float _e133 = pane.edge.z;
    float width = clamp(_e129, 0.001, (_e133 * min(middle_2.x, middle_2.y)));
    float4 _e142 = pane.corners;
    const float3 _e145 = edge_of(at_6, middle_2, max(_e142, (width).xxxx));
    float4 _e148 = pane.tint;
    color = _e148.xyz;
    float _e154 = pane.tint.w;
    covered = _e154;
    float _e159 = pane.unit.y;
    if ((_e159 < 0.5)) {
        float _e165 = pane.edge.y;
        float _e169 = pane.edge.x;
        const float _e175 = steep((-(_e145.x) / width));
        float bent = ((_e165 * (width / _e169)) * _e175);
        float halved_2 = pane.tone.w;
        const float4 _e185 = behind((in_.place - (_e145.yz * bent)), halved_2);
        seen = _e185;
        float _e190 = pane.unit.z;
        if ((_e190 > 0.0)) {
            local = (bent > (0.5 * u));
        } else {
            local = false;
        }
        bool _e199 = local;
        if (_e199) {
            float _e207 = pane.unit.z;
            const float4 _e214 = behind((in_.place - ((_e145.yz * bent) * (1.0 - (0.5 * _e207)))), halved_2);
            seen.x = _e214.x;
            float _e223 = pane.unit.z;
            const float4 _e230 = behind((in_.place - ((_e145.yz * bent) * (1.0 + (0.5 * _e223)))), halved_2);
            seen.z = _e230.z;
        }
        float _e235 = pane.ground.w;
        float _e237 = seen.w;
        float ground = (_e235 * (1.0 - _e237));
        float _e242 = seen.w;
        float there = (_e242 + ground);
        float4 _e244 = seen;
        float4 _e248 = pane.ground;
        const float3 _e250 = to_light(_e248.xyz);
        color = ((_e244.xyz + (_e250 * ground)) / (max(there, 0.0001)).xxx);
        float3 _e257 = color;
        const float3 _e258 = to_screen(_e257);
        color = _e258;
        float3 _e259 = color;
        float grey = dot(_e259, LUMINANCE);
        float _e265 = pane.through.w;
        float _e269 = pane.tone.z;
        float3 _e271 = color;
        float4 _e276 = pane.through;
        color = ((lerp(_e265, grey, _e269)).xxx + ((_e271 - (grey).xxx) * _e276.xyz));
        float3 _e281 = color;
        float4 _e289 = pane.tint;
        float _e294 = pane.tint.w;
        const float3 _e296 = to_light(lerp(clamp(_e281, (0.0).xxx, (1.0).xxx), _e289.xyz, _e294));
        color = _e296;
        float3 _e297 = color;
        float _e301 = pane.tone.x;
        float _e305 = pane.tone.y;
        const float3 _e306 = calm(_e297, _e301, _e305);
        const float3 _e307 = to_screen(_e306);
        color = _e307;
        float _e311 = pane.tint.w;
        covered = (there + (_e311 * (1.0 - there)));
    }
    float inward = (-(_e29.x) / u);
    float rim = (1.0 - smoothstep(0.3, 1.1, inward));
    float _e327 = pane.edge.w;
    float caught = (((_e327 * _e29.z) * _e29.z) * ((_e29.z > 0.0) ? 0.8 : 1.0));
    float gain = (caught * ((0.45 * rim) + (0.13 * exp((-(max(inward, 0.0)) / 3.0)))));
    float3 _e351 = color;
    color = min(((_e351 * (1.0 + gain)) + ((0.05 * gain)).xxx), (1.0).xxx);
    float4 _e365 = pane.place;
    float4 _e370 = pane.light;
    float _e377 = pane.light.z;
    float far_3 = (length(((in_.place - _e365.xy) - _e370.xy)) / max(_e377, 0.001));
    float _e389 = pane.light.w;
    float spot = (exp(((-(far_3) * far_3) * 2.0)) * _e389);
    float glow = clamp((spot * (0.2 + (0.55 * rim))), 0.0, 1.0);
    float3 _e399 = color;
    const float _e401 = grain(in_.place);
    float _e404 = covered;
    float _e406 = covered;
    over = float4(((_e399 + (_e401).xxx) * _e404), _e406);
    float4 _e409 = over;
    float4 _e415 = pane.glow;
    over = ((_e409 * (1.0 - glow)) + (float4(_e415.xyz, 1.0) * glow));
    float _e422 = over.w;
    float body = (_e422 * inside);
    float4 _e424 = over;
    float _e429 = over.w;
    float _e433 = dark;
    float _e442 = pane.glow.w;
    return (float4((clamp(_e424.xyz, (0.0).xxx, (_e429).xxx) * inside), (body + (_e433 * (1.0 - body)))) * _e442);
}
