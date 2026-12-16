// Screen-space ambient occlusion at half resolution, in two passes:
// 1. `fs_depth` copies sample 0 of the scene depth for every second pixel
//    into a half-resolution view-depth texture (cheap, cache-friendly reads
//    for the next pass);
// 2. `fs_main` estimates occlusion from that depth only (normals are
//    reconstructed from neighboring depths) and writes the unoccluded
//    fraction and the view depth, which the post pass blurs and upsamples
//    with depth-aware weights.
//
// DEPTH_TEX is substituted by the renderer (multisampled or not).

struct Ssao {
    proj: mat4x4<f32>,
    // full width, full height, half width, half height
    size: vec4<f32>,
    // near, far, radius (Å), bias (Å)
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> ssao: Ssao;
@group(0) @binding(1) var depth_tex: DEPTH_TEX;
@group(0) @binding(2) var half_depth: texture_2d<f32>;

const SAMPLE_COUNT: i32 = 16;
/// View depth written for background pixels.
const BACKGROUND: f32 = 1e9;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_depth(@builtin(position) fc: vec4<f32>) -> @location(0) vec4<f32> {
    let full = vec2<i32>(ssao.size.xy);
    let p = min(vec2<i32>(fc.xy) * 2, full - 1);
    let d = textureLoad(depth_tex, p, 0);
    if d >= 1.0 {
        return vec4<f32>(BACKGROUND);
    }
    let near = ssao.params.x;
    let far = ssao.params.y;
    return vec4<f32>(near * far / (far - d * (far - near)));
}

fn half_size() -> vec2<i32> {
    return vec2<i32>(ssao.size.zw);
}

fn depth_at(q: vec2<i32>) -> f32 {
    return textureLoad(half_depth, clamp(q, vec2<i32>(0), half_size() - 1), 0).r;
}

// View-space position of half-resolution texel `q` (full-resolution pixel
// 2q) at view depth `z`.
fn view_pos(q: vec2<i32>, z: f32) -> vec3<f32> {
    let ndc = vec2<f32>(
        (f32(q.x * 2) + 0.5) / ssao.size.x * 2.0 - 1.0,
        1.0 - (f32(q.y * 2) + 0.5) / ssao.size.y * 2.0,
    );
    return vec3<f32>(ndc.x * z / ssao.proj[0][0], ndc.y * z / ssao.proj[1][1], -z);
}

fn pos_at(q: vec2<i32>) -> vec3<f32> {
    return view_pos(q, depth_at(q));
}

@fragment
fn fs_main(@builtin(position) fc: vec4<f32>) -> @location(0) vec4<f32> {
    let q = vec2<i32>(fc.xy);
    let z = depth_at(q);
    if z >= BACKGROUND {
        return vec4<f32>(1.0, z, 0.0, 0.0);
    }
    let pos = view_pos(q, z);

    // Normal from the neighbors: central differences where the surface is
    // smooth (no faceting noise), the side with the smaller depth step at
    // edges and creases. `ps` is the size of a half-resolution texel in Å.
    let pr = pos_at(q + vec2<i32>(1, 0));
    let pl = pos_at(q - vec2<i32>(1, 0));
    let pu = pos_at(q - vec2<i32>(0, 1));
    let pd = pos_at(q + vec2<i32>(0, 1));
    let ps = 4.0 * z / (ssao.proj[1][1] * ssao.size.y);
    let smooth_x = abs((pr.z - pos.z) - (pos.z - pl.z))
        < 0.5 * min(abs(pr.z - pos.z), abs(pos.z - pl.z)) + 0.25 * ps;
    let smooth_y = abs((pu.z - pos.z) - (pos.z - pd.z))
        < 0.5 * min(abs(pu.z - pos.z), abs(pos.z - pd.z)) + 0.25 * ps;
    var dx = select(pos - pl, pr - pos, abs(pr.z - pos.z) < abs(pos.z - pl.z));
    var dy = select(pos - pd, pu - pos, abs(pu.z - pos.z) < abs(pos.z - pd.z));
    if smooth_x {
        dx = (pr - pl) * 0.5;
    }
    if smooth_y {
        dy = (pu - pd) * 0.5;
    }
    var n = normalize(cross(dx, dy));
    if dot(n, pos) > 0.0 {
        n = -n;
    }

    // Sample rotation from a 4×4 tile of 16 different values; the post
    // pass averages exactly 4×4 texels, which cancels the pattern.
    let cell = (q.x & 3) + 4 * (q.y & 3);
    let bayer = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0,
                               3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
    let noise = (bayer[cell] + 0.5) / 16.0;
    let a = noise * 6.2831853;
    let r = vec3<f32>(cos(a), sin(a), 0.0);
    var t = r - n * dot(r, n);
    if dot(t, t) < 1e-6 {
        t = cross(n, vec3<f32>(0.0, 0.0, 1.0));
    }
    t = normalize(t);
    let b = cross(n, t);

    let radius = ssao.params.z;
    let bias = ssao.params.w + 0.002 * z;
    var occlusion = 0.0;
    for (var i = 0; i < SAMPLE_COUNT; i++) {
        // Directions spread over the hemisphere (golden angle), distances
        // biased toward the center.
        let fi = f32(i) + 0.5;
        let cos_t = 1.0 - fi / f32(SAMPLE_COUNT);
        let sin_t = sqrt(max(1.0 - cos_t * cos_t, 0.0));
        let phi = fi * 2.39996323;
        let s = fract(fi * 0.7548776662 + noise);
        let scale = mix(0.1, 1.0, s * s);
        let v = (t * (cos(phi) * sin_t) + b * (sin(phi) * sin_t) + n * cos_t) * (scale * radius);
        let sample_pos = pos + v;

        let c = ssao.proj * vec4<f32>(sample_pos, 1.0);
        let ndc = c.xy / c.w;
        if abs(ndc.x) > 1.0 || abs(ndc.y) > 1.0 {
            continue;
        }
        let sq = vec2<i32>(
            i32((ndc.x * 0.5 + 0.5) * ssao.size.z),
            i32((0.5 - ndc.y * 0.5) * ssao.size.w),
        );
        let scene_z = depth_at(sq);
        let sample_z = -sample_pos.z;
        if scene_z < sample_z - bias {
            // Occluders much nearer than the radius do not count (range check).
            occlusion += smoothstep(0.0, 1.0, radius / abs(z - scene_z));
        }
    }
    // Slightly more than linear: open surfaces stay bright, pockets get
    // dark, without the harsh contrast that makes noise visible.
    let open = 1.0 - occlusion / f32(SAMPLE_COUNT);
    return vec4<f32>(pow(open, 1.6), z, 0.0, 0.0);
}
