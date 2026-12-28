// The Metal version of shader.wgsl, from naga's translation of it (what wgpu ran before).
// Quads are drawn as 4-vertex triangle strips, one instance each; the quad arrives as
// vertex attributes (see the vertex descriptor in gpu/metal.rs), the window size as bytes.
#include <metal_stdlib>
using namespace metal;

struct Quad {
    float2 pos [[attribute(0)]];
    float2 size [[attribute(1)]];
    float4 uv [[attribute(2)]];
    float4 color [[attribute(3)]];
    uint kind [[attribute(4)]];
};

struct Varying {
    float4 clip [[position]];
    float2 uv [[user(loc0), center_perspective]];
    float4 color [[user(loc1), flat]];
    uint kind [[user(loc2), flat]];
};

// As wgpu's default sampler.
constexpr sampler atlas_sampler(coord::normalized, address::clamp_to_edge, filter::nearest, mip_filter::nearest);

vertex Varying quad_vertex(Quad q [[stage_in]], uint index [[vertex_id]], constant float2& screen [[buffer(1)]]) {
    float2 corner = float2(float(index & 1u), float(index >> 1u));
    float2 p = (q.pos + corner * q.size) / screen;
    Varying out;
    out.clip = float4(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
    out.uv = mix(q.uv.xy, q.uv.zw, corner);
    out.color = q.color;
    out.kind = q.kind;
    return out;
}

// Output is premultiplied. Kinds: 0 solid, 1 glyph mask, 2 colour glyph.
fragment float4 quad_fragment(Varying in [[stage_in]], texture2d<float, access::sample> atlas [[texture(0)]]) {
    float4 texel = atlas.sample(atlas_sampler, in.uv, level(0.0));
    switch (in.kind) {
        case 0u: return float4(in.color.rgb * in.color.a, in.color.a);
        case 1u: {
            float a = in.color.a * texel.a;
            return float4(in.color.rgb * a, a);
        }
        default: return texel * in.color.a;
    }
}
