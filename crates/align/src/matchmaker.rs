//! Sequence-guided structure superposition, after ChimeraX `matchmaker`.
//!
//! 1. Each polymer chain becomes a sequence of principal atoms (CA / C4').
//! 2. Chain pairing "best-best": every reference chain is aligned to every
//!    mobile chain of the same polymer type; the highest-scoring pair wins.
//! 3. Aligned residue pairs are superposed with iterative pruning (2 Å).
//!
//! Everything works in scene coordinates; the returned transform is applied
//! on top of the mobile model's current position.

use flexview_core::glam::{Affine3A, Vec3};
use flexview_core::structure::NONE;
use flexview_core::{Model, ResidueKind};
use thiserror::Error;

use flexview_core::SecStruct;

use crate::seqalign::{
    Blosum62, GapPenalties, NucleicScoring, SS_HELIX, SS_OTHER, SS_STRAND, Scoring, SsScoring,
    needleman_wunsch_ss,
};
use crate::superpose::{superpose, superpose_pruned};

#[derive(Clone, Debug)]
pub struct ChainSeq {
    pub chain_id: String,
    pub kind: ResidueKind,
    pub residues: Vec<usize>,
    pub seq: Vec<u8>,
    /// Secondary structure per residue (`SS_HELIX` / `SS_STRAND` / `SS_OTHER`).
    pub ss: Vec<u8>,
    /// Scene coordinates of each residue's principal atom.
    pub coords: Vec<Vec3>,
}

/// Polymer chains of a model, restricted to residues whose principal atom is
/// in `mask` (all residues if `None`). Chains with fewer than 3 residues are
/// skipped.
pub fn chain_sequences(model: &Model, mask: Option<&[bool]>) -> Vec<ChainSeq> {
    let s = &model.structure;
    let mut out = Vec::new();
    for c in 0..s.chains.len() {
        let mut cs = ChainSeq {
            chain_id: s.chains.id[c].to_string(),
            kind: ResidueKind::Other,
            residues: Vec::new(),
            seq: Vec::new(),
            ss: Vec::new(),
            coords: Vec::new(),
        };
        for r in s.chains.residues(c) {
            let p = s.residues.principal[r];
            if p == NONE || mask.is_some_and(|m| !m[p as usize]) {
                continue;
            }
            cs.kind = s.residues.kind[r];
            cs.residues.push(r);
            cs.seq.push(s.residues.letter(r));
            cs.ss.push(match s.residues.ss[r] {
                SecStruct::Helix => SS_HELIX,
                SecStruct::Strand => SS_STRAND,
                SecStruct::Coil => SS_OTHER,
            });
            cs.coords.push(model.scene_coord(p as usize));
        }
        if cs.residues.len() >= 3 {
            out.push(cs);
        }
    }
    out
}

#[derive(Clone, Copy, Debug)]
pub struct MatchParams {
    pub gaps: GapPenalties,
    /// Secondary-structure mixing for proteins (ChimeraX default on);
    /// `None` aligns by sequence only with `gaps.open`.
    pub ss: Option<SsScoring>,
    /// Iterative pruning cutoff in Å; `None` superposes all pairs once.
    pub cutoff: Option<f32>,
}

impl Default for MatchParams {
    fn default() -> Self {
        MatchParams {
            gaps: GapPenalties::default(),
            ss: Some(SsScoring::default()),
            cutoff: Some(2.0),
        }
    }
}

#[derive(Clone, Debug)]
pub struct MatchResult {
    pub reference_chain: String,
    pub mobile_chain: String,
    pub score: f32,
    /// Maps mobile scene coordinates onto the reference.
    pub transform: Affine3A,
    pub pairs: usize,
    pub pruned_pairs: usize,
    /// RMSD over the pairs kept after pruning.
    pub rmsd: f32,
    /// RMSD over all aligned pairs.
    pub full_rmsd: f32,
}

#[derive(Debug, Error, PartialEq)]
pub enum MatchError {
    #[error("no polymer chains with at least 3 residues in {0}")]
    NoChains(&'static str),
    #[error("reference and mobile have no chains of the same polymer type")]
    NoCompatibleChains,
    #[error("sequence alignment paired fewer than 3 residues")]
    TooFewPairs,
    #[error("pruning distances > {0} Å left fewer than 3 pairs")]
    PruningFailed(f32),
}

pub fn matchmaker(
    reference: &[ChainSeq],
    mobile: &[ChainSeq],
    params: &MatchParams,
) -> Result<MatchResult, MatchError> {
    if reference.is_empty() {
        return Err(MatchError::NoChains("reference"));
    }
    if mobile.is_empty() {
        return Err(MatchError::NoChains("mobile"));
    }
    let protein = Blosum62::default();
    let mut best = None;
    for r in reference {
        for m in mobile.iter().filter(|m| m.kind == r.kind) {
            let scoring: &dyn Scoring = if r.kind == ResidueKind::Nucleic {
                &NucleicScoring
            } else {
                &protein
            };
            let ss = params
                .ss
                .as_ref()
                .filter(|_| r.kind == ResidueKind::Protein)
                .map(|p| (&r.ss[..], &m.ss[..], p));
            let al = needleman_wunsch_ss(&r.seq, &m.seq, ss, scoring, params.gaps);
            if best
                .as_ref()
                .is_none_or(|(_, _, b): &(_, _, crate::seqalign::Alignment)| al.score > b.score)
            {
                best = Some((r, m, al));
            }
        }
    }
    let (r, m, al) = best.ok_or(MatchError::NoCompatibleChains)?;
    if al.pairs.len() < 3 {
        return Err(MatchError::TooFewPairs);
    }
    let fixed: Vec<Vec3> = al.pairs.iter().map(|&(i, _)| r.coords[i]).collect();
    let moving: Vec<Vec3> = al.pairs.iter().map(|&(_, j)| m.coords[j]).collect();

    let (transform, rmsd, pruned_pairs, full_rmsd) = match params.cutoff {
        Some(cutoff) => {
            let p = superpose_pruned(&moving, &fixed, cutoff)
                .ok_or(MatchError::PruningFailed(cutoff))?;
            (p.transform, p.rmsd, p.kept.len(), p.full_rmsd)
        }
        None => {
            let (t, rmsd) = superpose(&moving, &fixed).ok_or(MatchError::TooFewPairs)?;
            (t, rmsd, moving.len(), rmsd)
        }
    };
    Ok(MatchResult {
        reference_chain: r.chain_id.clone(),
        mobile_chain: m.chain_id.clone(),
        score: al.score,
        transform,
        pairs: al.pairs.len(),
        pruned_pairs,
        rmsd,
        full_rmsd,
    })
}
