// Shared by the sphere, cylinder and ribbon shaders. Lighting follows
// ChimeraX `lighting default`: key + fill directional lights fixed to the
// camera, ambient, specular from the key light, depth cue toward the
// background. Shading happens on sRGB values like ChimeraX's OpenGL path.

struct Frame {
    proj: mat4x4<f32>,
    // width, height, 1/width, 1/height (pixels)
    viewport: vec4<f32>,
    // View-space directions the lights travel in (normalized).
    key_dir: vec4<f32>,
    fill_dir: vec4<f32>,
    // key diffuse, fill diffuse, ambient, specular
    light: vec4<f32>,
    // specular exponent, depth cue start, depth cue end (view depth), depth cue on
    shade: vec4<f32>,
    fog_color: vec4<f32>,
    // View space → shadow-map clip space (orthographic, from the key light).
    shadow_mat: mat4x4<f32>,
    // x: shadows on, y: depth bias, z: 1 / shadow map size
    shadow: vec4<f32>,
    // Parallel rays for the shadow pass: xyz direction (view space), w on.
    ray: vec4<f32>,
    // x: lighting only (every surface white, for SVG shade bands);
    // y: toon bands (0 = smooth shading)
    mode: vec4<f32>,
};

struct ModelU {
    model_view: mat4x4<f32>,
    normal_mat: mat4x4<f32>,
    // x: model id (written to the pick buffer)
    id: vec4<u32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var shadow_map: texture_depth_2d;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
@group(1) @binding(0) var<uniform> model: ModelU;
// Per residue: packed RGBA8 color, flags (bit 0 selected).
@group(1) @binding(1) var<storage, read> residue_colors: array<vec2<u32>>;

const KIND_ATOM: u32 = 1u;
const KIND_BOND: u32 = 2u;
const KIND_RIBBON: u32 = 3u;
// Map and molecular surfaces (item: residue for molecular surfaces).
const KIND_SURFACE: u32 = 4u;

// Scene pass: color plus a selection mask for the outline.
struct FragOut {
    @location(0) color: vec4<f32>,
    @location(1) selected: f32,
};

struct FragOutDepth {
    @location(0) color: vec4<f32>,
    @location(1) selected: f32,
    @builtin(frag_depth) depth: f32,
};

// Pick pass (one pixel, on demand): what is under the pointer.
// model id, flags (bit 0 selected, bits 1-2 kind), item low, item high
struct PickOut {
    @location(0) id: vec4<u32>,
};

struct PickOutDepth {
    @location(0) id: vec4<u32>,
    @builtin(frag_depth) depth: f32,
};

fn pick_id(selected: bool, kind: u32, item: u32) -> vec4<u32> {
    let flags = select(0u, 1u, selected) | (kind << 1u);
    return vec4<u32>(model.id.x, flags, item & 0xffffu, item >> 16u);
}

// Ray through view-space point `vpos`: from the eye (perspective), or
// parallel to the light in the shadow pass.
fn ortho_rays() -> bool {
    return frame.ray.w > 0.5;
}

fn ray_dir(vpos: vec3<f32>) -> vec3<f32> {
    if ortho_rays() {
        return frame.ray.xyz;
    }
    return normalize(vpos);
}

fn ray_origin(vpos: vec3<f32>) -> vec3<f32> {
    if ortho_rays() {
        return vpos - frame.ray.xyz * 1000.0;
    }
    return vec3<f32>(0.0);
}

// Fraction of the key light reaching view-space point `p` (3×3 PCF).
fn shadow_factor(p: vec3<f32>) -> f32 {
    if frame.shadow.x < 0.5 {
        return 1.0;
    }
    let s = frame.shadow_mat * vec4<f32>(p, 1.0);
    let uv = vec2<f32>(s.x * 0.5 + 0.5, 0.5 - s.y * 0.5);
    if uv.x < 0.0 || uv.y < 0.0 || uv.x > 1.0 || uv.y > 1.0 || s.z > 1.0 {
        return 1.0;
    }
    var lit = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let o = vec2<f32>(f32(dx), f32(dy)) * frame.shadow.z;
            lit += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + o, s.z - frame.shadow.y);
        }
    }
    return lit / 9.0;
}

// `p` is the view-space position (camera at the origin looking down -z).
fn shade(color: vec3<f32>, n: vec3<f32>, p: vec3<f32>) -> vec3<f32> {
    let v = normalize(p);
    let lit = shadow_factor(p);
    let kd = max(-dot(n, frame.key_dir.xyz), 0.0) * lit;
    let fd = max(-dot(n, frame.fill_dir.xyz), 0.0);
    let r = reflect(frame.key_dir.xyz, n);
    var spec = 0.0;
    if kd > 0.0 {
        spec = pow(max(-dot(r, v), 0.0), frame.shade.x) * lit;
    }
    // Ambient a little brighter from above (sky) than from below.
    let ambient = frame.light.z * (0.85 + 0.15 * n.y);
    // Mid gray rather than white so bright lighting does not clip.
    let base = select(color, vec3<f32>(0.5), frame.mode.x > 0.5);
    var light = frame.light.x * kd + frame.light.y * fd + ambient;
    var highlight = frame.light.w * spec;
    // Toon: the lighting in flat bands between its darkest and brightest
    // values, no highlights (a preview of the SVG banded style).
    if frame.mode.y >= 2.0 {
        let n = frame.mode.y;
        let lo = frame.light.z * 0.7;
        let hi = frame.light.z + frame.light.x + frame.light.y;
        let t = clamp((light - lo) / max(hi - lo, 1e-4), 0.0, 0.999);
        light = lo + (floor(t * n) + 0.5) / n * (hi - lo);
        highlight = 0.0;
    }
    var c = base * light + vec3<f32>(highlight);
    if frame.shade.w > 0.5 {
        let d = -p.z;
        let dim = clamp((frame.shade.z - d) / max(frame.shade.z - frame.shade.y, 1e-4), 0.0, 1.0);
        c = mix(frame.fog_color.rgb, c, dim);
    }
    return c;
}

fn clip_depth(p: vec3<f32>) -> f32 {
    let c = frame.proj * vec4<f32>(p, 1.0);
    return c.z / c.w;
}

// Size of one pixel in Å at view depth `d`.
fn pixel_size(d: f32) -> f32 {
    return 2.0 * d / (frame.proj[1][1] * frame.viewport.y);
}

fn unpack_color(c: u32) -> vec4<f32> {
    return unpack4x8unorm(c);
}
