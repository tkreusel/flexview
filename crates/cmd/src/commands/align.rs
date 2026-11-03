//! align

use flexview_align::superpose::{superpose, superpose_pruned};
use flexview_core::ModelId;
use flexview_core::glam::Vec3;

use super::{id_list, require_models, resolve};
use crate::args::Args;
use crate::{CmdError, Session};

/// `align matchAtoms toAtoms refAtoms [cutoffDistance d]` (ChimeraX): pair
/// the atoms of the two specs in order (model, then atom order) and move
/// the models of the first spec as one rigid body onto the second.
pub fn align(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let match_spec = a
        .spec()?
        .ok_or_else(|| CmdError::Usage("no atoms to move".into()))?;
    if !a.eat("toAtoms") && !a.eat("to") {
        return Err(CmdError::Usage(
            "expected \"toAtoms\" and reference atoms".into(),
        ));
    }
    let ref_spec = a
        .spec()?
        .ok_or_else(|| CmdError::Usage("no reference atoms".into()))?;
    let kw = a.keywords(&["cutoffDistance"])?;
    let cutoff: Option<f32> = match kw.str("cutoffDistance") {
        None => None,
        Some(c) if c.eq_ignore_ascii_case("none") => None,
        Some(c) => Some(
            c.parse()
                .map_err(|_| CmdError::Usage(format!("bad cutoffDistance \"{c}\"")))?,
        ),
    };

    let coords = |s: &Session, spec| -> Result<(Vec<Vec3>, Vec<ModelId>), CmdError> {
        let sel = resolve(s, Some(spec));
        let ids = require_models(&sel)?;
        let mut pts = Vec::new();
        for (id, mask) in sel.iter() {
            let m = s.scene.get(id).expect("resolved model exists");
            pts.extend(
                (0..mask.len())
                    .filter(|&i| mask[i])
                    .map(|i| m.scene_coord(i)),
            );
        }
        Ok((pts, ids))
    };
    let (mobile, moving_ids) = coords(s, &match_spec)?;
    let (fixed, _) = coords(s, &ref_spec)?;
    if mobile.len() != fixed.len() {
        return Err(CmdError::Failed(format!(
            "must align equal numbers of atoms, got {} and {}",
            mobile.len(),
            fixed.len()
        )));
    }
    if mobile.len() < 3 {
        return Err(CmdError::Failed("need at least 3 atom pairs".into()));
    }

    let (transform, message, rmsd) = match cutoff {
        Some(cut) => {
            let p = superpose_pruned(&mobile, &fixed, cut).ok_or_else(|| {
                CmdError::Failed(format!(
                    "pruning distances > {cut} Å left fewer than 3 pairs"
                ))
            })?;
            let msg = format!(
                "RMSD between {} pruned atom pairs is {:.3} angstroms; (across all {} pairs: {:.3})",
                p.kept.len(),
                p.rmsd,
                mobile.len(),
                p.full_rmsd
            );
            (p.transform, msg, p.rmsd)
        }
        None => {
            let (t, rmsd) = superpose(&mobile, &fixed)
                .ok_or_else(|| CmdError::Failed("superposition failed".into()))?;
            let msg = format!(
                "RMSD between {} atom pairs is {rmsd:.3} angstroms",
                mobile.len()
            );
            (t, msg, rmsd)
        }
    };
    // The reference for metrics: the first model of the reference atoms.
    let reference = require_models(&resolve(s, Some(&ref_spec)))?[0];
    for id in &moving_ids {
        let pos = s.scene.get(*id).map(|m| m.position).unwrap_or_default();
        s.scene.set_position(*id, transform * pos);
        s.scene.set_rmsd(*id, reference, rmsd);
    }
    s.log.info(message);
    if moving_ids.len() > 1 {
        s.log.info(format!("Moved {}", id_list(&moving_ids)));
    }
    Ok(())
}
