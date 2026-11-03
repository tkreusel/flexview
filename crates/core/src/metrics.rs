//! Per-model numbers for reviewing many designs: length, mean pLDDT
//! (B-factor of the principal atoms, which is pLDDT in AlphaFold, ColabFold
//! and ESMFold models) and RMSD from the last superposition.

use crate::scene::{Model, ModelId};
use crate::structure::NONE;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelMetrics {
    /// Polymer residues.
    pub residues: usize,
    /// Mean B-factor of the polymer residues' principal atoms (CA).
    pub plddt: Option<f32>,
    /// Pruned RMSD to the reference of the last matchmaker/align.
    pub rmsd: Option<(ModelId, f32)>,
}

pub fn metrics(m: &Model) -> ModelMetrics {
    let st = &m.structure;
    let mut residues = 0;
    let mut sum = 0.0f64;
    for r in 0..st.residues.len() {
        if !st.residues.kind[r].is_polymer() {
            continue;
        }
        residues += 1;
        let p = st.residues.principal[r];
        if p != NONE {
            sum += st.atoms.bfactor[p as usize] as f64;
        }
    }
    ModelMetrics {
        residues,
        plddt: (residues > 0).then(|| (sum / residues as f64) as f32),
        rmsd: m.rmsd,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Scene;
    use crate::structure::Structure;

    #[test]
    fn empty_model_has_no_plddt() {
        let mut scene = Scene::new();
        let id = scene.add(Structure::default());
        let m = metrics(scene.get(id).unwrap());
        assert_eq!((m.residues, m.plddt, m.rmsd), (0, None, None));
        scene.set_rmsd(id, ModelId::new(9), 1.5);
        assert_eq!(
            metrics(scene.get(id).unwrap()).rmsd,
            Some((ModelId::new(9), 1.5))
        );
    }
}
