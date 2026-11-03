// Atoms as ray-cast sphere impostors: one camera-facing quad per atom,
// exact sphere surface and depth computed per fragment. Edge coverage goes
// to alpha (alpha-to-coverage) so silhouettes are antialiased under MSAA.

struct SphereIn {
    @location(0) center: vec3<f32>,
    @location(1) radius: f32,
    @location(2) color: vec4<f32>,
    @location(3) atom: u32,
    @location(4) flags: u32,
};

struct SphereOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) vpos: vec3<f32>,
    @location(1) @interpolate(flat) center: vec3<f32>,
    @location(2) @interpolate(flat) radius: f32,
    @location(3) @interpolate(flat) color: vec4<f32>,
    @location(4) @interpolate(flat) atom: u32,
    @location(5) @interpolate(flat) flags: u32,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: SphereIn) -> SphereOut {
    let c = (model.model_view * vec4<f32>(inst.center, 1.0)).xyz;
    let r = inst.radius;
    let corner = vec2<f32>(f32(vi & 1u) * 2.0 - 1.0, f32((vi >> 1u) & 1u) * 2.0 - 1.0);
    // Billboard facing the eye, or the light in the shadow pass.
    let ortho = ortho_rays();
    let dist = select(max(length(c), 1e-4), 1e6, ortho);
    let w = select(c / max(length(c), 1e-4), frame.ray.xyz, ortho);
    var u = cross(w, vec3<f32>(0.0, 1.0, 0.0));
    if dot(u, u) < 1e-6 {
        u = cross(w, vec3<f32>(1.0, 0.0, 0.0));
    }
    u = normalize(u);
    let v = cross(u, w);
    // The silhouette cone meets the plane through the center (perpendicular
    // to the view ray) in a circle of radius r / sqrt(1 - r²/d²).
    let k = min(r / dist, 0.99);
    let margin = select(1.5 * pixel_size(dist), 0.05, ortho);
    let half = r / sqrt(1.0 - k * k) + margin;
    let p = c + (u * corner.x + v * corner.y) * half;

    var out: SphereOut;
    out.pos = frame.proj * vec4<f32>(p, 1.0);
    out.vpos = p;
    out.center = c;
    out.radius = r;
    out.color = inst.color;
    out.atom = inst.atom;
    out.flags = inst.flags;
    return out;
}

struct SphereHit {
    p: vec3<f32>,
    n: vec3<f32>,
    alpha: f32,
};

fn hit_sphere(in: SphereOut) -> SphereHit {
    let o = ray_origin(in.vpos);
    let dir = ray_dir(in.vpos);
    let oc = in.center - o;
    let b = dot(dir, oc);
    let q2 = max(dot(oc, oc) - b * b, 0.0);
    let q = sqrt(q2);
    let fw = max(fwidth(q), 1e-6);
    let alpha = clamp((in.radius - q) / fw + 0.5, 0.0, 1.0);
    if alpha <= 0.0 {
        discard;
    }
    let h = sqrt(max(in.radius * in.radius - q2, 0.0));
    let p = o + dir * (b - h);
    return SphereHit(p, normalize(p - in.center), alpha);
}

@fragment
fn fs_main(in: SphereOut) -> FragOutDepth {
    let hit = hit_sphere(in);
    var out: FragOutDepth;
    out.color = vec4<f32>(shade(in.color.rgb, hit.n, hit.p), hit.alpha);
    out.selected = f32(in.flags & 1u);
    out.depth = clip_depth(hit.p);
    return out;
}

@fragment
fn fs_shadow(in: SphereOut) -> @builtin(frag_depth) f32 {
    return clip_depth(hit_sphere(in).p);
}

@fragment
fn fs_pick(in: SphereOut) -> PickOutDepth {
    let hit = hit_sphere(in);
    var out: PickOutDepth;
    out.id = pick_id((in.flags & 1u) != 0u, KIND_ATOM, in.atom);
    out.depth = clip_depth(hit.p);
    return out;
}
