//! matchmaker

use flexview_align::{MatchParams, chain_sequences, matchmaker as mm};
use rayon::prelude::*;

use super::{plural, require_models, resolve};
use crate::args::Args;
use crate::{CmdError, Session};

pub fn matchmaker(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let mobile_spec = a
        .spec()?
        .ok_or_else(|| CmdError::Usage("no models to move".into()))?;
    if !a.eat("to") {
        return Err(CmdError::Usage("expected \"to\" and a reference".into()));
    }
    let ref_spec = a
        .spec()?
        .ok_or_else(|| CmdError::Usage("no reference given".into()))?;
    let kw = a.keywords(&[
        "cutoffDistance",
        "gapOpen",
        "gapExtend",
        "ssFraction",
        "gapOpenHelix",
        "gapOpenStrand",
        "gapOpenOther",
    ])?;

    let mut params = MatchParams::default();
    if let Some(c) = kw.str("cutoffDistance") {
        params.cutoff = if c.eq_ignore_ascii_case("none") {
            None
        } else {
            Some(
                c.parse()
                    .map_err(|_| CmdError::Usage(format!("bad cutoffDistance \"{c}\"")))?,
            )
        };
    }
    if let Some(v) = kw.parse("gapOpen")? {
        params.gaps.open = v;
    }
    if let Some(v) = kw.parse("gapExtend")? {
        params.gaps.extend = v;
    }
    // ChimeraX: `ssFraction 0.3` (default) or `ssFraction false`.
    if let Some(f) = kw.str("ssFraction") {
        params.ss = match crate::args::parse_bool(f) {
            Ok(false) => None,
            Ok(true) => params.ss,
            Err(_) => {
                let v: f32 = f
                    .parse()
                    .map_err(|_| CmdError::Usage(format!("bad ssFraction \"{f}\"")))?;
                if !(0.0..=1.0).contains(&v) {
                    return Err(CmdError::Usage("ssFraction must be between 0 and 1".into()));
                }
                params
                    .ss
                    .map(|ss| flexview_align::SsScoring { fraction: v, ..ss })
            }
        };
    }
    if let Some(ss) = params.ss.as_mut() {
        if let Some(v) = kw.parse("gapOpenHelix")? {
            ss.helix_open = v;
        }
        if let Some(v) = kw.parse("gapOpenStrand")? {
            ss.strand_open = v;
        }
        if let Some(v) = kw.parse("gapOpenOther")? {
            ss.other_open = v;
        }
    }

    let ref_sel = resolve(s, Some(&ref_spec));
    let ref_ids = require_models(&ref_sel)?;
    let [ref_id] = ref_ids[..] else {
        return Err(CmdError::Failed(format!(
            "reference must be a single model, got {}",
            plural(ref_ids.len(), "model")
        )));
    };
    let mob_sel = resolve(s, Some(&mobile_spec));
    let mob_ids: Vec<_> = require_models(&mob_sel)?
        .into_iter()
        .filter(|&i| i != ref_id)
        .collect();
    if mob_ids.is_empty() {
        return Err(CmdError::Failed(
            "no models to move other than the reference".into(),
        ));
    }

    let scene = &s.scene;
    let reference = scene.get(ref_id).expect("resolved model exists");
    let ref_chains = chain_sequences(reference, ref_sel.mask(ref_id));
    let results: Vec<_> = mob_ids
        .par_iter()
        .map(|&id| {
            let m = scene.get(id).expect("resolved model exists");
            (
                id,
                mm(&ref_chains, &chain_sequences(m, mob_sel.mask(id)), &params),
            )
        })
        .collect();

    let ref_name = reference.structure.name.clone();
    let mut rmsds = Vec::new();
    let mut failed = 0;
    for (id, result) in results {
        let name = s
            .scene
            .get(id)
            .map(|m| m.structure.name.clone())
            .unwrap_or_default();
        match result {
            Ok(r) => {
                let pos = s.scene.get(id).map(|m| m.position).unwrap_or_default();
                s.scene.set_position(id, r.transform * pos);
                s.scene.set_rmsd(id, ref_id, r.rmsd);
                s.log.info(format!(
                    "Matchmaker {ref_name}, chain {} ({ref_id}) with {name}, chain {} ({id}), \
                     sequence alignment score = {:.1}",
                    r.reference_chain, r.mobile_chain, r.score
                ));
                s.log.info(format!(
                    "RMSD between {} pruned atom pairs is {:.3} angstroms; (across all {} pairs: {:.3})",
                    r.pruned_pairs, r.rmsd, r.pairs, r.full_rmsd
                ));
                rmsds.push(r.rmsd);
            }
            Err(e) => {
                failed += 1;
                s.log.warn(format!("Matchmaker {name} ({id}): {e}"));
            }
        }
    }
    if mob_ids.len() > 2 && !rmsds.is_empty() {
        let mean = rmsds.iter().sum::<f32>() / rmsds.len() as f32;
        let max = rmsds.iter().copied().fold(0.0f32, f32::max);
        s.log.info(format!(
            "Superposed {} on {ref_id}: mean pruned RMSD {mean:.3}, max {max:.3}",
            plural(rmsds.len(), "model")
        ));
    }
    if rmsds.is_empty() {
        return Err(CmdError::Failed(format!(
            "matchmaker failed for all {failed} models"
        )));
    }
    Ok(())
}
