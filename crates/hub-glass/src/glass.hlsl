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
    float4 arrow;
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

    float2 middle_3 = (place_2 * 2.0);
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
            float2 at_3 = clamp((middle_3 + corner), (0.5).xx, (_e30 - (0.5).xx));
            float4 _e35 = sum;
            float2 _e40 = step_from.size;
            float4 _e43 = before.SampleLevel(between, (at_3 / _e40), 0.0);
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
        float far_2 = length(q);
        return float3((far_2 - radius), ((q / (max(far_2, 0.0001)).xx) * side));
    }
    if ((q.x > q.y)) {
        return float3((q.x - radius), side.x, 0.0);
    }
    return float3((q.y - radius), 0.0, side.y);
}

float3 arrow_of(float2 at_1, float2 middle_1)
{
    float far = (float)0;
    float2 way = (0.70710677).xx;

    float high_2 = pane.arrow.y;
    float4 _e8 = pane.arrow;
    float2 out_ = _e8.zw;
    float2 along = abs(out_.yx);
    float _e17 = pane.arrow.x;
    float aside = (dot((at_1 + middle_1), along) - _e17);
    float above = (dot(at_1, out_) - dot(middle_1, abs(out_)));
    float tip = (0.46 * high_2);
    float2 q_1 = float2(abs(aside), ((above - high_2) + tip));
    far = ((q_1.x + q_1.y) * 0.70710677);
    if ((q_1.y > q_1.x)) {
        far = length(q_1);
        float _e42 = far;
        way = (q_1 / (max(_e42, 0.0001)).xx);
    }
    float _e47 = far;
    far = (_e47 - tip);
    float _e51 = way.x;
    float _e53 = way.x;
    way.x = ((aside < 0.0) ? -(_e53) : _e51);
    float beside = (abs(aside) - (1.4 * high_2));
    float below = (-(above) - (1.4 * high_2));
    float _e67 = far;
    if ((max(beside, below) > _e67)) {
        far = max(beside, below);
        way = ((below > beside) ? float2(0.0, -1.0) : float2(float(sign(aside)), 0.0));
    }
    float _e78 = far;
    float _e80 = way.x;
    float _e83 = way.y;
    return float3(_e78, ((_e80 * along) + (_e83 * out_)));
}

float3 outline_of(float2 at_2, float2 middle_2, float4 corners_1)
{
    const float3 _e3 = edge_of(at_2, middle_2, corners_1);
    float high_3 = pane.arrow.y;
    if ((high_3 <= 0.0)) {
        return _e3;
    }
    const float3 _e10 = arrow_of(at_2, middle_2);
    float flow = (0.26 * high_3);
    float share = clamp((0.5 + ((0.5 * (_e3.x - _e10.x)) / flow)), 0.0, 1.0);
    float3 both = lerp(_e3, _e10, share);
    return float3((both.x - ((flow * share) * (1.0 - share))), (both.yz / (max(length(both.yz), 0.0001)).xx));
}

float4 half_at(float2 place_3, int halved)
{
    float smaller = exp2(-(float(halved)));
    float4 _e7 = pane.room;
    float2 size = (_e7.zw * smaller);
    float4 _e12 = pane.room;
    float2 last = max(((_e12.xy * smaller) - (0.5).xx), (0.5).xx);
    float2 at_4 = (clamp((place_3 * smaller), (0.5).xx, last) - (0.5).xx);
    float2 cell = floor(at_4);
    float2 f = (at_4 - cell);
    float2 g = ((1.0).xx - f);
    float2 w0_ = (((g * g) * g) / (6.0).xx);
    float2 w1_ = ((((4.0).xx - ((6.0 * f) * f)) + (((3.0 * f) * f) * f)) / (6.0).xx);
    float2 w3_ = (((f * f) * f) / (6.0).xx);
    float2 w2_ = ((((1.0).xx - w0_) - w1_) - w3_);
    float2 near = (w0_ + w1_);
    float2 far_3 = (w2_ + w3_);
    float2 a = (clamp(((cell - (0.5).xx) + (w1_ / near)), (0.5).xx, last) / size);
    float2 b = (clamp(((cell + (1.5).xx) + (w3_ / far_3)), (0.5).xx, last) / size);
    float l = float(asint(asuint(halved) - asuint(int(1))));
    float4 _e87 = soft.SampleLevel(smoothly, a, l);
    float4 _e97 = soft.SampleLevel(smoothly, float2(b.x, a.y), l);
    float4 _e108 = soft.SampleLevel(smoothly, float2(a.x, b.y), l);
    float4 _e116 = soft.SampleLevel(smoothly, b, l);
    return (((((_e87 * near.x) * near.y) + ((_e97 * far_3.x) * near.y)) + ((_e108 * near.x) * far_3.y)) + ((_e116 * far_3.x) * far_3.y));
}

float4 sharp_at(float2 place_4)
{
    float4 _e5 = pane.room;
    float4 _e13 = pane.room;
    float2 at_5 = (clamp(place_4, (0.5).xx, (_e5.xy - (0.5).xx)) / _e13.xy);
    float4 _e19 = sharp.SampleLevel(smoothly, at_5, 0.0);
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
    float share_1 = (halved_1 - less);
    if ((less < 1.0)) {
        const float4 _e7 = sharp_at(place_5);
        nearer = _e7;
    } else {
        const float4 _e9 = half_at(place_5, naga_f2i32(less));
        nearer = _e9;
    }
    if ((share_1 < 0.004)) {
        float4 _e12 = nearer;
        return _e12;
    }
    float4 _e13 = nearer;
    const float4 _e17 = half_at(place_5, asint(asuint(naga_f2i32(less)) + asuint(int(1))));
    return lerp(_e13, _e17, share_1);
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

float shade(float far_1, float soft_by)
{
    float x_1 = (abs(far_1) / (soft_by * 1.4142));
    float a_1 = (1.0 + (x_1 * (0.278393 + (x_1 * (0.230389 + (x_1 * (0.000972 + (x_1 * 0.078108))))))));
    float whole_1 = (1.0 - (1.0 / (((a_1 * a_1) * a_1) * a_1)));
    return (0.5 - (0.5 * ((far_1 < 0.0) ? -(whole_1) : whole_1)));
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
    float2 at_6 = float2(float(((index << 1u) & 2u)), float((index & 2u)));
    return float4(((at_6.x * 2.0) - 1.0), (1.0 - (at_6.y * 2.0)), 0.0, 1.0);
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
    float shadow = ((_e23 > 0.0) ? ((_e11 * 3.0) + abs(_e17)) : 0.0);
    float _e31 = pane.arrow.y;
    float _e36 = pane.unit.x;
    float reach = (max(shadow, _e31) + (2.0 * _e36));
    float4 _e42 = pane.place;
    float4 _e48 = pane.clip_;
    float2 start = max((_e42.xy - (reach).xx), _e48.xy);
    float4 _e53 = pane.place;
    float4 _e59 = pane.clip_;
    float2 end = max(min((_e53.zw + (reach).xx), _e59.zw), start);
    float2 place_11 = lerp(start, end, corner_1);
    float4 _e66 = pane.room;
    float2 at_7 = (place_11 / _e66.xy);
    const Corner corner_2 = ConstructCorner(float4(((at_7.x * 2.0) - 1.0), (1.0 - (at_7.y * 2.0)), 0.0, 1.0), place_11);
    const VertexOutput_glass_corner corner_2_ = { corner_2.place, corner_2.position };
    return corner_2_;
}

float4 glass(FragmentInput_glass fragmentinput_glass) : SV_Target0
{
    Corner in_ = { float4(fragmentinput_glass.position_1.xyz, 1.0 / fragmentinput_glass.position_1.w), fragmentinput_glass.place_10 };
    float dark = 0.0;
    float3 color = (float3)0;
    float covered = (float)0;
    float bent = (float)0;
    float4 seen = (float4)0;
    bool local = (bool)0;
    float4 over = (float4)0;

    float u = pane.unit.x;
    float4 _e7 = pane.place;
    float4 _e11 = pane.place;
    float2 middle_4 = max(((_e7.zw - _e11.xy) * 0.5), (0.5).xx);
    float4 _e22 = pane.place;
    float2 at_8 = ((in_.place - _e22.xy) - middle_4);
    float4 _e28 = pane.corners;
    const float3 _e29 = outline_of(at_8, middle_4, _e28);
    float inside = clamp((0.5 - _e29.x), 0.0, 1.0);
    if ((inside < 1.0)) {
        float _e43 = pane.shadow.z;
        if ((_e43 > 0.0)) {
            float _e49 = pane.shadow.x;
            float4 _e55 = pane.corners;
            const float3 _e56 = outline_of((at_8 - float2(0.0, _e49)), middle_4, _e55);
            float below_1 = _e56.x;
            float4 _e63 = pane.corners;
            const float3 _e64 = outline_of((at_8 - float2(0.0, u)), middle_4, _e63);
            float near_1 = _e64.x;
            float _e69 = pane.shadow.z;
            float _e73 = pane.shadow.y;
            const float _e74 = shade(below_1, _e73);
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
    float width = clamp(_e129, 0.001, (_e133 * min(middle_4.x, middle_4.y)));
    float4 _e142 = pane.corners;
    const float3 _e145 = edge_of(at_8, middle_4, max(_e142, (width).xxxx));
    float4 _e148 = pane.tint;
    color = _e148.xyz;
    float _e154 = pane.tint.w;
    covered = _e154;
    float _e159 = pane.unit.y;
    if ((_e159 < 0.5)) {
        float _e165 = pane.edge.y;
        float _e169 = pane.edge.x;
        const float _e175 = steep((-(_e145.x) / width));
        bent = ((_e165 * (width / _e169)) * _e175);
        float _e181 = pane.arrow.y;
        if ((_e181 > 0.0)) {
            float _e184 = bent;
            const float3 _e185 = arrow_of(at_8, middle_4);
            float _e192 = pane.arrow.y;
            bent = (_e184 * smoothstep(-0.5, 0.5, ((_e185.x - _e145.x) / _e192)));
        }
        float halved_2 = pane.tone.w;
        float _e204 = bent;
        const float4 _e207 = behind((in_.place - (_e145.yz * _e204)), halved_2);
        seen = _e207;
        float _e212 = pane.unit.z;
        if ((_e212 > 0.0)) {
            float _e217 = bent;
            local = (_e217 > (0.5 * u));
        } else {
            local = false;
        }
        bool _e222 = local;
        if (_e222) {
            float _e226 = bent;
            float _e231 = pane.unit.z;
            const float4 _e238 = behind((in_.place - ((_e145.yz * _e226) * (1.0 - (0.5 * _e231)))), halved_2);
            seen.x = _e238.x;
            float _e243 = bent;
            float _e248 = pane.unit.z;
            const float4 _e255 = behind((in_.place - ((_e145.yz * _e243) * (1.0 + (0.5 * _e248)))), halved_2);
            seen.z = _e255.z;
        }
        float _e260 = pane.ground.w;
        float _e262 = seen.w;
        float ground = (_e260 * (1.0 - _e262));
        float _e267 = seen.w;
        float there = (_e267 + ground);
        float4 _e269 = seen;
        float4 _e273 = pane.ground;
        const float3 _e275 = to_light(_e273.xyz);
        color = ((_e269.xyz + (_e275 * ground)) / (max(there, 0.0001)).xxx);
        float3 _e282 = color;
        const float3 _e283 = to_screen(_e282);
        color = _e283;
        float3 _e284 = color;
        float grey = dot(_e284, LUMINANCE);
        float _e290 = pane.through.w;
        float _e294 = pane.tone.z;
        float3 _e296 = color;
        float4 _e301 = pane.through;
        color = ((lerp(_e290, grey, _e294)).xxx + ((_e296 - (grey).xxx) * _e301.xyz));
        float3 _e306 = color;
        float4 _e314 = pane.tint;
        float _e319 = pane.tint.w;
        const float3 _e321 = to_light(lerp(clamp(_e306, (0.0).xxx, (1.0).xxx), _e314.xyz, _e319));
        color = _e321;
        float3 _e322 = color;
        float _e326 = pane.tone.x;
        float _e330 = pane.tone.y;
        const float3 _e331 = calm(_e322, _e326, _e330);
        const float3 _e332 = to_screen(_e331);
        color = _e332;
        float _e336 = pane.tint.w;
        covered = (there + (_e336 * (1.0 - there)));
    }
    float inward = (-(_e29.x) / u);
    float rim = (1.0 - smoothstep(0.3, 1.1, inward));
    float _e352 = pane.edge.w;
    float caught = (((_e352 * _e29.z) * _e29.z) * ((_e29.z > 0.0) ? 0.8 : 1.0));
    float gain = (caught * ((0.45 * rim) + (0.13 * exp((-(max(inward, 0.0)) / 3.0)))));
    float3 _e376 = color;
    color = min(((_e376 * (1.0 + gain)) + ((0.05 * gain)).xxx), (1.0).xxx);
    float4 _e390 = pane.place;
    float4 _e395 = pane.light;
    float _e402 = pane.light.z;
    float far_4 = (length(((in_.place - _e390.xy) - _e395.xy)) / max(_e402, 0.001));
    float _e414 = pane.light.w;
    float spot = (exp(((-(far_4) * far_4) * 2.0)) * _e414);
    float glow = clamp((spot * (0.2 + (0.55 * rim))), 0.0, 1.0);
    float3 _e424 = color;
    const float _e426 = grain(in_.place);
    float _e429 = covered;
    float _e431 = covered;
    over = float4(((_e424 + (_e426).xxx) * _e429), _e431);
    float4 _e434 = over;
    float4 _e440 = pane.glow;
    over = ((_e434 * (1.0 - glow)) + (float4(_e440.xyz, 1.0) * glow));
    float _e447 = over.w;
    float body = (_e447 * inside);
    float4 _e449 = over;
    float _e454 = over.w;
    float _e458 = dark;
    float _e467 = pane.glow.w;
    return (float4((clamp(_e449.xyz, (0.0).xxx, (_e454).xxx) * inside), (body + (_e458 * (1.0 - body)))) * _e467);
}
