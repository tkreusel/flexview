// Labels: screen-facing quads anchored at atoms/residues, drawn on top of
// the finished image (no depth test). Coverage comes from the text atlas;
// a halo (the coverage dilated by one texel) keeps text readable on any
// background.

@group(2) @binding(0) var atlas: texture_2d<f32>;
@group(2) @binding(1) var atlas_sampler: sampler;

struct LabelIn {
    @location(0) anchor: vec3<f32>,
    @location(1) offset: vec2<f32>,
    @location(2) size: vec2<f32>,
    @location(3) uv: vec4<f32>,
    @location(4) color: vec4<f32>,
    @location(5) halo: vec4<f32>,
};

struct LabelOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) color: vec4<f32>,
    @location(2) @interpolate(flat) halo: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: LabelIn) -> LabelOut {
    let corner = vec2<f32>(f32(vi & 1u), f32((vi >> 1u) & 1u));
    let clip = frame.proj * (model.model_view * vec4<f32>(inst.anchor, 1.0));
    // Snap the anchor to whole pixels so text stays crisp.
    let half = frame.viewport.xy * 0.5;
    let anchor_px = round((clip.xy / clip.w) * half);
    let px = anchor_px + inst.offset + corner * inst.size;
    var out: LabelOut;
    out.pos = vec4<f32>(px / half * clip.w, 0.0, clip.w);
    // Atlas rows run top to bottom; quad y runs bottom to top.
    out.uv = vec2<f32>(mix(inst.uv.x, inst.uv.z, corner.x), mix(inst.uv.w, inst.uv.y, corner.y));
    out.color = inst.color;
    out.halo = inst.halo;
    return out;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

@fragment
fn fs_main(in: LabelOut) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(atlas));
    let ink = textureSampleLevel(atlas, atlas_sampler, in.uv, 0.0).r;
    var halo = ink;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let o = vec2<f32>(f32(dx), f32(dy)) * texel * 1.5;
            halo = max(halo, textureSampleLevel(atlas, atlas_sampler, in.uv + o, 0.0).r);
        }
    }
    let rgb = mix(in.halo.rgb, in.color.rgb, ink);
    let alpha = max(ink, halo * in.halo.a);
    if alpha <= 0.002 {
        discard;
    }
    return vec4<f32>(srgb_to_linear(rgb), alpha);
}
