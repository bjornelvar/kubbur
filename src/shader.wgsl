struct Screen { size: vec2f }
@group(0) @binding(0) var<uniform> screen: Screen;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var nearest: sampler;

struct Quad {
    @location(0) pos: vec2f,
    @location(1) size: vec2f,
    @location(2) uv: vec4f,
    @location(3) color: vec4f,
    @location(4) kind: u32,
}

struct Varying {
    @builtin(position) clip: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) color: vec4f,
    @location(2) @interpolate(flat) kind: u32,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32, quad: Quad) -> Varying {
    let corner = vec2f(f32(index & 1u), f32(index >> 1u));
    let p = (quad.pos + corner * quad.size) / screen.size;
    var out: Varying;
    out.clip = vec4f(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
    out.uv = mix(quad.uv.xy, quad.uv.zw, corner);
    out.color = quad.color;
    out.kind = quad.kind;
    return out;
}

// Output is premultiplied. Kinds: 0 solid, 1 glyph mask, 2 colour glyph.
@fragment
fn fragment(in: Varying) -> @location(0) vec4f {
    let texel = textureSampleLevel(atlas, nearest, in.uv, 0.0);
    switch in.kind {
        case 0u: { return vec4f(in.color.rgb * in.color.a, in.color.a); }
        case 1u: { let a = in.color.a * texel.a; return vec4f(in.color.rgb * a, a); }
        default: { return texel * in.color.a; }
    }
}
