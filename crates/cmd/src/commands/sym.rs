//! sym (biological assemblies, point-group copies) and unitcell.

use flexview_core::atomspec;
use flexview_core::glam::{Affine3A, Vec3};
use flexview_core::symmetry::point_group;
use flexview_core::{ModelId, ModelSource, Structure};

use super::{id_list, require_models, resolve};
use crate::args::Args;
use crate::{CmdError, Session};

/// Structures (models with atoms) in the spec.
fn structures(s: &Session, a: &mut Args) -> Result<Vec<ModelId>, CmdError> {
    let sel = resolve(s, a.spec()?.as_ref());
    let ids: Vec<ModelId> = require_models(&sel)?
        .into_iter()
        .filter(|id| {
            s.scene
                .get(*id)
                .is_some_and(|m| !m.structure.atoms.is_empty())
        })
        .collect();
    if ids.is_empty() {
        return Err(CmdError::Failed("no structures specified".into()));
    }
    Ok(ids)
}

/// One copy to add: structure (subset), operator in the original's own
/// coordinates, chains kept (for sessions).
struct Copy {
    structure: Structure,
    op: Affine3A,
    chains: Option<Vec<String>>,
}

/// Add copies of model `id` as new models (submodels of one new number
/// when more than one), placed by the original's position times each
/// operator, with the original's display. The original is hidden.
fn add_copies(s: &mut Session, id: ModelId, copies: Vec<Copy>) -> Vec<ModelId> {
    let m = s.scene.get(id).expect("model");
    let (position, source) = (m.position, m.source.clone());
    let displays: Vec<_> = copies.iter().map(|c| c.structure.display.clone()).collect();
    let extra: Vec<(Affine3A, Option<Vec<String>>)> =
        copies.iter().map(|c| (c.op, c.chains.clone())).collect();
    let ids = s
        .scene
        .add_models(copies.into_iter().map(|c| c.structure).collect());
    for ((new, display), (op, chains)) in ids.iter().zip(displays).zip(extra) {
        let m = s.scene.get_mut(*new).expect("just added");
        m.structure.display = display;
        m.position = position * op;
        m.source = source.as_ref().map(|src| ModelSource {
            chains,
            ..src.clone()
        });
    }
    if let Some(m) = s.scene.get_mut(id) {
        m.shown = false;
    }
    ids
}

/// Author chain IDs of the atoms in `mask`, sorted.
fn author_chains(st: &Structure, mask: &[bool]) -> String {
    let mut ids: Vec<&str> = (0..st.chains.len())
        .filter(|&c| {
            st.chains
                .residues(c)
                .any(|r| st.residues.atoms(r).any(|a| mask[a]))
        })
        .map(|c| st.chains.id[c].as_str())
        .collect();
    ids.sort();
    ids.dedup();
    ids.join(",")
}

/// `sym [spec]` lists assemblies; `sym [spec] assembly id` makes copies of
/// an assembly; `sym [spec] C<n>|D<n> [center x,y,z|spec] [axis x,y,z]`
/// makes point-group copies (ChimeraX).
pub fn sym(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let ids = structures(s, a)?;
    let group = match a.peek() {
        Some(t)
            if t.len() >= 2
                && matches!(t.as_bytes()[0], b'C' | b'c' | b'D' | b'd')
                && t[1..].bytes().all(|b| b.is_ascii_digit()) =>
        {
            a.take()
        }
        _ => None,
    };
    let kw = a.keywords(&["assembly", "center", "axis"])?;
    if let Some(group) = group {
        if kw.str("assembly").is_some() {
            return Err(CmdError::Usage(
                "cannot specify explicit symmetry and the assembly option".into(),
            ));
        }
        return point_group_copies(s, &ids, &group, kw.str("center"), kw.str("axis"));
    }
    if kw.str("center").is_some() || kw.str("axis").is_some() {
        return Err(CmdError::Usage(
            "center and axis need a symmetry like C3".into(),
        ));
    }
    let Some(assembly) = kw.str("assembly") else {
        // List the assemblies.
        let mut lines = Vec::new();
        for id in &ids {
            let st = &s.scene.get(*id).expect("model").structure;
            if st.assemblies.is_empty() {
                lines.push(format!("No assemblies for {} {id}", st.name));
                continue;
            }
            lines.push(format!("{} {id} assemblies:", st.name));
            for asm in &st.assemblies {
                let parts: Vec<String> = asm
                    .parts
                    .iter()
                    .map(|p| {
                        let chains = author_chains(st, &st.chain_mask(&p.chains));
                        let n = p.operators.len();
                        format!(
                            "{n} {} of {} {chains}",
                            if n == 1 { "copy" } else { "copies" },
                            if chains.contains(',') {
                                "chains"
                            } else {
                                "chain"
                            },
                        )
                    })
                    .collect();
                lines.push(format!(
                    "  {}  {}  {}",
                    asm.id,
                    asm.details,
                    parts.join(", ")
                ));
            }
        }
        s.log.info(lines.join("\n"));
        return Ok(());
    };
    for id in ids {
        let st = &s.scene.get(id).expect("model").structure;
        let Some(asm) = st.assemblies.iter().find(|x| x.id == assembly) else {
            let have: Vec<&str> = st.assemblies.iter().map(|x| x.id.as_str()).collect();
            return Err(CmdError::Failed(if have.is_empty() {
                format!("{} has no assemblies", st.name)
            } else {
                format!(
                    "Assembly \"{assembly}\" not found, have {}",
                    have.join(", ")
                )
            }));
        };
        let base = format!("{} assembly {}", st.name, asm.id);
        let mut copies = Vec::new();
        for part in &asm.parts {
            let mask = st.chain_mask(&part.chains);
            if !mask.contains(&true) {
                s.log.warn(format!(
                    "Assembly chain ids {} are not present in structure {}",
                    part.chains.join(","),
                    st.name
                ));
                continue;
            }
            let sub = st.subset(&mask);
            for op in &part.operators {
                copies.push(Copy {
                    structure: sub.clone(),
                    op: *op,
                    chains: Some(part.chains.clone()),
                });
            }
        }
        let n = copies.len();
        name_copies(&mut copies, &base);
        let new = add_copies(s, id, copies);
        s.log.info(format!(
            "Made {n} {} for {base} as {}",
            if n == 1 { "copy" } else { "copies" },
            id_list(&new)
        ));
    }
    Ok(())
}

fn name_copies(copies: &mut [Copy], base: &str) {
    let n = copies.len();
    for (k, c) in copies.iter_mut().enumerate() {
        c.structure.name = if n == 1 {
            base.to_string()
        } else {
            format!("{base} copy {}", k + 1)
        };
    }
}

fn parse_vec3(text: &str) -> Option<Vec3> {
    let v: Vec<f32> = text
        .split(',')
        .map(|x| x.trim().parse().ok())
        .collect::<Option<_>>()?;
    match v.as_slice() {
        [x, y, z] => Some(Vec3::new(*x, *y, *z)),
        _ => None,
    }
}

fn point_group_copies(
    s: &mut Session,
    ids: &[ModelId],
    group: &str,
    center: Option<&str>,
    axis: Option<&str>,
) -> Result<(), CmdError> {
    let axis = match axis {
        None => Vec3::Z,
        Some(t) => parse_vec3(t)
            .filter(|v| v.length() > 0.0)
            .ok_or_else(|| CmdError::Usage(format!("axis \"{t}\" is not x,y,z")))?,
    };
    // A spec center is the atoms' center in scene coordinates.
    let scene_center = match center {
        Some(t) if parse_vec3(t).is_none() => {
            let spec = atomspec::parse(t).map_err(|e| CmdError::Usage(e.to_string()))?;
            let sel = spec.resolve(&s.scene);
            let mut sum = Vec3::ZERO;
            let mut n = 0usize;
            for (id, mask) in sel.iter() {
                let Some(m) = s.scene.get(id) else { continue };
                for (a, _) in mask.iter().enumerate().filter(|(_, on)| **on) {
                    sum += m.position.transform_point3(m.structure.atoms.coord[a]);
                    n += 1;
                }
            }
            if n == 0 {
                return Err(CmdError::Failed(format!(
                    "center \"{t}\" specifies no atoms"
                )));
            }
            Some(sum / n as f32)
        }
        _ => None,
    };
    let local_center = center.and_then(parse_vec3).unwrap_or(Vec3::ZERO);
    for &id in ids {
        let m = s.scene.get(id).expect("model");
        // x,y,z values are in the structure's own coordinates (ChimeraX).
        let center = match scene_center {
            Some(c) => m.position.inverse().transform_point3(c),
            None => local_center,
        };
        let ops = point_group(group, center, axis).ok_or_else(|| {
            CmdError::Usage(format!("unknown symmetry \"{group}\" (use C<n> or D<n>)"))
        })?;
        let group = group.to_ascii_uppercase();
        let base = format!("{} {group}", m.structure.name);
        let mut copies: Vec<Copy> = ops
            .into_iter()
            .map(|op| Copy {
                structure: m.structure.clone(),
                op,
                chains: None,
            })
            .collect();
        let n = copies.len();
        name_copies(&mut copies, &base);
        let new = add_copies(s, id, copies);
        let name = &s.scene.get(id).expect("model").structure.name;
        s.log.info(format!(
            "Made {n} copies for {name} symmetry {group} as {}",
            id_list(&new)
        ));
    }
    Ok(())
}

/// `unitcell [spec] [cells nx,ny,nz]` (ChimeraX): copies filling the
/// crystal unit cell, each placed so its center lies in the cell of the
/// original.
pub fn unitcell(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let ids = structures(s, a)?;
    let kw = a.keywords(&["cells"])?;
    let cells = match kw.str("cells") {
        None => [1, 1, 1],
        Some(t) => {
            let v: Option<Vec<u32>> = t.split(',').map(|x| x.trim().parse().ok()).collect();
            match v.as_deref() {
                Some(&[x, y, z]) if x * y * z > 0 && x * y * z <= 64 => [x, y, z],
                _ => {
                    return Err(CmdError::Usage(format!(
                        "cells \"{t}\": three positive numbers, at most 64 cells"
                    )));
                }
            }
        }
    };
    for id in ids {
        let st = &s.scene.get(id).expect("model").structure;
        let Some(crystal) = &st.crystal else {
            return Err(CmdError::Failed(format!(
                "No crystal symmetry for {}",
                st.name
            )));
        };
        let center = st.atoms.coord.iter().sum::<Vec3>() / st.atoms.len() as f32;
        let ops = crystal
            .unit_cell(center, cells)
            .map_err(|e| CmdError::Failed(format!("{}: {e}", st.name)))?;
        let space_group = crystal.space_group.clone();
        let base = format!("{} unit cell", st.name);
        let mut copies: Vec<Copy> = ops
            .into_iter()
            .map(|op| Copy {
                structure: st.clone(),
                op,
                chains: None,
            })
            .collect();
        let n = copies.len();
        name_copies(&mut copies, &base);
        let new = add_copies(s, id, copies);
        s.log.info(format!(
            "Made {n} copies for {base} ({}) as {}",
            space_group,
            id_list(&new)
        ));
    }
    Ok(())
}
