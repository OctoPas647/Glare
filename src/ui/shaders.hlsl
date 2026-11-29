// Glare liquid glass.
// Pass 1/2: separable Gaussian blur of the captured backdrop (half resolution).
// Pass 3: per-pixel rounded-rect SDF for the bar and the panel: refraction (edges bend and magnify
//         what's behind), chromatic fringe, tint (the Liquid Glass slider), specular rim light, soft shadow.

Texture2D Src      : register(t0);
Texture2D Sharp    : register(t1);
SamplerState Lin   : register(s0);

cbuffer Blur : register(b0)
{
    float2 TexelDir;   // (1/w, 0) or (0, 1/h) scaled by spread
    float2 _pad0;
};

struct VSOut { float4 pos : SV_Position; float2 uv : TEXCOORD0; };

VSOut VS(uint id : SV_VertexID)
{
    VSOut o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.uv = uv;
    o.pos = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return o;
}

// 9 bilinear taps = 17-tap Gaussian
float4 BlurPS(VSOut i) : SV_Target
{
    const float w[5] = { 0.1974, 0.1747, 0.1210, 0.0656, 0.0278 };
    const float o[5] = { 0.0, 1.4117, 3.2941, 5.1764, 7.0588 };
    float4 c = Src.SampleLevel(Lin, i.uv, 0) * w[0];
    [unroll] for (int k = 1; k < 5; k++)
    {
        c += Src.SampleLevel(Lin, i.uv + TexelDir * o[k], 0) * w[k];
        c += Src.SampleLevel(Lin, i.uv - TexelDir * o[k], 0) * w[k];
    }
    return float4(c.rgb / 0.9884, 1);
}

cbuffer Glass : register(b1)
{
    float4 Bar;        // x, y, w, h  (pixels, window space)
    float4 Panel;      // x, y, w, h  (h = 0 -> hidden)
    float4 Radii;      // bar radius, panel radius, panel opacity, global opacity
    float4 Tint;       // rgb tint color (linear-ish 0..1), a = tint amount
    float4 Params;     // refraction px, bezel px, blur mix, highlight strength
    float4 Params2;    // window w, window h, border (0/1), dark theme (0/1)
    float4 Params3;    // shadow alpha, shadow size px, saturation, scale
    float4 Quality;    // x: 1 = chromatic refraction (3 taps), 0 = one tap; yz: mouse px; w: 1 = light follows the mouse
};

float sdRoundRect(float2 p, float2 halfSize, float r)
{
    r = min(r, min(halfSize.x, halfSize.y));
    float2 q = abs(p) - halfSize + r;
    return length(max(q, 0)) + min(max(q.x, q.y), 0) - r;
}

float3 sampleGlass(float2 px, float2 winSize, float blurMix)
{
    float2 uv = px / winSize;
    float3 sharp = Sharp.SampleLevel(Lin, uv, 0).rgb;
    float3 soft = Src.SampleLevel(Lin, uv, 0).rgb;
    return lerp(sharp, soft, blurMix);
}

// returns premultiplied color of one glass shape + its shadow
float4 shape(float2 p, float4 rect, float radius, float opacity)
{
    if (rect.z <= 0 || rect.w <= 0 || opacity <= 0.001) return 0;
    float2 winSize = Params2.xy;
    float scale = Params3.w;
    float2 halfSize = rect.zw * 0.5;
    float2 c = rect.xy + halfSize;
    float2 lp = p - c;
    float d = sdRoundRect(lp, halfSize, radius);

    // soft shadow (offset down), only outside the glass
    float ds = sdRoundRect(lp - float2(0, 6 * scale), halfSize, radius);
    float shadow = Params3.x * pow(saturate(1 - ds / (Params3.y)), 2.2);

    float inside = saturate(0.5 - d);
    if (inside <= 0) return float4(0, 0, 0, shadow * opacity);

    // surface normal from the SDF gradient
    float e = 1.0;
    float2 n = float2(
        sdRoundRect(lp + float2(e, 0), halfSize, radius) - sdRoundRect(lp - float2(e, 0), halfSize, radius),
        sdRoundRect(lp + float2(0, e), halfSize, radius) - sdRoundRect(lp - float2(0, e), halfSize, radius));
    n = normalize(n + 1e-5);

    // refraction: near the edge the surface curves, pulling the image inward (lens edge)
    float bezel = min(Params.y, min(halfSize.x, halfSize.y));
    float t = saturate(1 + d / bezel);          // 0 deep inside, 1 at the rim
    float bend = pow(t, 2.6) * Params.x;
    float2 disp = -n * bend;

    // slight chromatic fringe right at the rim
    float3 col;
    if (Quality.x > 0.5)
    {
        float ca = 0.08 * t;
        col.r = sampleGlass(p + disp * (1 + ca), winSize, Params.z).r;
        col.g = sampleGlass(p + disp, winSize, Params.z).g;
        col.b = sampleGlass(p + disp * (1 - ca), winSize, Params.z).b;
    }
    else
    {
        col = sampleGlass(p + disp, winSize, Params.z);
    }

    // vibrancy: boost saturation a little, like macOS materials
    float l = dot(col, float3(0.2126, 0.7152, 0.0722));
    col = lerp(float3(l, l, l), col, Params3.z);

    // tint (Liquid Glass slider: ultra-clear .. fully tinted)
    col = lerp(col, Tint.rgb, Tint.a);

    // light: thin specular rim lit from the top-left, faint counter-light bottom-right
    float rim = pow(saturate(1 + d / (2.2 * scale)), 1.5) * (1 - saturate(-d / (9 * scale)));
    // key light from the top-left, or from the mouse (Quality.yz, when Quality.w = 1)
    float2 keyDir = normalize(float2(-0.45, -1));
    if (Quality.w > 0.5)
    {
        float2 toMouse = Quality.yz - c;
        keyDir = normalize(lerp(keyDir, normalize(toMouse + 1e-3), 0.85));
    }
    float key = pow(saturate(dot(n, keyDir)), 2.0);
    float fill = pow(saturate(dot(n, -keyDir)), 3.0) * 0.45;
    col += rim * (key + fill) * Params.w;
    // inner glow along the bezel
    col += pow(t, 4) * 0.06 * Params.w;
    // top sheen
    float top = saturate(1 - (lp.y + halfSize.y) / (rect.w * 0.6));
    col += top * top * 0.035 * Params.w;

    if (Params2.z > 0.5)
    {
        float b = saturate(1 - abs(d + 0.75 * scale) / (0.75 * scale));
        col = lerp(col, Params2.w > 0.5 ? float3(1, 1, 1) : float3(0, 0, 0), b * 0.28);
    }

    float a = inside;
    // composite glass over its own shadow
    float alpha = a + (1 - a) * shadow;
    return float4(col * a, alpha) * opacity;
}

float4 GlassPS(VSOut i) : SV_Target
{
    float2 p = i.pos.xy;
    float4 b = shape(p, Bar, Radii.x, 1);
    float4 pa = shape(p, Panel, Radii.y, Radii.z);
    // panel sits under the bar
    float4 o = b + pa * (1 - b.a);
    return o * Radii.w;
}
