Texture2D Surface : register(t0);
Texture2D Lightmaps : register(t1);
Texture2D Reflection : register(t2);
SamplerState SurfaceSampler : register(s0);
SamplerState LightSampler : register(s1);

struct Input {
    float3 position : POSITION;
    float2 uv : TEXCOORD0;
    float2 lightUv : TEXCOORD1;
    float4 bounds : TEXCOORD2;
    float4 color : COLOR0;
};

struct Fragment {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    float2 lightUv : TEXCOORD1;
    nointerpolation float4 bounds : TEXCOORD2;
    float inverseDepth : TEXCOORD3;
    float4 color : COLOR0;
};

Fragment vertex_main(Input input) {
    Fragment output;
    output.position = float4(input.position.xy, input.position.z * 4.0, 1.0);
    output.uv = input.uv;
    output.lightUv = input.lightUv;
    output.bounds = input.bounds;
    output.inverseDepth = input.position.z;
    output.color = input.color;
    return output;
}

float4 pixel_main(Fragment input) : SV_Target {
    if (input.bounds.w == -2.0) {
        return saturate(input.color);
    }
    float depth = rcp(max(input.inverseDepth, 0.000001));
    float4 texel = Surface.Sample(SurfaceSampler, input.uv * depth);
    if (input.bounds.w == -3.0) {
        float coverage = texel.r * texel.a;
        return float4(input.color.rgb * coverage, coverage);
    }
    clip(texel.a - input.color.a);
    float3 lighting = 1.0;
    if (input.bounds.w > 0.0) {
        float2 lightUv = clamp(input.lightUv * depth, input.bounds.xy, input.bounds.zw);
        lighting = 4.0 * Lightmaps.SampleLevel(LightSampler, lightUv, 0).rgb;
    } else if (input.bounds.w == 0.0) {
        lighting = lerp(0.62, 1.0, saturate(input.inverseDepth * 680.0));
    }
    return float4(saturate(texel.rgb * input.color.rgb * lighting), 1.0);
}

float4 mirror_main(Fragment input) : SV_Target {
    uint width, height;
    Reflection.GetDimensions(width, height);
    float2 uv = input.position.xy / float2(width, height);
    float3 reflected = Reflection.Sample(LightSampler, uv).rgb;
    // Alpha carries the authored material's contribution for translucent mirrors.
    float tint = input.color.a;
    input.color.a = 0.0;
    return float4(lerp(reflected, pixel_main(input).rgb, tint), 1.0);
}
