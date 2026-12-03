// Instanced glyph quads sampling an R8 coverage atlas (text) or an RGBA8 atlas (color glyphs).
// Glyphs are placed on whole device pixels, so texels are fetched 1:1 without filtering.

struct Globals {
    viewport: vec2<f32>,
    decode_srgb: u32,
    _pad: u32,
}
@group(0) @binding(0) var<uniform> globals: Globals;

// Colors are sRGB-encoded and blended as such. On an sRGB-only target (no Unorm view format)
// the hardware encodes on write, so convert to linear first to get the same stored bytes.
fn to_target(c: vec3<f32>) -> vec3<f32> {
    if globals.decode_srgb == 0u {
        return c;
    }
    return select(pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}
@group(0) @binding(1) var mask_atlas: texture_2d<f32>;
@group(0) @binding(2) var color_atlas: texture_2d<f32>;

struct Instance {
    @location(0) rect: vec4<f32>,  // x, y, w, h in physical pixels
    @location(1) tex: vec4<f32>,   // atlas x, y, w, h in texels
    @location(2) color: vec4<f32>, // sRGB-encoded text color, straight alpha
}

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) tex_origin: vec2<f32>,
    @location(2) color: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: Instance) -> VsOut {
    let corner = vec2<f32>(f32(vi & 1u), f32(vi >> 1u));
    let px = inst.rect.xy + corner * inst.rect.zw;
    var out: VsOut;
    out.position = vec4<f32>(
        px.x / globals.viewport.x * 2.0 - 1.0,
        1.0 - px.y / globals.viewport.y * 2.0,
        0.0,
        1.0,
    );
    out.local = corner * inst.rect.zw;
    out.tex_origin = inst.tex.xy;
    out.color = inst.color;
    return out;
}

@fragment
fn fs_mask(in: VsOut) -> @location(0) vec4<f32> {
    let coord = vec2<i32>(floor(in.tex_origin + in.local));
    let coverage = textureLoad(mask_atlas, coord, 0).r;
    return vec4<f32>(to_target(in.color.rgb), in.color.a * coverage);
}

@fragment
fn fs_color(in: VsOut) -> @location(0) vec4<f32> {
    let coord = vec2<i32>(floor(in.tex_origin + in.local));
    let t = textureLoad(color_atlas, coord, 0);
    return vec4<f32>(to_target(t.rgb), t.a * in.color.a);
}
