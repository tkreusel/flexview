//! Sessions: `save x.fvs` / `open x.fvs`.
//!
//! JSON with the camera, graphics settings, aliases and, per model, its
//! source file (path and model index within the file), id, name,
//! placement, visibility, color, last RMSD, secondary structure, labels
//! and display state. Per-atom and per-residue arrays are run-length
//! encoded (`[[count, value], …]`), which keeps 100 designs small. Opening
//! re-reads the source files (in parallel) and replaces the scene.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use flexview_core::glam::{Affine3A, Quat, Vec3};
use flexview_core::{
    AtomStyle, HelixMode, Label, LabelTarget, Lighting, Material, ModelId, ModelSource, Quality,
    Rgba, RibbonStyle, SecStruct, SsStyle, Structure, XSection,
};
use serde_json::{Value, json};

use crate::{CmdError, Session};

const VERSION: u64 = 1;

fn rle<T: PartialEq + Copy>(values: &[T], encode: impl Fn(T) -> Value) -> Value {
    let mut runs: Vec<Value> = Vec::new();
    let mut i = 0;
    while i < values.len() {
        let mut j = i + 1;
        while j < values.len() && values[j] == values[i] {
            j += 1;
        }
        runs.push(json!([j - i, encode(values[i])]));
        i = j;
    }
    Value::Array(runs)
}

fn unrle<T: Clone>(
    v: &Value,
    n: usize,
    decode: impl Fn(&Value) -> Option<T>,
) -> Result<Vec<T>, String> {
    let mut out = Vec::with_capacity(n);
    for run in v.as_array().ok_or("expected a run list")? {
        let count = run[0].as_u64().ok_or("bad run length")? as usize;
        let value = decode(&run[1]).ok_or("bad run value")?;
        out.extend(std::iter::repeat_n(value, count));
    }
    if out.len() != n {
        return Err(format!("expected {n} values, found {}", out.len()));
    }
    Ok(out)
}

fn color_value(c: Rgba) -> Value {
    json!(u32::from_be_bytes(c))
}

fn color_of(v: &Value) -> Option<Rgba> {
    Some(u32::try_from(v.as_u64()?).ok()?.to_be_bytes())
}

fn floats(v: &Value) -> Option<Vec<f32>> {
    v.as_array()?
        .iter()
        .map(|x| x.as_f64().map(|f| f as f32))
        .collect()
}

fn ss_code(s: SecStruct) -> u8 {
    match s {
        SecStruct::Coil => 0,
        SecStruct::Helix => 1,
        SecStruct::Strand => 2,
    }
}

fn style_code(s: AtomStyle) -> u8 {
    match s {
        AtomStyle::Stick => 0,
        AtomStyle::Ball => 1,
        AtomStyle::Sphere => 2,
    }
}

/// `dir`: the session file's folder; source files below it are also stored
/// relative to it, so a project folder can be moved as a whole.
fn model_json(m: &flexview_core::Model, dir: &Path) -> Option<Value> {
    let src = m.source.as_ref()?;
    let relative = src
        .path
        .strip_prefix(dir)
        .ok()
        .map(|r| r.to_string_lossy().replace('\\', "/"));
    let st = &m.structure;
    let d = &st.display;
    let labels: Vec<Value> = d
        .labels
        .iter()
        .map(|l| {
            let (kind, index) = match l.target {
                LabelTarget::Atom(a) => ("atom", a),
                LabelTarget::Residue(r) => ("residue", r),
            };
            json!({
                "kind": kind, "index": index, "text": l.text,
                "color": l.color.map(color_value), "size": l.size,
            })
        })
        .collect();
    Some(json!({
        "id": [m.id.top, m.id.sub],
        "file": src.path.to_string_lossy(),
        "relative": relative,
        "index": src.index,
        "chains": src.chains,
        "name": st.name,
        "atoms": st.atoms.len(),
        "position": m.position.to_cols_array(),
        "shown": m.shown,
        "color": color_value(m.color),
        "rmsd": m.rmsd.map(|(r, v)| json!([r.top, r.sub, v])),
        "ss": rle(&st.residues.ss, |s| json!(ss_code(s))),
        "ss_id": rle(&st.residues.ss_id, |s| json!(s)),
        "ss_from_file": st.ss_from_file,
        "atom_color": rle(&d.atom_color, color_value),
        "atom_shown": rle(&d.atom_shown, |b| json!(b)),
        "atom_style": rle(&d.atom_style, |s| json!(style_code(s))),
        "ribbon_shown": rle(&d.ribbon_shown, |b| json!(b)),
        "ribbon_color": rle(&d.ribbon_color, color_value),
        "ladder_shown": rle(&d.ladder_shown, |b| json!(b)),
        "labels": labels,
        "ribbon_style": ribbon_style_json(&d.ribbon_style),
        // NaN (no value) is written as null.
        "residue_attrs": st.residue_attrs,
        "scores": m.scores,
        "pae": m.pae.as_ref().and_then(|p| p.file.as_ref()).map(|f| f.to_string_lossy()),
        "surface": m.surface.as_ref().map(|x| json!({
            "probe": x.params.probe,
            "spacing": x.params.spacing,
            "resolution": x.params.resolution,
            "transparency": x.transparency,
            "shown": x.shown,
            "chains": x.chains,
        })),
        "volume": m.volume.as_ref().map(|v| {
            let d = &v.display;
            json!({
                "level": d.level,
                "color": color_value(d.color),
                "style": match d.style {
                    flexview_core::volume::VolumeStyle::Surface => "surface",
                    flexview_core::volume::VolumeStyle::Mesh => "mesh",
                },
                "step": d.step,
                "surface_shown": d.surface_shown,
            })
        }),
    }))
}

/// Write the session. Models not opened from a file are skipped (logged).
pub fn save(s: &mut Session, path: &Path) -> Result<(), CmdError> {
    let scene = &s.scene;
    let dir = absolute_dir(path);
    let mut models = Vec::new();
    let mut skipped = 0;
    for m in scene.models() {
        match model_json(m, &dir) {
            Some(v) => models.push(v),
            None => skipped += 1,
        }
    }
    let c = &scene.camera;
    let g = &scene.graphics;
    let l = &g.lighting;
    let q = &g.quality;
    let doc = json!({
        "flexview_session": VERSION,
        "camera": {
            "rotation": c.rotation.to_array(), "center": c.center.to_array(),
            "distance": c.distance, "fov_y": c.fov_y,
        },
        "independent_rotation": scene.independent_rotation,
        "graphics": {
            "background": color_value(g.background),
            "silhouettes": g.silhouettes,
            "silhouette_width": g.silhouette_width,
            "silhouette_color": color_value(g.silhouette_color),
            "silhouette_depth_jump": g.silhouette_depth_jump,
            "lighting": [l.key_intensity, l.fill_intensity, l.ambient_intensity],
            "ambient_occlusion": l.ambient_occlusion,
            "shadows": l.shadows,
            "toon_bands": l.toon_bands,
            "depth_cue": l.depth_cue,
            "material": [g.material.specular, g.material.exponent],
            "quality": {"antialias": q.antialias, "render_scale": q.render_scale,
                        "ribbon_divisions": q.ribbon_divisions},
        },
        "aliases": s.aliases,
        "color_key": scene.color_key.as_ref().map(|k| json!({
            "title": k.title,
            "stops": k.stops.iter().map(|(v, c)| json!([v, color_value(*c)])).collect::<Vec<_>>(),
            "shown": k.shown,
            "position": k.position.name(),
        })),
        "pseudobonds": scene.pseudobonds.iter().map(|g| json!({
            "name": g.name,
            "color": color_value(g.color),
            "radius": g.radius,
            "dashes": g.dashes,
            "show_distance": g.show_distance,
            "bonds": g.bonds.iter().map(|(a, b)| json!([
                a.0.top, a.0.sub, a.1, b.0.top, b.0.sub, b.1
            ])).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "models": models,
    });
    let text = serde_json::to_string(&doc).map_err(|e| CmdError::Failed(e.to_string()))?;
    std::fs::write(path, text)
        .map_err(|e| CmdError::Failed(format!("cannot write {}: {e}", path.display())))?;
    if skipped > 0 {
        s.log.warn(format!(
            "{skipped} models without a source file were not saved"
        ));
    }
    Ok(())
}

fn absolute_dir(path: &Path) -> PathBuf {
    let dir = path.parent().unwrap_or(Path::new(""));
    std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf())
}

/// The model's file: the stored path if it exists, else the path relative
/// to the session file (the folder was moved).
fn source_path(m: &Value, dir: &Path) -> Option<PathBuf> {
    let file = PathBuf::from(m["file"].as_str()?);
    if file.exists() {
        return Some(file);
    }
    match m["relative"].as_str().map(|r| dir.join(r)) {
        Some(moved) if moved.exists() => Some(moved),
        _ => Some(file),
    }
}

fn field<'a>(v: &'a Value, key: &str) -> Result<&'a Value, String> {
    v.get(key).ok_or_else(|| format!("missing \"{key}\""))
}

/// Restore display state of model `st` from its session entry.
fn apply_model(st: &mut Structure, m: &Value) -> Result<(), String> {
    let n = st.atoms.len();
    let r = st.residues.len();
    if field(m, "atoms")?.as_u64() != Some(n as u64) {
        return Err(format!("the file now has {n} atoms; was it changed?"));
    }
    st.name = field(m, "name")?.as_str().unwrap_or_default().to_string();
    let codes = |v: &Value| v.as_u64();
    st.residues.ss = unrle(field(m, "ss")?, r, |v| {
        Some(match codes(v)? {
            1 => SecStruct::Helix,
            2 => SecStruct::Strand,
            _ => SecStruct::Coil,
        })
    })?;
    st.residues.ss_id = unrle(field(m, "ss_id")?, r, |v| Some(v.as_u64()? as u32))?;
    st.ss_from_file = field(m, "ss_from_file")?.as_bool().unwrap_or(false);
    let d = &mut st.display;
    d.atom_color = unrle(field(m, "atom_color")?, n, color_of)?;
    d.atom_shown = unrle(field(m, "atom_shown")?, n, Value::as_bool)?;
    d.atom_style = unrle(field(m, "atom_style")?, n, |v| {
        Some(match codes(v)? {
            1 => AtomStyle::Ball,
            2 => AtomStyle::Sphere,
            _ => AtomStyle::Stick,
        })
    })?;
    d.ribbon_shown = unrle(field(m, "ribbon_shown")?, r, Value::as_bool)?;
    d.ribbon_color = unrle(field(m, "ribbon_color")?, r, color_of)?;
    // Absent in sessions from before ladders: shown for nucleic cartoons.
    d.ladder_shown = match m.get("ladder_shown") {
        Some(v) => unrle(v, r, Value::as_bool)?,
        None => (0..r)
            .map(|i| {
                d.ribbon_shown[i] && st.residues.kind[i] == flexview_core::ResidueKind::Nucleic
            })
            .collect(),
    };
    // Absent in sessions from before cartoon styles.
    d.ribbon_style = ribbon_style_of(&m["ribbon_style"]);
    st.residue_attrs.clear();
    for (name, values) in m["residue_attrs"].as_object().into_iter().flatten() {
        let v: Vec<f32> = values
            .as_array()
            .into_iter()
            .flatten()
            .map(|x| x.as_f64().map_or(f32::NAN, |x| x as f32))
            .collect();
        if v.len() == r {
            st.residue_attrs.insert(name.clone(), v);
        }
    }
    d.labels.clear();
    for l in field(m, "labels")?.as_array().ok_or("bad labels")? {
        let index = l["index"].as_u64().ok_or("bad label")? as u32;
        let target = match l["kind"].as_str() {
            Some("atom") if (index as usize) < n => LabelTarget::Atom(index),
            Some("residue") if (index as usize) < r => LabelTarget::Residue(index),
            _ => continue,
        };
        d.labels.push(Label {
            target,
            text: l["text"].as_str().unwrap_or_default().to_string(),
            color: color_of(&l["color"]),
            size: l["size"].as_f64().unwrap_or(18.0) as f32,
        });
    }
    Ok(())
}

fn ribbon_style_json(st: &RibbonStyle) -> Value {
    let ss = |s: &SsStyle| {
        json!({
            "width": s.width, "thickness": s.thickness,
            "xsection": match s.xsection {
                XSection::Oval => "oval",
                XSection::Rectangle => "rectangle",
                XSection::Barbell => "barbell",
            },
            "arrow": s.arrow, "arrow_scale": s.arrow_scale,
        })
    };
    json!({
        "helix": ss(&st.helix), "strand": ss(&st.strand),
        "coil": ss(&st.coil), "nucleic": ss(&st.nucleic),
        "tube": st.helix_mode == HelixMode::Tube,
        "tube_radius": st.tube_radius,
    })
}

/// Defaults for anything missing.
fn ribbon_style_of(v: &Value) -> RibbonStyle {
    let mut st = RibbonStyle::default();
    if !v.is_object() {
        return st;
    }
    let ss = |v: &Value, s: &mut SsStyle| {
        let num = |k: &str, x: &mut f32| {
            if let Some(f) = v[k].as_f64().filter(|f| *f > 0.0) {
                *x = f as f32;
            }
        };
        num("width", &mut s.width);
        num("thickness", &mut s.thickness);
        num("arrow_scale", &mut s.arrow_scale);
        if let Some(b) = v["arrow"].as_bool() {
            s.arrow = b;
        }
        match v["xsection"].as_str() {
            Some("oval") => s.xsection = XSection::Oval,
            Some("rectangle") => s.xsection = XSection::Rectangle,
            Some("barbell") => s.xsection = XSection::Barbell,
            _ => {}
        }
    };
    ss(&v["helix"], &mut st.helix);
    ss(&v["strand"], &mut st.strand);
    ss(&v["coil"], &mut st.coil);
    ss(&v["nucleic"], &mut st.nucleic);
    if v["tube"].as_bool() == Some(true) {
        st.helix_mode = HelixMode::Tube;
    }
    st.tube_radius = v["tube_radius"].as_f64().map(|r| r as f32);
    st
}

fn model_id(v: &Value) -> Option<ModelId> {
    Some(ModelId::sub(v[0].as_u64()? as u32, v[1].as_u64()? as u32))
}

/// Add a map model from its session entry.
fn restore_map(
    s: &mut Session,
    id: ModelId,
    m: &Value,
    file: &Path,
    grid: flexview_core::volume::Grid,
    problems: &mut Vec<String>,
) {
    let name = m["name"].as_str().unwrap_or("map");
    if !s.scene.add_volume_with_id(id, name, grid) {
        problems.push(format!("{id} appears twice"));
        return;
    }
    let model = s.scene.get_mut(id).expect("just added");
    model.source = Some(ModelSource {
        path: file.to_path_buf(),
        index: 0,
        chains: None,
    });
    model.shown = m["shown"].as_bool().unwrap_or(true);
    if let Some(c) = color_of(&m["color"]) {
        model.color = c;
    }
    let v = &m["volume"];
    let d = &mut model.volume.as_mut().expect("map").display;
    if let Some(l) = v["level"].as_f64() {
        d.level = l as f32;
    }
    if let Some(c) = color_of(&v["color"]) {
        d.color = c;
    }
    if v["style"].as_str() == Some("mesh") {
        d.style = flexview_core::volume::VolumeStyle::Mesh;
    }
    if let Some(step) = v["step"].as_u64().filter(|&n| (1..=64).contains(&n)) {
        d.step = step as usize;
    }
    d.surface_shown = v["surface_shown"].as_bool().unwrap_or(true);
    if let Some(p) = floats(&m["position"]).filter(|p| p.len() == 12) {
        let pos = Affine3A::from_cols_array(&p.try_into().expect("12 floats"));
        s.scene.set_position(id, pos);
    }
}

/// Replace the scene with the session in `path`.
pub fn restore(s: &mut Session, path: &Path) -> Result<(), CmdError> {
    let fail = |e: String| CmdError::Failed(format!("{}: {e}", path.display()));
    let text = std::fs::read_to_string(path).map_err(|e| fail(e.to_string()))?;
    let doc: Value =
        serde_json::from_str(&text).map_err(|e| fail(format!("not a session ({e})")))?;
    if doc["flexview_session"].as_u64() != Some(VERSION) {
        return Err(fail("not a flexview session (or a newer version)".into()));
    }

    // Read every source file once, in parallel.
    let models = doc["models"].as_array().cloned().unwrap_or_default();
    let dir = absolute_dir(path);
    let mut files: Vec<PathBuf> = models.iter().filter_map(|m| source_path(m, &dir)).collect();
    files.sort();
    files.dedup();
    let (map_files, files): (Vec<PathBuf>, Vec<PathBuf>) = files
        .into_iter()
        .partition(|p| flexview_io::mrc::is_map_path(p));
    let maps: BTreeMap<PathBuf, Result<flexview_core::volume::Grid, String>> = {
        use rayon::prelude::*;
        map_files
            .par_iter()
            .map(|p| {
                let grid = flexview_io::mrc::read_map(p)
                    .map(|m| m.grid)
                    .map_err(|e| e.to_string());
                (p.clone(), grid)
            })
            .collect()
    };
    let read: BTreeMap<PathBuf, Result<Vec<Structure>, String>> = files
        .iter()
        .cloned()
        .zip(flexview_io::read_many(&files))
        .map(|(p, r)| {
            (
                p,
                r.map(|parsed| parsed.into_models())
                    .map_err(|e| e.to_string()),
            )
        })
        .collect();

    let ids = s.scene.ids();
    for id in ids {
        s.scene.remove(id);
    }
    s.scene.motions.clear();
    let mut problems = Vec::new();
    for m in &models {
        let (Some(id), Some(file)) = (model_id(&m["id"]), source_path(m, &dir)) else {
            problems.push("model entry without id or file".to_string());
            continue;
        };
        let index = m["index"].as_u64().unwrap_or(0) as usize;
        if m["volume"].is_object() {
            match maps.get(&file) {
                Some(Ok(grid)) => restore_map(s, id, m, &file, grid.clone(), &mut problems),
                Some(Err(e)) => problems.push(format!("{id}: {}: {e}", file.display())),
                None => {}
            }
            continue;
        }
        let chains: Option<Vec<String>> = m["chains"].as_array().map(|c| {
            c.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        });
        let structure = match read.get(&file) {
            Some(Ok(all)) => match all.get(index) {
                // Copies made by `sym` keep only some chains.
                Some(st) => match &chains {
                    Some(c) => st.subset(&st.chain_mask(c)),
                    None => st.clone(),
                },
                None => {
                    let file = file.display();
                    problems.push(format!("{id}: {file} has no model {}", index + 1));
                    continue;
                }
            },
            Some(Err(e)) => {
                problems.push(format!("{id}: {}: {e}", file.display()));
                continue;
            }
            None => continue,
        };
        let color = color_of(&m["color"]).unwrap_or([200, 200, 200, 255]);
        if !s.scene.add_with_id(id, structure, color) {
            problems.push(format!("{id} appears twice"));
            continue;
        }
        let model = s.scene.get_mut(id).expect("just added");
        model.source = Some(ModelSource {
            path: file,
            index,
            chains,
        });
        if let Err(e) = apply_model(&mut model.structure, m) {
            problems.push(format!("{id}: {e} (display state not restored)"));
        }
        model.shown = m["shown"].as_bool().unwrap_or(true);
        model.scores = m["scores"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_f64()? as f32)))
            .collect();
        model.rmsd = m["rmsd"].as_array().and_then(|r| {
            Some((
                ModelId::sub(r[0].as_u64()? as u32, r[1].as_u64()? as u32),
                r[2].as_f64()? as f32,
            ))
        });
        if let Some(file) = m["pae"].as_str() {
            let st = &s.scene.get(id).expect("just added").structure;
            match flexview_io::pae::read_pae(Path::new(file))
                .map_err(|e| e.to_string())
                .and_then(|x| {
                    flexview_core::pae::Pae::new(x.n, x.values, st, Some(PathBuf::from(file)))
                }) {
                Ok(pae) => s.scene.set_pae(id, Some(std::sync::Arc::new(pae))),
                Err(e) => problems.push(format!("{id}: PAE {file}: {e}")),
            }
        }
        if let Some(p) = floats(&m["position"]).filter(|p| p.len() == 12) {
            let pos = Affine3A::from_cols_array(&p.try_into().expect("12 floats"));
            s.scene.set_position(id, pos);
        }
    }

    s.scene.color_key = doc["color_key"]
        .as_object()
        .map(|k| flexview_core::attributes::ColorKey {
            title: k["title"].as_str().unwrap_or_default().to_string(),
            stops: k["stops"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| Some((s[0].as_f64()? as f32, color_of(&s[1])?)))
                .collect(),
            shown: k["shown"].as_bool().unwrap_or(false),
            position: k["position"]
                .as_str()
                .and_then(flexview_core::attributes::KeyPosition::parse)
                .unwrap_or_default(),
        });

    // Pseudobonds (distances, contacts, H-bonds), where both atoms exist.
    s.scene.pseudobonds.clear();
    for g in doc["pseudobonds"].as_array().into_iter().flatten() {
        let atom =
            |top: &Value, sub: &Value, a: &Value| -> Option<flexview_core::contacts::AtomRef> {
                let id = ModelId::sub(top.as_u64()? as u32, sub.as_u64()? as u32);
                let a = a.as_u64()? as u32;
                let m = s.scene.get(id)?;
                ((a as usize) < m.structure.atoms.len()).then_some((id, a))
            };
        let bonds = g["bonds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| Some((atom(&b[0], &b[1], &b[2])?, atom(&b[3], &b[4], &b[5])?)))
            .collect();
        s.scene.set_pseudobonds(flexview_core::PseudobondGroup {
            name: g["name"].as_str().unwrap_or("pseudobonds").to_string(),
            color: color_of(&g["color"]).unwrap_or([255, 215, 0, 255]),
            radius: g["radius"].as_f64().unwrap_or(0.1) as f32,
            dashes: g["dashes"].as_u64().unwrap_or(6) as u32,
            show_distance: g["show_distance"].as_bool().unwrap_or(false),
            bonds,
        });
    }

    // Molecular surfaces are recomputed (all chains in parallel).
    for m in &models {
        let (Some(id), x) = (model_id(&m["id"]), &m["surface"]) else {
            continue;
        };
        if !x.is_object() || s.scene.get(id).is_none() {
            continue;
        }
        let chains: Vec<String> = x["chains"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|c| c.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let p = flexview_core::molsurf::SurfaceParams {
            probe: x["probe"].as_f64().unwrap_or(1.4) as f32,
            spacing: x["spacing"].as_f64().unwrap_or(0.5) as f32,
            resolution: x["resolution"].as_f64().map(|r| r as f32),
        };
        let t = x["transparency"].as_f64().map(|t| t as f32);
        match crate::commands::compute_surfaces(s, &[(id, chains)], &p, t) {
            Ok(()) => {
                if x["shown"].as_bool() == Some(false) {
                    if let Some(ms) = s.scene.get_mut(id).and_then(|m| m.surface.as_mut()) {
                        ms.shown = false;
                    }
                }
            }
            Err(e) => problems.push(format!("{id}: surface: {e}")),
        }
    }

    let c = &doc["camera"];
    let cam = &mut s.scene.camera;
    if let Some(r) = floats(&c["rotation"]).filter(|v| v.len() == 4) {
        cam.rotation = Quat::from_array([r[0], r[1], r[2], r[3]]).normalize();
    }
    if let Some(v) = floats(&c["center"]).filter(|v| v.len() == 3) {
        cam.center = Vec3::new(v[0], v[1], v[2]);
    }
    cam.distance = c["distance"].as_f64().map_or(cam.distance, |d| d as f32);
    cam.fov_y = c["fov_y"].as_f64().map_or(cam.fov_y, |d| d as f32);
    s.scene.independent_rotation = doc["independent_rotation"].as_bool().unwrap_or(false);

    let g = &doc["graphics"];
    let gr = &mut s.scene.graphics;
    gr.background = color_of(&g["background"]).unwrap_or(gr.background);
    gr.silhouettes = g["silhouettes"].as_bool().unwrap_or(gr.silhouettes);
    gr.silhouette_width = g["silhouette_width"]
        .as_f64()
        .map_or(gr.silhouette_width, |v| v as f32);
    gr.silhouette_color = color_of(&g["silhouette_color"]).unwrap_or(gr.silhouette_color);
    gr.silhouette_depth_jump = g["silhouette_depth_jump"]
        .as_f64()
        .map_or(gr.silhouette_depth_jump, |v| v as f32);
    if let Some(l) = floats(&g["lighting"]).filter(|v| v.len() == 3) {
        gr.lighting = Lighting {
            toon_bands: g["toon_bands"].as_u64().unwrap_or(0).min(8) as u32,
            key_intensity: l[0],
            fill_intensity: l[1],
            ambient_intensity: l[2],
            ambient_occlusion: g["ambient_occlusion"].as_bool().unwrap_or(true),
            shadows: g["shadows"].as_bool().unwrap_or(false),
            depth_cue: g["depth_cue"].as_bool().unwrap_or(true),
        };
    }
    if let Some(m) = floats(&g["material"]).filter(|v| v.len() == 2) {
        gr.material = Material {
            specular: m[0],
            exponent: m[1],
        };
    }
    let q = &g["quality"];
    gr.quality = Quality {
        antialias: q["antialias"].as_u64().map_or(4, |v| v as u32),
        render_scale: q["render_scale"].as_f64().map_or(1.0, |v| v as f32),
        ribbon_divisions: q["ribbon_divisions"].as_u64().map(|v| v as u32),
    };
    if let Some(aliases) = doc["aliases"].as_object() {
        for (k, v) in aliases {
            if let Some(v) = v.as_str() {
                s.aliases.insert(k.clone(), v.to_string());
            }
        }
    }
    for p in &problems {
        s.log.warn(p.clone());
    }
    s.log.info(format!(
        "Opened session {} ({} models)",
        path.display(),
        s.scene.models().len()
    ));
    Ok(())
}
