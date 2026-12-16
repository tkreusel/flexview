// Full-screen pass after the scene pass:
// * silhouette edges where depth jumps (ChimeraX `graphics silhouettes`),
//   evaluated per MSAA sample so edges stay antialiased;
// * ambient occlusion from the half-resolution SSAO pass, blurred and
//   upsampled with depth-aware weights so it does not bleed across edges;
// * green outline around the selection, from the selection mask;
// * converts the sRGB-valued scene color for the sRGB output texture.
//
// SEL_TEX, DEPTH_TEX and SAMPLES are substituted by the renderer for the
// multisampled or single-sample variant.

struct Post {
    // near, far, silhouette offset (px), depth jump (view depth units)
    params: vec4<f32>,
    sil_color: vec4<f32>,
    sel_color: vec4<f32>,
    // silhouettes on, selection outline width (px), anything selected,
    // ambient occlusion strength (0 = off)
    flags: vec4<f32>,
    // x: toon bands (0 = smooth)
    extra: vec4<f32>,
};

@group(0) @binding(0) var<uniform> post: Post;
@group(0) @binding(1) var color_tex: texture_2d<f32>;
@group(0) @binding(2) var sel_tex: SEL_TEX;
@group(0) @binding(3) var depth_tex: DEPTH_TEX;
// Half resolution: unoccluded fraction, view depth.
@group(0) @binding(4) var ao_tex: texture_2d<f32>;

const SAMPLE_COUNT: i32 = SAMPLES;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn view_depth(d: f32) -> f32 {
    let near = post.params.x;
    let far = post.params.y;
    return near * far / (far - d * (far - near));
}

fn selected_at(p: vec2<i32>, size: vec2<i32>) -> bool {
    let q = clamp(p, vec2<i32>(0), size - 1);
    return textureLoad(sel_tex, q, 0).r > 0.5;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

@fragment
fn fs_main(@builtin(position) fc: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(color_tex));
    let p = vec2<i32>(fc.xy);
    var color = textureLoad(color_tex, p, 0).rgb;

    let d_here = textureLoad(depth_tex, p, 0);
    if post.flags.w > 0.0 && d_here < 1.0 {
        let z = view_depth(d_here);
        let ao_size = vec2<i32>(textureDimensions(ao_tex));
        let base = p / 2;
        let tolerance = 2.0 + 0.03 * z;
        var sum = 0.0;
        var weight = 0.0;
        // Position of this pixel in half-resolution texel units.
        let at = (vec2<f32>(p) + 0.5) * 0.5 - 0.5;
        for (var dy = -1; dy <= 2; dy++) {
            for (var dx = -1; dx <= 2; dx++) {
                let q = base + vec2<i32>(dx, dy);
                let t = textureLoad(ao_tex, clamp(q, vec2<i32>(0), ao_size - 1), 0).rg;
                // Smooth (tent) falloff over the 4×4 window instead of a
                // box: no blocky half-resolution look.
                let off = abs(vec2<f32>(q) - at);
                let spatial = max(1.0 - off.x / 2.2, 0.0) * max(1.0 - off.y / 2.2, 0.0);
                let w = spatial * max(1.0 - abs(t.y - z) / tolerance, 0.0);
                sum += t.x * w;
                weight += w;
            }
        }
        if weight > 1e-3 {
            var ao = sum / weight;
            // Toon: occlusion in flat steps too, like the SVG's bands.
            if post.extra.x >= 2.0 {
                let n = post.extra.x;
                ao = min((floor(ao * n) + 1.0) / n, 1.0);
            }
            color *= mix(1.0, ao, post.flags.w);
        }
    }

    if post.flags.x > 0.5 {
        let o = max(i32(round(post.params.z)), 1);
        let offsets = array<vec2<i32>, 4>(
            vec2<i32>(o, 0), vec2<i32>(-o, 0), vec2<i32>(0, o), vec2<i32>(0, -o)
        );
        let jump = post.params.w;
        // Fast path: no depth step around this pixel at sample 0 and all
        // its samples at the same depth means no edge (most pixels).
        let z0 = view_depth(textureLoad(depth_tex, p, 0));
        var flat_px = true;
        for (var s = 1; s < SAMPLE_COUNT; s++) {
            if abs(view_depth(textureLoad(depth_tex, p, s)) - z0) > jump {
                flat_px = false;
            }
        }
        for (var k = 0; k < 4; k++) {
            let q = clamp(p + offsets[k], vec2<i32>(0), size - 1);
            if abs(view_depth(textureLoad(depth_tex, q, 0)) - z0) > jump {
                flat_px = false;
            }
        }
        if !flat_px {
            // Per sample, so the outline is antialiased.
            var edge = 0.0;
            for (var s = 0; s < SAMPLE_COUNT; s++) {
                let z = view_depth(textureLoad(depth_tex, p, s));
                var e = 0.0;
                for (var k = 0; k < 4; k++) {
                    let q = clamp(p + offsets[k], vec2<i32>(0), size - 1);
                    if z - view_depth(textureLoad(depth_tex, q, s)) > jump {
                        e = 1.0;
                    }
                }
                edge += e;
            }
            color = mix(color, post.sil_color.rgb, edge / f32(SAMPLE_COUNT));
        }
    }

    // flags.z: anything selected at all.
    if post.flags.z > 0.5 && !selected_at(p, size) {
        let w = max(i32(round(post.flags.y)), 1);
        var near_sel = false;
        for (var r = 1; r <= w; r++) {
            for (var dy = -1; dy <= 2; dy++) {
                for (var dx = -1; dx <= 2; dx++) {
                    if (dx != 0 || dy != 0) && selected_at(p + vec2<i32>(dx, dy) * r, size) {
                        near_sel = true;
                    }
                }
            }
        }
        if near_sel {
            color = post.sel_color.rgb;
        }
    }

    return vec4<f32>(srgb_to_linear(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
}
