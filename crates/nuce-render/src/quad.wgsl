// Instanced quads: fill + border via edge distance. Rectangles are snapped to whole device
// pixels on the CPU, so the edge distance at a pixel center is k + 0.5 and no pixel is ever
// partially covered (crisp 1 px borders, no anti-aliased bleed).

struct Globals {
    viewport: vec2<f32>, // physical pixels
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

struct Instance {
    @location(0) rect: vec4<f32>,   // x, y, w, h in physical pixels
    @location(1) fill: vec4<f32>,   // sRGB-encoded, straight alpha
    @location(2) border: vec4<f32>,
    @location(3) border_width: f32, // physical pixels
}

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) fill: vec4<f32>,
    @location(3) border: vec4<f32>,
    @location(4) border_width: f32,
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
    out.size = inst.rect.zw;
    out.fill = inst.fill;
    out.border = inst.border;
    out.border_width = inst.border_width;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let d = min(
        min(in.local.x, in.size.x - in.local.x),
        min(in.local.y, in.size.y - in.local.y),
    );
    if d < in.border_width {
        return vec4<f32>(to_target(in.border.rgb), in.border.a);
    }
    return vec4<f32>(to_target(in.fill.rgb), in.fill.a);
}
