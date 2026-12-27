// Made from spark.wgsl by `cargo run -p hub-glass --example translate`.

struct Spark {
    float4 place;
    float4 clip_;
    float4 room;
    float4 now;
    float4 melts;
    float4 waves;
    float4 lights[3];
    float4 turns[3];
    float4 deep[3];
    float4 pale[3];
};

struct Corner {
    float4 position : SV_Position;
    float2 place : LOC0;
};

static const float REACH = 1.7;
static const float TURN = 6.2831855;

cbuffer spark : register(b4) { Spark spark; }

struct VertexOutput_spark_corner {
    float2 place : LOC0;
    float4 position : SV_Position;
};

struct FragmentInput_spark_light {
    float2 place_1 : LOC0;
    float4 position_1 : SV_Position;
};

float part(float x)
{
    return clamp(x, 0.0, 1.0);
}

float3 parts(float3 color_1)
{
    return clamp(color_1, (0.0).xxx, (1.0).xxx);
}

float2 turned(float2 p, float angle)
{
    float s = sin(angle);
    float c = cos(angle);
    return float2(((c * p.x) + (s * p.y)), ((c * p.y) - (s * p.x)));
}

float star(float2 p_1, float reach, float arc)
{
    float2 q = (float2)0;

    q = abs(p_1);
    float _e6 = q.y;
    float _e8 = q.x;
    if ((_e6 > _e8)) {
        float2 _e10 = q;
        q = _e10.yx;
    }
    float middle = (reach * arc);
    float2 _e13 = q;
    float2 v = (_e13 - (middle).xx);
    float2 tip = float2((reach - middle), -(middle));
    if (((v.x * tip.y) < (v.y * tip.x))) {
        float2 _e26 = q;
        return length((_e26 - float2(reach, 0.0)));
    }
    return (length(tip) - length(v));
}

float chance(float2 p_2)
{
    return frac((sin(dot(p_2, float2(127.1, 311.7))) * 43758.547));
}

float noise_(float2 p_3)
{
    float2 i = floor(p_3);
    float2 f = (p_3 - i);
    float2 u = ((f * f) * ((3.0).xx - (2.0 * f)));
    const float _e10 = chance(i);
    const float _e15 = chance((i + float2(1.0, 0.0)));
    float below_1 = lerp(_e10, _e15, u.x);
    const float _e22 = chance((i + float2(0.0, 1.0)));
    const float _e27 = chance((i + float2(1.0, 1.0)));
    return lerp(below_1, lerp(_e22, _e27, u.x), u.y);
}

float ripple(float2 q_1)
{
    float t = spark.now.x;
    float a_1 = atan2(q_1.y, (q_1.x + ((q_1.x == 0.0) ? 0.0001 : 0.0)));
    float around = (((0.5 * sin(((a_1 * 2.0) + (t * 2.3)))) + (0.36 * sin((((a_1 * 3.0) - (t * 3.7)) + 1.0)))) + (0.22 * sin(((a_1 * 5.0) + (t * 5.3)))));
    float _e46 = spark.waves.y;
    return (_e46 * around);
}

float light(float2 p_4, uint which_1)
{
    float skin = (float)0;
    bool local = (bool)0;

    float4 at = spark.lights[which_1];
    float4 turn = spark.turns[which_1];
    if ((at.z < 0.012)) {
        return 9.0;
    }
    float2 stretch = float2((1.0 + turn.y), (1.0 - turn.y));
    const float2 _e24 = turned((p_4 - at.xy), turn.x);
    float2 q_2 = (_e24 / stretch);
    float unit = min(stretch.x, stretch.y);
    float pointed = at.w;
    float reach_1 = ((at.z * 0.945) * pointed);
    skin = (at.z * lerp(0.74, 0.055, pointed));
    if ((which_1 == 0u)) {
        float _e47 = spark.waves.y;
        local = (_e47 > 0.0);
    } else {
        local = false;
    }
    bool _e51 = local;
    if (_e51) {
        float _e52 = skin;
        const float _e55 = ripple((p_4 - at.xy));
        skin = (_e52 + _e55);
    }
    if ((reach_1 < 0.004)) {
        float _e61 = skin;
        return ((length(q_2) * unit) - _e61);
    }
    const float _e69 = star(q_2, reach_1, min((1.52 / ((pointed * pointed) * pointed)), 60.0));
    float _e71 = skin;
    return ((_e69 * unit) - _e71);
}

float melted(float a, float b)
{
    float _e5 = spark.melts.x;
    float reach_2 = max(_e5, 0.001);
    float h = (max((reach_2 - abs((a - b))), 0.0) / reach_2);
    return (min(a, b) - ((((h * h) * h) * reach_2) / 6.0));
}

float body(float2 p_5)
{
    float picture = spark.melts.z;
    if ((picture > 0.0)) {
        float hidden = (picture - length(p_5));
        const float _e10 = light(p_5, 1u);
        const float _e12 = light(p_5, 1u);
        float _e18 = spark.turns[1].w;
        float one = ((_e18 > 0.5) ? max(_e12, hidden) : _e10);
        const float _e23 = light(p_5, 2u);
        const float _e25 = light(p_5, 2u);
        float _e31 = spark.turns[2].w;
        float other = ((_e31 > 0.5) ? max(_e25, hidden) : _e23);
        return min(one, other);
    }
    const float _e37 = light(p_5, 0u);
    const float _e39 = light(p_5, 1u);
    const float _e40 = melted(_e37, _e39);
    const float _e42 = light(p_5, 2u);
    const float _e43 = melted(_e40, _e42);
    return _e43;
}

float4 over(float4 top, float4 below)
{
    return (top + (below * (1.0 - top.w)));
}

Corner ConstructCorner(float4 arg0, float2 arg1) {
    Corner ret = (Corner)0;
    ret.position = arg0;
    ret.place = arg1;
    return ret;
}

VertexOutput_spark_corner spark_corner(uint index : SV_VertexID)
{
    float2 corner = float2(float((index & 1u)), float((index >> 1u)));
    float4 _e10 = spark.place;
    float4 _e14 = spark.clip_;
    float2 start = max(_e10.xy, _e14.xy);
    float4 _e19 = spark.place;
    float4 _e23 = spark.clip_;
    float2 place_2 = lerp(start, max(min(_e19.zw, _e23.zw), start), corner);
    float4 _e30 = spark.room;
    float2 at_1 = (place_2 / _e30.xy);
    const Corner corner_1 = ConstructCorner(float4(((at_1.x * 2.0) - 1.0), (1.0 - (at_1.y * 2.0)), 0.0, 1.0), place_2);
    const VertexOutput_spark_corner corner_1_ = { corner_1.place, corner_1.position };
    return corner_1_;
}

float4 spark_light(FragmentInput_spark_light fragmentinput_spark_light) : SV_Target0
{
    Corner in_ = { float4(fragmentinput_spark_light.position_1.xyz, 1.0 / fragmentinput_spark_light.position_1.w), fragmentinput_spark_light.place_1 };
    float3 deep = (0.0).xxx;
    float3 pale = (0.0).xxx;
    float sum = 1e-30;
    float most = 0.0;
    float heat = 0.0;
    float upper = 0.0;
    float3 air = (0.0).xxx;
    float airs = 1e-6;
    uint which = 0u;
    float3 color = (float3)0;
    float beyond = (float)0;

    float4 _e3 = spark.place;
    float4 _e7 = spark.place;
    float2 half_ = ((_e3.zw - _e7.xy) * 0.5);
    float4 _e15 = spark.place;
    float2 p_6 = ((((in_.place - _e15.xy) - half_) / half_) * float2(1.7, -1.7));
    float pixel = spark.room.w;
    float t_1 = spark.now.x;
    float loud = spark.now.y;
    float dark = spark.now.z;
    float small = spark.now.w;
    float flow = spark.melts.y;
    float picture_1 = spark.melts.z;
    float way = spark.waves.x;
    float4 big = spark.lights[0];
    const float _e60 = body(p_6);
    float e = max((pixel * 0.75), 0.012);
    const float _e68 = body((p_6 + float2(e, 0.0)));
    const float _e72 = body((p_6 - float2(e, 0.0)));
    const float _e77 = body((p_6 + float2(0.0, e)));
    const float _e81 = body((p_6 - float2(0.0, e)));
    float2 slope = (float2((_e68 - _e72), (_e77 - _e81)) / ((2.0 * e)).xx);
    const float _e91 = part((0.5 - (_e60 / pixel)));
    const float _e103 = part((1.0 + (_e60 / (lerp(0.66, 0.24, big.w) * max(big.z, 0.3)))));
    float2 bent = (slope * _e103);
    float beat = ((_e60 * 15.0) + ((way * t_1) * 11.0));
    const float _e117 = part((1.25 + (_e60 * 1.1)));
    float run = ((loud * abs(way)) * _e117);
    float wave = (sin(beat) * run);
    float2 tilt = (((slope * cos(beat)) * run) * way);
    const float _e132 = noise_(((p_6 * 1.9) + float2((t_1 * 0.6), 0.0)));
    const float _e140 = noise_(((p_6 * 1.9) + float2(7.0, (t_1 * 0.5))));
    float2 stir = (float2(_e132, _e140) - (0.5).xx);
    float2 q_3 = (((p_6 - (((bent * _e103) * 0.2) * flow)) + ((stir * 0.5) * flow)) - (tilt * 0.07));
    bool loop_init = true;
    while(true) {
        if (!loop_init) {
            uint _e292 = which;
            which = (_e292 + 1u);
        }
        loop_init = false;
        uint _e178 = which;
        if ((_e178 < 3u)) {
        } else {
            break;
        }
        {
            uint _e183 = which;
            float4 at_2 = spark.lights[_e183];
            if ((at_2.z >= 0.012)) {
                uint _e196 = which;
                float own = ((_e196 == 0u) ? lerp(1.0, 0.16, (flow * (1.0 - big.w))) : 1.0);
                uint _e205 = which;
                const float _e206 = light(q_3, _e205);
                float much = (exp((-(lerp(20.0, 15.0, flow)) * _e206)) * own);
                float3 _e210 = deep;
                uint _e213 = which;
                float4 _e215 = spark.deep[_e213];
                deep = (_e210 + (_e215.xyz * much));
                float3 _e219 = pale;
                uint _e222 = which;
                float4 _e224 = spark.pale[_e222];
                pale = (_e219 + (_e224.xyz * much));
                float _e228 = sum;
                sum = (_e228 + much);
                float _e230 = most;
                most = max(_e230, much);
                float _e232 = upper;
                upper = (_e232 + ((much * dot((q_3 - at_2.xy), float2(-0.6, 0.8))) / max(at_2.z, 0.05)));
                float2 v_1 = (q_3 - at_2.xy);
                float _e247 = heat;
                uint _e250 = which;
                float _e253 = spark.turns[_e250].z;
                heat = (_e247 + (_e253 * exp((-(dot(v_1, v_1)) / ((at_2.z * at_2.z) * 0.16)))));
                uint _e265 = which;
                const float _e266 = light(p_6, _e265);
                float glows = (exp((-5.0 * _e266)) * at_2.z);
                float3 _e272 = air;
                uint _e275 = which;
                float4 _e277 = spark.deep[_e275];
                uint _e281 = which;
                float4 _e283 = spark.pale[_e281];
                air = (_e272 + (lerp(_e277.xyz, _e283.xyz, 0.35) * glows));
                float _e289 = airs;
                airs = (_e289 + glows);
            }
        }
    }
    float3 _e294 = deep;
    float _e295 = sum;
    deep = (_e294 / (_e295).xxx);
    float3 _e298 = pale;
    float _e299 = sum;
    pale = (_e298 / (_e299).xxx);
    float3 _e302 = deep;
    float3 _e303 = pale;
    float _e304 = upper;
    float _e305 = sum;
    const float _e311 = part((0.5 + ((_e304 / _e305) * 0.62)));
    color = lerp(_e302, _e303, _e311);
    float _e314 = most;
    float _e315 = sum;
    const float _e321 = part(((1.0 - (_e314 / _e315)) * 2.0));
    float meet = (_e321 * flow);
    float3 _e323 = color;
    color = lerp(_e323, (1.0).xxx, (pow(meet, 1.6) * 0.5));
    float3 _e331 = color;
    const float3 _e332 = parts(_e331);
    float3 _e336 = pale;
    float _e343 = heat;
    color = ((1.0).xxx - (((1.0).xxx - _e332) * exp((-(((_e336 * 0.9) + (0.35).xxx)) * ((_e343 * 0.9) + (max(wave, 0.0) * 0.8))))));
    float bevel = lerp(1.0, 0.4, small);
    float2 tilted = (bent - (tilt * 0.55));
    const float _e364 = part(length(tilted));
    float2 out_ = (tilted / (max(length(tilted), 0.0001)).xx);
    const float _e374 = part(dot(out_, float2(-0.45, 0.89)));
    const float _e379 = part(dot(out_, float2(0.45, -0.89)));
    float3 _e380 = color;
    float3 _e387 = pale;
    color = (_e380 + ((pow(_e364, 5.0) * (((_e374 * 0.6)).xxx + ((_e379 * 0.34) * _e387))) * bevel));
    float turn_1 = (((atan2(out_.y, (out_.x + ((out_.x == 0.0) ? 0.0001 : 0.0))) / TURN) + 0.1) + (t_1 * 0.04));
    float3 spectrum = (0.5 * cos((TURN * ((turn_1).xxx - float3(0.0, 0.33, 0.67)))));
    float3 _e422 = color;
    color = (_e422 + ((((spectrum * pow(_e364, 7.0)) * 0.3) * bevel) * flow));
    float3 _e431 = color;
    color = (_e431 - ((((pow(_e364, 3.0) * (1.0 - _e374)) * 0.09) * bevel)).xxx);
    float2 from_big = (p_6 - big.xy);
    const float2 _e454 = turned(((from_big / (max(big.z, 0.3)).xx) - float2(-0.27, 0.36)), -0.62);
    float2 shine = (_e454 * float2(4.2, 8.5));
    float3 _e459 = color;
    color = (_e459 + (((((exp(-(pow(dot(shine, shine), 1.6))) * 0.55) * (1.0 - big.w)) * (1.0 - small)) * ((picture_1 > 0.0) ? 0.0 : 1.0))).xxx);
    beyond = max(_e60, 0.0);
    if ((picture_1 > 0.0)) {
        beyond = max(min(_e60, (length(p_6) - picture_1)), 0.0);
    }
    const float _e497 = part(((1.6800001 - length(p_6)) * 3.0));
    float _e498 = beyond;
    float _e505 = beyond;
    float _e516 = spark.waves.z;
    float halo = (((((exp((-(_e498) * 12.0)) * 0.5) + (exp((-(_e505) * 4.0)) * 0.42)) * _e516) * lerp(0.3, 0.62, dark)) * _e497);
    float _e531 = beyond;
    float sound = ((((((max(sin(beat), 0.0) * max(-(way), 0.0)) * loud) * exp((-(_e531) * 3.2))) * 0.55) * _e497) * step(0.0, _e60));
    float2 g = abs(from_big);
    float _e547 = spark.waves.w;
    const float _e569 = part(((_e547 * _e497) * (exp(((-(g.x) * 3.0) - (g.y * 34.0))) + exp(((-(g.y) * 3.0) - (g.x * 34.0))))));
    float3 _e570 = color;
    const float3 _e571 = parts(_e570);
    color = lerp(_e571, (1.0).xxx, _e569);
    float3 _e575 = color;
    const float3 _e576 = parts(_e575);
    float4 light_1 = (float4(_e576, 1.0) * _e91);
    float3 _e580 = pale;
    float4 ray = ((float4(lerp(_e580, (1.0).xxx, (0.5 * dark)), 1.0) * _e569) * 0.9);
    float3 _e591 = air;
    float _e592 = airs;
    const float _e600 = part((halo + sound));
    const float4 _e602 = over(ray, (float4((_e591 / (_e592).xxx), lerp(1.0, 0.62, dark)) * _e600));
    const float4 _e603 = over(light_1, _e602);
    float _e607 = spark.room.z;
    return (_e603 * _e607);
}
