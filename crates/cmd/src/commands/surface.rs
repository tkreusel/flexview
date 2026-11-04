//! surface, transparency

use std::collections::BTreeSet;
use std::sync::Arc;

use flexview_core::glam::Vec3;
use flexview_core::isosurface::SurfaceMesh;
use flexview_core::molsurf::{
    MolSurface, SurfaceParams, surface as chain_surface, vertex_residues,
};
use flexview_core::residue::ResidueKind;
use flexview_core::{ModelId, Rgba};
use rayon::prelude::*;

use super::{require_models, resolve};
use crate::args::Args;
use crate::{CmdError, Session};

/// One chain's atoms to enclose.
struct ChainJob {
    model: ModelId,
    chain: String,
    points: Vec<Vec3>,
    radii: Vec<f32>,
    weights: Vec<f32>,
    residues: Vec<u32>,
}

/// `surface [spec] [probeRadius 1.4] [gridSpacing 0.5] [resolution r]
/// [transparency t]`, `surface hide|close [spec]`.
pub fn surface(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if a.eat("hide") {
        return show_surfaces(s, a, false);
    }
    if a.eat("close") || a.eat("delete") {
        let sel = resolve(s, a.spec()?.as_ref());
        a.finish()?;
        for id in sel.models() {
            if s.scene.get(id).is_some_and(|m| m.surface.is_some()) {
                s.scene.get_mut(id).expect("model").surface = None;
            }
        }
        return Ok(());
    }
    let spec = a.spec()?;
    let kw = a.keywords(&["probeRadius", "gridSpacing", "resolution", "transparency"])?;
    let mut p = SurfaceParams::default();
    p.probe = kw.parse("probeRadius")?.unwrap_or(p.probe);
    p.spacing = kw.parse("gridSpacing")?.unwrap_or(p.spacing);
    p.resolution = kw.parse("resolution")?;
    let transparency: Option<f32> = kw.parse("transparency")?;
    if p.spacing < 0.1 || p.probe < 0.0 {
        return Err(CmdError::Usage(
            "gridSpacing must be ≥ 0.1, probeRadius ≥ 0".into(),
        ));
    }
    if transparency.is_some_and(|t| !(0.0..=1.0).contains(&t)) {
        return Err(CmdError::Usage("transparency is 0 to 1".into()));
    }
    let sel = resolve(s, spec.as_ref());
    let ids = require_models(&sel)?;

    // Chains with specified atoms; enclose their polymer atoms (ChimeraX
    // leaves out solvent, ligands and ions).
    let mut wanted: Vec<(ModelId, Vec<String>)> = Vec::new();
    for &id in &ids {
        let Some(m) = s.scene.get(id) else { continue };
        let st = &m.structure;
        let Some(mask) = sel.mask(id).filter(|mask| !mask.is_empty()) else {
            continue;
        };
        let chains: BTreeSet<String> = (0..st.atoms.len())
            .filter(|&a| mask[a])
            .map(|a| {
                let r = st.atoms.residue[a] as usize;
                st.chains.id[st.residues.chain[r] as usize]
                    .as_str()
                    .to_string()
            })
            .collect();
        wanted.push((id, chains.into_iter().collect()));
    }
    compute(s, &wanted, &p, transparency)
}

/// Surface the given chains of each model (all in parallel) and attach the
/// merged mesh per model. Used by `surface` and by sessions.
pub(crate) fn compute(
    s: &mut Session,
    wanted: &[(ModelId, Vec<String>)],
    p: &SurfaceParams,
    transparency: Option<f32>,
) -> Result<(), CmdError> {
    let p = *p;
    let ids: Vec<ModelId> = wanted.iter().map(|(id, _)| *id).collect();
    let mut jobs = Vec::new();
    for (id, chains) in wanted {
        let id = *id;
        let Some(m) = s.scene.get(id) else { continue };
        let st = &m.structure;
        for chain in chains.iter().cloned() {
            let mut job = ChainJob {
                model: id,
                chain: chain.clone(),
                points: Vec::new(),
                radii: Vec::new(),
                weights: Vec::new(),
                residues: Vec::new(),
            };
            for r in 0..st.residues.len() {
                let kind = st.residues.kind[r];
                if !matches!(kind, ResidueKind::Protein | ResidueKind::Nucleic) {
                    continue;
                }
                if st.chains.id[st.residues.chain[r] as usize].as_str() != chain {
                    continue;
                }
                for at in st.residues.atoms(r) {
                    let el = st.atoms.element[at];
                    job.points.push(st.atoms.coord[at]);
                    job.radii.push(el.data().vdw_radius);
                    job.weights.push(el.0 as f32);
                    job.residues.push(r as u32);
                }
            }
            if !job.points.is_empty() {
                jobs.push(job);
            }
        }
    }
    if jobs.is_empty() {
        return Err(CmdError::Failed("no polymer atoms to surface".into()));
    }
    // All chains in parallel (each surface is parallel inside too).
    let meshes: Vec<(SurfaceMesh, Vec<u32>)> = jobs
        .par_iter()
        .map(|j| {
            let mesh = chain_surface(&j.points, &j.radii, &j.weights, &p);
            let res = vertex_residues(&mesh, &j.points, &j.residues);
            (mesh, res)
        })
        .collect();
    // Merge per model.
    let mut done: Vec<ModelId> = Vec::new();
    for id in ids {
        let parts: Vec<(&ChainJob, &(SurfaceMesh, Vec<u32>))> = jobs
            .iter()
            .zip(&meshes)
            .filter(|(j, _)| j.model == id)
            .collect();
        if parts.is_empty() {
            continue;
        }
        let mut mesh = SurfaceMesh::default();
        let mut residues = Vec::new();
        let mut chains = Vec::new();
        for (job, (m, r)) in parts {
            let base = mesh.positions.len() as u32;
            mesh.positions.extend_from_slice(&m.positions);
            mesh.normals.extend_from_slice(&m.normals);
            mesh.triangles.extend(m.triangles.iter().map(|i| i + base));
            mesh.lines.extend(m.lines.iter().map(|i| i + base));
            residues.extend_from_slice(r);
            chains.push(job.chain.clone());
        }
        let old_t = s
            .scene
            .get(id)
            .and_then(|m| m.surface.as_ref())
            .map_or(0.0, |x| x.transparency);
        let model = s.scene.get_mut(id).expect("model");
        model.surface = Some(MolSurface {
            mesh: Arc::new(mesh),
            vertex_residue: Arc::new(residues),
            transparency: transparency.unwrap_or(old_t),
            shown: true,
            params: p,
            chains,
            vertex_colors: None,
            residue_colors: None,
        });
        done.push(id);
    }
    if done.is_empty() {
        return Err(CmdError::Failed("no polymer atoms to surface".into()));
    }
    Ok(())
}

/// `surface hide [spec]`, `~surface [spec]`.
pub fn show_surfaces(s: &mut Session, a: &mut Args, show: bool) -> Result<(), CmdError> {
    let sel = resolve(s, a.spec()?.as_ref());
    a.finish()?;
    for id in sel.models() {
        if s.scene.get(id).is_some_and(|m| m.surface.is_some()) {
            let m = s.scene.get_mut(id).expect("model");
            if let Some(x) = m.surface.as_mut() {
                x.shown = show;
            }
        }
    }
    Ok(())
}

pub fn hide_surface(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    show_surfaces(s, a, false)
}

/// `transparency [spec] percent` (ChimeraX): of molecular and map surfaces.
pub fn transparency(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let spec = a.spec()?;
    let percent: f32 = a
        .take()
        .ok_or_else(|| CmdError::Usage("no transparency percent given".into()))?
        .parse()
        .map_err(|_| CmdError::Usage("transparency must be a percentage".into()))?;
    let kw = a.keywords(&["target"])?;
    if let Some(t) = kw.str("target") {
        if !t.contains('s') {
            return Err(CmdError::Usage(
                "only surfaces (target s) can be transparent".into(),
            ));
        }
    }
    if !(0.0..=100.0).contains(&percent) {
        return Err(CmdError::Usage("transparency is 0 to 100 percent".into()));
    }
    let t = percent / 100.0;
    let sel = resolve(s, spec.as_ref());
    for id in require_models(&sel)? {
        let Some(m) = s.scene.get(id) else { continue };
        if m.surface.is_none() && m.volume.is_none() {
            continue;
        }
        let m = s.scene.get_mut(id).expect("model");
        if let Some(x) = m.surface.as_mut() {
            x.transparency = t;
        }
        if let Some(v) = m.volume.as_mut() {
            v.display.color[3] = ((1.0 - t) * 255.0).round() as u8;
        }
    }
    Ok(())
}

/// `coulombic [spec] [offset 1.4] [distDep true] [dielectric 4]
/// [palette red-white-blue] [range -10,10]` (ChimeraX): color molecular
/// surfaces by the Coulombic potential just outside them (surfaces are
/// made first where missing).
pub fn coulombic(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    use flexview_core::coulombic::{charges, potential};
    let spec = a.spec()?;
    let kw = a.keywords(&["offset", "distDep", "dielectric", "palette", "range"])?;
    let offset: f32 = kw.parse("offset")?.unwrap_or(1.4);
    let dist_dep = kw
        .str("distDep")
        .map(crate::args::parse_bool)
        .transpose()?
        .unwrap_or(true);
    let dielectric: f32 = kw.parse("dielectric")?.unwrap_or(4.0);
    let palette_name = kw.str("palette").unwrap_or("red-white-blue");
    let palette = flexview_core::Palette::builtin(palette_name)
        .ok_or_else(|| CmdError::Usage(format!("unknown palette \"{palette_name}\"")))?;
    let range = match kw.str("range") {
        None => (-10.0, 10.0),
        Some(r) => {
            let v: Vec<f32> = r.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            match v.as_slice() {
                [lo, hi] if lo < hi => (*lo, *hi),
                _ => return Err(CmdError::Usage("range is low,high".into())),
            }
        }
    };
    let stops = palette.stops(range);
    let sel = resolve(s, spec.as_ref());
    let ids: Vec<ModelId> = sel
        .models()
        .into_iter()
        .filter(|id| {
            s.scene
                .get(*id)
                .is_some_and(|m| !m.structure.atoms.is_empty())
        })
        .collect();
    if ids.is_empty() {
        return Err(CmdError::Failed("no atoms specified".into()));
    }
    // Surfaces where missing (default SES of the specified chains).
    let missing: Vec<ModelId> = ids
        .iter()
        .copied()
        .filter(|id| s.scene.get(*id).is_some_and(|m| m.surface.is_none()))
        .collect();
    if !missing.is_empty() {
        let text = missing
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        crate::run(s, &format!("surface {text}"))?;
    }
    let mut lines = Vec::new();
    for id in ids {
        let Some(m) = s.scene.get(id) else { continue };
        let Some(surf) = &m.surface else { continue };
        let st = &m.structure;
        let q: Vec<(Vec3, f32)> = charges(st)
            .into_iter()
            .map(|(a, q)| (st.atoms.coord[a as usize], q))
            .collect();
        let mesh = &surf.mesh;
        let points: Vec<Vec3> = mesh
            .positions
            .iter()
            .zip(&mesh.normals)
            .map(|(p, n)| Vec3::from(*p) + Vec3::from(*n) * offset)
            .collect();
        let values = potential(&points, &q, dist_dep, dielectric);
        let colors: Vec<Rgba> = values
            .iter()
            .map(|&v| flexview_core::Palette::map(&stops, v))
            .collect();
        // Mean color per residue, for SVG export.
        let mut sums: std::collections::HashMap<u32, ([u32; 3], u32)> = Default::default();
        for (c, &r) in colors.iter().zip(surf.vertex_residue.iter()) {
            let e = sums.entry(r).or_default();
            for (sum, &v) in e.0.iter_mut().zip(c) {
                *sum += v as u32;
            }
            e.1 += 1;
        }
        let means = sums
            .into_iter()
            .map(|(r, (sum, n))| {
                (
                    r,
                    [
                        (sum[0] / n) as u8,
                        (sum[1] / n) as u8,
                        (sum[2] / n) as u8,
                        255,
                    ],
                )
            })
            .collect();
        let (lo, hi) = values
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &v| {
                (a.min(v), b.max(v))
            });
        let mean = values.iter().sum::<f32>() / values.len().max(1) as f32;
        lines.push(format!(
            "Coulombic values for {id} surface: minimum {lo:.2}, mean {mean:.2}, maximum {hi:.2}"
        ));
        let m = s.scene.get_mut(id).expect("model");
        let surf = m.surface.as_mut().expect("surface");
        surf.vertex_colors = Some(std::sync::Arc::new(colors));
        surf.residue_colors = Some(std::sync::Arc::new(means));
    }
    s.log.info(lines.join("\n"));
    Ok(())
}
