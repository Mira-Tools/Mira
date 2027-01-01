// Textured triangles with two-colour tinting, as Spine models are drawn.
// Textures and output are premultiplied.

cbuffer View : register(b0)
{
    float2 scale;     // from world to clip space
    float2 offset;
    float4 shape;     // left, top, width, height in pixels
    float radius;     // of the shape's corners
    float opacity;
    float2 pad;
};

cbuffer Sheet : register(b1)
{
    float2 part;       // of the texture that the picture takes
    float2 size;       // of the picture, in texels
    float levels;      // of `picture`; what is smaller is in `smaller`
    float upside_down; // the first row is the lowest
    float straight;    // colours are not multiplied with their alpha
    float covered;     // the alpha is in the red channel of `cover`
};

Texture2D picture : register(t0);
Texture2D smaller : register(t1);
Texture2D cover : register(t2);
SamplerState linear_sampler : register(s0);

struct Input
{
    float2 position : POSITION;
    float2 uv : TEXCOORD0;
    float4 light : COLOR0;
    float4 dark : COLOR1;
    float4 within : TEXCOORD1;
};

struct Varying
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    float4 light : COLOR0;
    float3 dark : COLOR1;
    nointerpolation float4 within : TEXCOORD1;
};

Varying vertex(Input input)
{
    Varying output;
    output.position = float4(input.position * scale + offset, 0, 1);
    output.uv = input.uv;
    output.light = input.light;
    output.dark = input.dark.rgb;
    output.within = input.within;
    return output;
}

float coverage(float2 at)
{
    if (radius <= 0)
        return 1;
    float2 half_size = shape.zw * 0.5;
    float2 away = abs(at - shape.xy - half_size) - half_size + radius;
    float distance = length(max(away, 0)) + min(max(away.x, away.y), 0) - radius;
    return saturate(0.5 - distance);
}

// Drawings look sharper with slightly larger levels.
static const float BIAS = -0.4;

float4 look_up(float2 uv, float2 across, float2 down)
{
    float2 x = across * size, y = down * size;
    float level = max(0.5 * log2(max(max(dot(x, x), dot(y, y)), 1e-12)) + BIAS, 0);
    float2 at = (upside_down > 0 ? float2(uv.x, 1 - uv.y) : uv) * part;
    float last = levels - 1;
    float4 texel = picture.SampleLevel(linear_sampler, at, min(level, last));
    if (covered > 0)
        texel.a = cover.SampleLevel(linear_sampler, at, min(level, last)).r;
    texel.rgb *= straight > 0 ? texel.a : 1;
    if (level > last)
    {
        float4 small = smaller.SampleLevel(linear_sampler, uv, level - levels);
        texel = lerp(texel, small, saturate(level - last));
    }
    return texel;
}

float4 pixel(Varying input) : SV_Target
{
    // Samples keep half a texel away from what lies beside the rectangle.
    float2 inset = min(0.5 / size, (input.within.zw - input.within.xy) * 0.5);
    float2 held = clamp(input.uv, input.within.xy + inset, input.within.zw - inset);
    // One pixel of the screen fades out what lies beyond it.
    float2 beyond = abs(input.uv - clamp(input.uv, input.within.xy, input.within.zw)) / max(fwidth(input.uv), 1e-7);
    float inside = saturate(1 - max(beyond.x, beyond.y));
    float4 texel = look_up(held, ddx(input.uv), ddy(input.uv));
    float3 color = (texel.a - texel.rgb) * input.dark + texel.rgb * input.light.rgb;
    return float4(color, texel.a) * (input.light.a * opacity * inside * coverage(input.position.xy));
}
