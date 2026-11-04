// Ribbon meshes. Colors and selection flags come from the per-residue
// storage buffer, so recoloring does not touch the mesh.

struct RibbonIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) residue: u32,
};

struct RibbonOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) vpos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) @interpolate(flat) residue: u32,
    // Per-vertex color of surfaces (coulombic); alpha 0 = residue color.
    @location(3) vcolor: vec4<f32>,
};

// Surfaces: the ribbon vertex plus a color from a second buffer.
struct SurfIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) residue: u32,
    @location(3) vcolor: vec4<f32>,
};

@vertex
fn vs_main(v: RibbonIn) -> RibbonOut {
    let p = (model.model_view * vec4<f32>(v.pos, 1.0)).xyz;
    var out: RibbonOut;
    out.pos = frame.proj * vec4<f32>(p, 1.0);
    out.vpos = p;
    out.normal = (model.normal_mat * vec4<f32>(v.normal.xyz, 0.0)).xyz;
    out.residue = v.residue;
    out.vcolor = vec4<f32>(0.0);
    return out;
}

@vertex
fn vs_surface(v: SurfIn) -> RibbonOut {
    let p = (model.model_view * vec4<f32>(v.pos, 1.0)).xyz;
    var out: RibbonOut;
    out.pos = frame.proj * vec4<f32>(p, 1.0);
    out.vpos = p;
    out.normal = (model.normal_mat * vec4<f32>(v.normal.xyz, 0.0)).xyz;
    out.residue = v.residue;
    out.vcolor = v.vcolor;
    return out;
}

@fragment
fn fs_main(in: RibbonOut) -> FragOut {
    let rc = residue_colors[in.residue];
    var n = normalize(in.normal);
    // Light the inside of open ends like the outside.
    if dot(n, in.vpos) > 0.0 {
        n = -n;
    }
    var out: FragOut;
    let base = select(unpack_color(rc.x).rgb, in.vcolor.rgb, in.vcolor.a > 0.5);
    out.color = vec4<f32>(shade(base, n, in.vpos), 1.0);
    out.selected = f32(rc.y & 1u);
    return out;
}

// Transparent surfaces (maps): blended over the opaque scene, no depth
// write, no selection outline.
@fragment
fn fs_transparent(in: RibbonOut) -> FragOut {
    let rc = residue_colors[in.residue];
    let c = unpack_color(rc.x);
    var n = normalize(in.normal);
    if dot(n, in.vpos) > 0.0 {
        n = -n;
    }
    var out: FragOut;
    // Map surfaces carry alpha in their color, molecular surfaces in the
    // model uniform (id.y, f32 bits).
    let base = select(c.rgb, in.vcolor.rgb, in.vcolor.a > 0.5);
    out.color = vec4<f32>(shade(base, n, in.vpos), c.a * bitcast<f32>(model.id.y));
    out.selected = 0.0;
    return out;
}

@fragment
fn fs_pick_surface(in: RibbonOut) -> PickOut {
    let rc = residue_colors[in.residue];
    var out: PickOut;
    out.id = pick_id((rc.y & 1u) != 0u, KIND_SURFACE, in.residue);
    return out;
}

@fragment
fn fs_pick(in: RibbonOut) -> PickOut {
    let rc = residue_colors[in.residue];
    var out: PickOut;
    out.id = pick_id((rc.y & 1u) != 0u, KIND_RIBBON, in.residue);
    return out;
}
