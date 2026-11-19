//! cluster: group models by structural similarity (pairwise RMSD after
//! superposition), e.g. design runs by fold or binders by pose.
//!
//! RMSD between two models uses their principal atoms (CA, C4') in the
//! spec, paired by position when every model has the same chain lengths,
//! otherwise by a sequence alignment of each pair of chains in order.
//! With `alignOn`, each pair is superposed on other atoms first (a target
//! chain) and the RMSD measured without refitting (the binder's pose).
//! Clusters are Taylor–Butina: the model with most neighbors within the
//! cutoff starts a cluster with its neighbors; repeat with the rest.

use flexview_align::seqalign::{GapPenalties, needleman_wunsch};
use flexview_align::superpose::{rmsd, superpose};
use flexview_align::{ChainSeq, chain_sequences};
use flexview_core::color::model_color;
use flexview_core::glam::Vec3;
use flexview_core::{ModelId, Selection};
use rayon::prelude::*;

use super::{id_list, plural, resolve};
use crate::args::{Args, parse_bool};
use crate::{CmdError, Session};

/// Principal-atom chains of a model in `sel` (empty if none).
fn chains(s: &Session, sel: &Selection, id: ModelId) -> Vec<ChainSeq> {
    match (s.scene.get(id), sel.mask(id)) {
        (Some(m), Some(mask)) => chain_sequences(m, Some(mask)),
        _ => Vec::new(),
    }
}

/// How residues of two models are paired.
#[derive(Clone, Copy, PartialEq)]
enum Pairing {
    Index,
    Sequence,
}

/// Paired coordinates (a, b) of two models' chains.
fn pair(a: &[ChainSeq], b: &[ChainSeq], how: Pairing) -> (Vec<Vec3>, Vec<Vec3>) {
    let (mut pa, mut pb) = (Vec::new(), Vec::new());
    for (ca, cb) in a.iter().zip(b) {
        match how {
            Pairing::Index => {
                pa.extend(&ca.coords);
                pb.extend(&cb.coords);
            }
            Pairing::Sequence => {
                let al = needleman_wunsch(
                    &ca.seq,
                    &cb.seq,
                    &flexview_align::seqalign::Blosum62::default(),
                    GapPenalties::default(),
                );
                for (i, j) in al.pairs {
                    pa.push(ca.coords[i]);
                    pb.push(cb.coords[j]);
                }
            }
        }
    }
    (pa, pb)
}

/// Taylor–Butina clusters of `n` items with neighbor lists; largest
/// first. Returns (center, members) per cluster.
pub(crate) fn butina(neighbors: &[Vec<usize>]) -> Vec<(usize, Vec<usize>)> {
    let n = neighbors.len();
    let mut assigned = vec![false; n];
    let mut clusters = Vec::new();
    loop {
        let best = (0..n).filter(|&i| !assigned[i]).max_by_key(|&i| {
            (
                neighbors[i].iter().filter(|&&j| !assigned[j]).count(),
                std::cmp::Reverse(i),
            )
        });
        let Some(center) = best else { break };
        let mut members = vec![center];
        members.extend(neighbors[center].iter().copied().filter(|&j| !assigned[j]));
        members.sort_unstable();
        for &m in &members {
            assigned[m] = true;
        }
        clusters.push((center, members));
    }
    clusters
}

/// `cluster spec [cutoff 2] [alignOn spec] [pairing auto|index|sequence]
/// [color true]`: cluster the specified models by RMSD; stores model
/// scores `cluster` (1 = largest), `cluster_size`, `cluster_center` (1
/// for the representative) and `cluster_rmsd` (to the representative).
pub fn cluster(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let spec = a.spec()?;
    let kw = a.keywords(&["cutoff", "alignOn", "pairing", "color"])?;
    let cutoff: f32 = kw.parse("cutoff")?.unwrap_or(2.0);
    let color = kw
        .str("color")
        .map(parse_bool)
        .transpose()?
        .unwrap_or(false);
    let sel = resolve(s, spec.as_ref());
    let align_sel = match kw.str("alignOn") {
        Some(t) => Some(resolve(s, Some(&flexview_core::atomspec::parse(t)?))),
        None => None,
    };
    let ids: Vec<ModelId> = sel
        .models()
        .into_iter()
        .filter(|id| s.scene.get(*id).is_some_and(|m| m.volume.is_none()))
        .collect();
    if ids.len() < 2 {
        return Err(CmdError::Failed(
            "cluster needs at least 2 structures".into(),
        ));
    }
    let measure: Vec<Vec<ChainSeq>> = ids.iter().map(|&id| chains(s, &sel, id)).collect();
    let fit: Option<Vec<Vec<ChainSeq>>> = align_sel
        .as_ref()
        .map(|asel| ids.iter().map(|&id| chains(s, asel, id)).collect());
    for (k, c) in measure.iter().enumerate() {
        if c.is_empty() {
            return Err(CmdError::Failed(format!(
                "{} has no chain with at least 3 residues in the spec",
                ids[k]
            )));
        }
    }
    let same_shape = |sets: &[Vec<ChainSeq>]| {
        let shape = |c: &Vec<ChainSeq>| c.iter().map(|x| x.coords.len()).collect::<Vec<_>>();
        sets.iter().all(|c| shape(c) == shape(&sets[0]))
    };
    let how = match kw.str("pairing").map(str::to_ascii_lowercase).as_deref() {
        Some("index") => Pairing::Index,
        Some("sequence") => Pairing::Sequence,
        None | Some("auto") => {
            if same_shape(&measure) && fit.as_ref().is_none_or(|f| same_shape(f)) {
                Pairing::Index
            } else {
                Pairing::Sequence
            }
        }
        Some(p) => {
            return Err(CmdError::Usage(format!(
                "pairing is auto, index or sequence, not \"{p}\""
            )));
        }
    };
    if how == Pairing::Index
        && !(same_shape(&measure) && fit.as_ref().is_none_or(|f| same_shape(f)))
    {
        return Err(CmdError::Failed(
            "pairing index needs the same chain lengths in every model (use pairing sequence)"
                .into(),
        ));
    }
    // Pairwise RMSD, in parallel over pairs.
    let n = ids.len();
    let pairs: Vec<(usize, usize)> = (0..n)
        .flat_map(|i| (i + 1..n).map(move |j| (i, j)))
        .collect();
    let values: Vec<f32> = pairs
        .par_iter()
        .map(|&(i, j)| {
            let (ma, mb) = pair(&measure[i], &measure[j], how);
            let t = match &fit {
                Some(f) => {
                    let (fa, fb) = pair(&f[i], &f[j], how);
                    superpose(&fb, &fa)
                }
                None => superpose(&mb, &ma),
            };
            match t {
                Some((t, _)) if !ma.is_empty() => rmsd(&t, &mb, &ma),
                _ => f32::INFINITY,
            }
        })
        .collect();
    let mut matrix = vec![0.0f32; n * n];
    for (&(i, j), &v) in pairs.iter().zip(&values) {
        matrix[i * n + j] = v;
        matrix[j * n + i] = v;
    }
    let neighbors: Vec<Vec<usize>> = (0..n)
        .map(|i| {
            (0..n)
                .filter(|&j| j != i && matrix[i * n + j] < cutoff)
                .collect()
        })
        .collect();
    let clusters = butina(&neighbors);
    for (k, (center, members)) in clusters.iter().enumerate() {
        for &m in members {
            let Some(model) = s.scene.get_mut(ids[m]) else {
                continue;
            };
            let sc = &mut model.scores;
            sc.insert("cluster".into(), (k + 1) as f32);
            sc.insert("cluster_size".into(), members.len() as f32);
            sc.insert(
                "cluster_center".into(),
                if m == *center { 1.0 } else { 0.0 },
            );
            sc.insert("cluster_rmsd".into(), matrix[m * n + center]);
            if color {
                let c = model_color(k);
                let st = &mut model.structure;
                st.display.atom_color.iter_mut().for_each(|x| *x = c);
                st.display.ribbon_color.iter_mut().for_each(|x| *x = c);
                if let Some(surf) = model.surface.as_mut() {
                    surf.vertex_colors = None;
                    surf.residue_colors = None;
                }
            }
        }
    }
    // The matrix in cluster order (center first), for the heatmap.
    let order: Vec<usize> = clusters
        .iter()
        .flat_map(|(center, members)| {
            std::iter::once(*center).chain(members.iter().copied().filter(move |m| m != center))
        })
        .collect();
    let mut starts = Vec::new();
    let mut at = 0;
    for (_, members) in &clusters {
        starts.push(at);
        at += members.len();
    }
    s.cluster_matrix = Some(std::sync::Arc::new(crate::ClusterMatrix {
        ids: order.iter().map(|&i| ids[i]).collect(),
        rmsd: order
            .iter()
            .flat_map(|&i| order.iter().map(move |&j| (i, j)))
            .map(|(i, j)| matrix[i * n + j])
            .collect(),
        starts,
        cutoff,
    }));
    s.effects.push(crate::Effect::Tool {
        tool: crate::Tool::Clusters,
        show: true,
    });
    let sizes: Vec<String> = clusters
        .iter()
        .take(12)
        .map(|c| c.1.len().to_string())
        .collect();
    let centers: Vec<ModelId> = clusters.iter().map(|c| ids[c.0]).collect();
    let finite: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
    let mean = finite.iter().sum::<f32>() / finite.len().max(1) as f32;
    s.log.info(format!(
        "{} of {} at {cutoff} Å RMSD ({} pairing{}; mean pairwise RMSD {mean:.2} Å): sizes {}{}\n\
         centers {}",
        plural(clusters.len(), "cluster"),
        plural(n, "model"),
        if how == Pairing::Index {
            "index"
        } else {
            "sequence"
        },
        if fit.is_some() {
            ", superposed on alignOn atoms"
        } else {
            ""
        },
        sizes.join(", "),
        if clusters.len() > 12 { ", …" } else { "" },
        id_list(&centers)
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn butina_takes_the_densest_first() {
        // 0-1-2 close together, 3-4 close, 5 alone; 2 also near 3.
        let near = [(0, 1), (0, 2), (1, 2), (3, 4), (2, 3)];
        let mut nb = vec![Vec::new(); 6];
        for (a, b) in near {
            nb[a].push(b);
            nb[b].push(a);
        }
        let c = butina(&nb);
        assert_eq!(c[0], (2, vec![0, 1, 2, 3]));
        assert_eq!(c[1], (4, vec![4]));
        assert_eq!(c[2], (5, vec![5]));
    }
}
