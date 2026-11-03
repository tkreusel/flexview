//! dssp

use flexview_core::ModelId;
use flexview_core::dssp::{self, DsspParams};
use rayon::prelude::*;

use super::{plural, require_models, resolve};
use crate::args::{Args, parse_bool};
use crate::{CmdError, Session};

/// `dssp [spec] [energyCutoff e] [minHelixLen n] [minStrandLen n] [report t/f]`:
/// recompute secondary structure (also replacing what the file had), in
/// parallel over models.
pub fn dssp(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let spec = a.spec()?;
    let kw = a.keywords(&["energyCutoff", "minHelixLen", "minStrandLen", "report"])?;
    let d = DsspParams::default();
    let params = DsspParams {
        energy_cutoff: kw.parse("energyCutoff")?.unwrap_or(d.energy_cutoff),
        min_helix_len: kw.parse("minHelixLen")?.unwrap_or(d.min_helix_len),
        min_strand_len: kw.parse("minStrandLen")?.unwrap_or(d.min_strand_len),
    };
    let report = kw
        .str("report")
        .map(parse_bool)
        .transpose()?
        .unwrap_or(false);
    let ids: Vec<ModelId> = match spec {
        None => s.scene.ids(),
        Some(spec) => require_models(&resolve(s, Some(&spec)))?,
    };
    let results: Vec<(ModelId, dssp::DsspResult)> = ids
        .par_iter()
        .filter_map(|&id| {
            let m = s.scene.get(id)?;
            Some((id, dssp::compute(&m.structure, &params)))
        })
        .collect();
    for (id, r) in results {
        if let Some(m) = s.scene.get_mut(id) {
            let st = &mut m.structure;
            st.residues.ss.clone_from(&r.ss);
            st.residues.ss_id.clone_from(&r.ss_id);
            st.ss_from_file = false;
        }
        if report {
            s.log.info(format!(
                "{id}: {}, {}",
                plural(r.helices, "helix").replace("helixs", "helices"),
                plural(r.strands, "strand")
            ));
        }
    }
    Ok(())
}
