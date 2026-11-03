// Bonds as ray-cast cylinder impostors. Each bond is drawn as the front
// faces of an oriented box around it; the fragment shader intersects the
// view ray with the (uncapped) cylinder. The ends are hidden inside the
// atom spheres. Each half takes its atom's color, like ChimeraX.

struct CylIn {
    @location(0) p0: vec3<f32>,
    @location(1) radius: f32,
    @location(2) p1: vec3<f32>,
    @location(3) flags: u32,
    @location(4) color0: vec4<f32>,
    @location(5) color1: vec4<f32>,
    @location(6) atom0: u32,
    @location(7) atom1: u32,
};

struct CylOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) vpos: vec3<f32>,
    @location(1) @interpolate(flat) a: vec3<f32>,
    @location(2) @interpolate(flat) axis: vec3<f32>,
    @location(3) @interpolate(flat) len_radius: vec2<f32>,
    @location(4) @interpolate(flat) color0: vec4<f32>,
    @location(5) @interpolate(flat) color1: vec4<f32>,
    @location(6) @interpolate(flat) atoms: vec2<u32>,
    @location(7) @interpolate(flat) flags: u32,
};

// Box corners: bit 0 → x, bit 1 → y, bit 2 → along the axis. Triangles wind
// counterclockwise seen from outside, so back faces can be culled.
const BOX: array<u32, 36> = array<u32, 36>(
    1u, 3u, 7u, 1u, 7u, 5u,
    0u, 6u, 2u, 0u, 4u, 6u,
    2u, 6u, 7u, 2u, 7u, 3u,
    0u, 1u, 5u, 0u, 5u, 4u,
    4u, 5u, 7u, 4u, 7u, 6u,
    0u, 3u, 1u, 0u, 2u, 3u,
);

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: CylIn) -> CylOut {
    let a = (model.model_view * vec4<f32>(inst.p0, 1.0)).xyz;
    let b = (model.model_view * vec4<f32>(inst.p1, 1.0)).xyz;
    let d = b - a;
    let len = max(length(d), 1e-5);
    let w = d / len;
    var e1 = cross(w, vec3<f32>(0.0, 1.0, 0.0));
    if dot(e1, e1) < 1e-6 {
        e1 = cross(w, vec3<f32>(1.0, 0.0, 0.0));
    }
    e1 = normalize(e1);
    let e2 = cross(w, e1);

    let c = BOX[vi];
    let x = f32(c & 1u) * 2.0 - 1.0;
    let y = f32((c >> 1u) & 1u) * 2.0 - 1.0;
    let z = f32((c >> 2u) & 1u);
    let far = max(-a.z, -b.z);
    let r = inst.radius + select(1.5 * pixel_size(max(far, 1e-3)), 0.05, ortho_rays());
    let p = a + d * z + (e1 * x + e2 * y) * r;

    var out: CylOut;
    out.pos = frame.proj * vec4<f32>(p, 1.0);
    out.vpos = p;
    out.a = a;
    out.axis = w;
    out.len_radius = vec2<f32>(len, inst.radius);
    out.color0 = inst.color0;
    out.color1 = inst.color1;
    out.atoms = vec2<u32>(inst.atom0, inst.atom1);
    out.flags = inst.flags;
    return out;
}

struct CylHit {
    p: vec3<f32>,
    n: vec3<f32>,
    alpha: f32,
    first: bool,
};

fn hit_cylinder(in: CylOut) -> CylHit {
    let o = ray_origin(in.vpos);
    let dir = ray_dir(in.vpos);
    let w = in.axis;
    let r = in.len_radius.y;
    let a = in.a - o;
    // Components perpendicular to the axis.
    let dp = dir - w * dot(dir, w);
    let ap = a - w * dot(a, w);
    let qa = dot(dp, dp);
    let qb = dot(dp, ap);
    let ok = qa > 1e-8;
    let q2 = max(dot(ap, ap) - select(0.0, qb * qb / qa, ok), 0.0);
    let q = sqrt(q2);
    let fw = max(fwidth(q), 1e-6);
    let alpha = clamp((r - q) / fw + 0.5, 0.0, 1.0);
    if !ok || alpha <= 0.0 {
        discard;
    }
    let disc = max(qb * qb - qa * (dot(ap, ap) - r * r), 0.0);
    let t = (qb - sqrt(disc)) / qa;
    let p = o + dir * t;
    let s = dot(p - in.a, w);
    if s < 0.0 || s > in.len_radius.x {
        discard;
    }
    let n = normalize((p - in.a) - w * s);
    return CylHit(p, n, alpha, s < 0.5 * in.len_radius.x);
}

@fragment
fn fs_main(in: CylOut) -> FragOutDepth {
    let hit = hit_cylinder(in);
    let color = select(in.color1, in.color0, hit.first);
    let sel = select((in.flags & 2u) != 0u, (in.flags & 1u) != 0u, hit.first);
    var out: FragOutDepth;
    out.color = vec4<f32>(shade(color.rgb, hit.n, hit.p), hit.alpha);
    out.selected = select(0.0, 1.0, sel);
    out.depth = clip_depth(hit.p);
    return out;
}

@fragment
fn fs_shadow(in: CylOut) -> @builtin(frag_depth) f32 {
    return clip_depth(hit_cylinder(in).p);
}

@fragment
fn fs_pick(in: CylOut) -> PickOutDepth {
    let hit = hit_cylinder(in);
    let atom = select(in.atoms.y, in.atoms.x, hit.first);
    let sel = select((in.flags & 2u) != 0u, (in.flags & 1u) != 0u, hit.first);
    var out: PickOutDepth;
    out.id = pick_id(sel, KIND_BOND, atom);
    out.depth = clip_depth(hit.p);
    return out;
}
