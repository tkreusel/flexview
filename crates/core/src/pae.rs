//! Predicted aligned error attached to a model, and PAE domains.
//!
//! Matrix rows are the model's polymer residues in order, plus (AlphaFold 3
//! and other token-based predictors) one row per atom of each non-polymer,
//! non-water residue.

use std::collections::BinaryHeap;
use std::path::PathBuf;

use crate::residue::ResidueKind;
use crate::structure::Structure;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaeRow {
    Residue(u32),
    Atom(u32),
}

#[derive(Clone, Debug)]
pub struct Pae {
    pub n: usize,
    /// Row-major; `values[i * n + j]`: error at row j when aligned on row i.
    pub values: Vec<f32>,
    pub rows: Vec<PaeRow>,
    /// File it was read from (sessions re-read it).
    pub file: Option<PathBuf>,
}

impl Pae {
    /// Attach a matrix to `st`. Fails if its size matches neither the
    /// polymer residues nor polymer residues plus ligand atoms.
    pub fn new(
        n: usize,
        values: Vec<f32>,
        st: &Structure,
        file: Option<PathBuf>,
    ) -> Result<Pae, String> {
        let mut rows = Vec::new();
        let mut ligand_atoms = Vec::new();
        for r in 0..st.residues.len() {
            match st.residues.kind[r] {
                k if k.is_polymer() => rows.push(PaeRow::Residue(r as u32)),
                ResidueKind::Water => {}
                _ => ligand_atoms.extend(st.residues.atoms(r).map(|a| PaeRow::Atom(a as u32))),
            }
        }
        let residues = rows.len();
        if n != residues {
            rows.extend(&ligand_atoms);
        }
        if n != rows.len() {
            return Err(format!(
                "structure {} does not match PAE matrix size {n}: it has {residues} polymer \
                 residues and {} non-polymer atoms",
                st.name,
                ligand_atoms.len()
            ));
        }
        Ok(Pae {
            n,
            values,
            rows,
            file,
        })
    }

    pub fn get(&self, i: usize, j: usize) -> f32 {
        self.values[i * self.n + j]
    }

    /// Residue of row `i`.
    pub fn residue(&self, st: &Structure, i: usize) -> usize {
        match self.rows[i] {
            PaeRow::Residue(r) => r as usize,
            PaeRow::Atom(a) => st.atoms.residue[a as usize] as usize,
        }
    }

    /// Rows where a new chain starts (after the first), for divider lines.
    pub fn chain_starts(&self, st: &Structure) -> Vec<usize> {
        let chain = |i| st.residues.chain[self.residue(st, i)];
        (1..self.n).filter(|&i| chain(i) != chain(i - 1)).collect()
    }
}

/// PAE cutoff of ipSAE (Å).
const IPSAE_CUTOFF: f32 = 10.0;
/// Distance between principal atoms (CA, C4') for interface residues (Å).
const INTERFACE_DISTANCE: f32 = 8.0;

/// TM-score d0 for `n` residues as ipSAE uses it (at least 27 residues,
/// at least 1 Å).
fn ipsae_d0(n: usize) -> f32 {
    let l = n.max(27) as f32;
    (1.24 * (l - 15.0).cbrt() - 1.8).max(1.0)
}

/// Interface confidence of a complex from its PAE, for models with at
/// least two chains: `ipae` (mean PAE between rows of different chains,
/// both directions; RFdiffusion's `pae_interaction`), `ipae_min`, `ipsae`
/// (Dunbrack 2025: for each aligned row, a pTM-like mean over the other
/// chain's rows with PAE < 10 Å, d0 from their count; the best row of the
/// best chain pair) and `iplddt` (mean B-factor/pLDDT of the principal
/// atoms of polymer residues within 8 Å of another chain).
pub fn interface_scores(pae: &Pae, st: &Structure) -> Vec<(&'static str, f32)> {
    let n = pae.n;
    let chain: Vec<u32> = (0..n)
        .map(|i| st.residues.chain[pae.residue(st, i)])
        .collect();
    let mut chains: Vec<u32> = chain.clone();
    chains.sort_unstable();
    chains.dedup();
    if chains.len() < 2 {
        return Vec::new();
    }
    let (mut sum, mut count, mut min) = (0.0f64, 0usize, f32::INFINITY);
    for i in 0..n {
        for j in 0..n {
            if chain[i] != chain[j] {
                let v = pae.get(i, j);
                sum += v as f64;
                count += 1;
                min = min.min(v);
            }
        }
    }
    let mut out = vec![
        ("ipae", (sum / count.max(1) as f64) as f32),
        ("ipae_min", min),
    ];
    // ipSAE: best aligned row i of chain A against chain B, any pair.
    let mut ipsae = 0.0f32;
    for &b in &chains {
        for i in 0..n {
            if chain[i] == b {
                continue;
            }
            let row = &pae.values[i * n..(i + 1) * n];
            let valid: Vec<f32> = (0..n)
                .filter(|&j| chain[j] == b && row[j] < IPSAE_CUTOFF)
                .map(|j| row[j])
                .collect();
            if valid.is_empty() {
                continue;
            }
            let d0 = ipsae_d0(valid.len());
            let score = valid
                .iter()
                .map(|&p| 1.0 / (1.0 + (p / d0) * (p / d0)))
                .sum::<f32>()
                / valid.len() as f32;
            ipsae = ipsae.max(score);
        }
    }
    out.push(("ipsae", ipsae));
    // Interface pLDDT from polymer residues near another chain.
    let principal: Vec<(u32, glam::Vec3, f32)> = (0..st.residues.len())
        .filter(|&r| st.residues.kind[r].is_polymer())
        .filter_map(|r| {
            let p = st.residues.principal[r];
            (p != crate::structure::NONE).then(|| {
                let a = p as usize;
                (st.residues.chain[r], st.atoms.coord[a], st.atoms.bfactor[a])
            })
        })
        .collect();
    let d2 = INTERFACE_DISTANCE * INTERFACE_DISTANCE;
    let (mut plddt, mut residues) = (0.0f64, 0usize);
    for (c, p, b) in &principal {
        if principal
            .iter()
            .any(|(c2, q, _)| c2 != c && p.distance_squared(*q) < d2)
        {
            plddt += *b as f64;
            residues += 1;
        }
    }
    if residues > 0 {
        out.push(("iplddt", (plddt / residues as f64) as f32));
    }
    out
}

/// Max-heap entry: the modularity gain of merging communities `a` and `b`,
/// valid while both are alive with the stamps recorded here.
#[derive(PartialEq)]
struct Merge {
    dq: f64,
    a: u32,
    b: u32,
    stamp_a: u32,
    stamp_b: u32,
}

impl Eq for Merge {}

impl PartialOrd for Merge {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Merge {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.dq
            .total_cmp(&other.dq)
            .then_with(|| other.a.cmp(&self.a))
            .then_with(|| other.b.cmp(&self.b))
    }
}

/// PAE domains as in ChimeraX `alphafold pae colorDomains` (after Tristan
/// Croll): a graph with an edge between rows whose smaller PAE of the two
/// directions (floored at 0.2 Å) is below `max_pae`, weight 1/PAE, split by
/// greedy modularity maximization (Clauset–Newman–Moore) at `resolution`.
/// Returns clusters of at least `min_size` rows, largest first.
pub fn domains(pae: &Pae, max_pae: f32, resolution: f32, min_size: usize) -> Vec<Vec<usize>> {
    let n = pae.n;
    // Dense community weights: n is at most a few thousand, so n² f32 is
    // fine and merges are cache-friendly row adds.
    let mut w = vec![0f32; n * n];
    let mut degree = vec![0f64; n];
    let mut total = 0f64;
    for i in 0..n {
        for j in i + 1..n {
            let p = pae.get(i, j).min(pae.get(j, i)).max(0.2);
            if p < max_pae {
                let x = 1.0 / p;
                w[i * n + j] = x;
                w[j * n + i] = x;
                degree[i] += x as f64;
                degree[j] += x as f64;
                total += x as f64;
            }
        }
    }
    let mut members: Vec<Vec<usize>> = (0..n).map(|i| vec![i]).collect();
    if total > 0.0 {
        let gamma = resolution as f64;
        let gain = |w: &[f32], d: &[f64], a: usize, b: usize| {
            w[a * n + b] as f64 / total - gamma * d[a] * d[b] / (2.0 * total * total)
        };
        let mut alive = vec![true; n];
        let mut stamp = vec![0u32; n];
        // Every connected pair; a merge only changes the survivor's pairs,
        // so other entries stay valid and stale ones are skipped on pop.
        let mut pairs = Vec::new();
        for a in 0..n {
            for b in a + 1..n {
                if w[a * n + b] > 0.0 {
                    pairs.push(Merge {
                        dq: gain(&w, &degree, a, b),
                        a: a as u32,
                        b: b as u32,
                        stamp_a: 0,
                        stamp_b: 0,
                    });
                }
            }
        }
        let mut heap = BinaryHeap::from(pairs);
        while let Some(top) = heap.pop() {
            let (i, j) = (top.a as usize, top.b as usize);
            if !alive[i] || !alive[j] || stamp[i] != top.stamp_a || stamp[j] != top.stamp_b {
                continue;
            }
            if top.dq <= 0.0 {
                break;
            }
            // Merge j into i.
            for k in 0..n {
                let x = w[j * n + k];
                if x > 0.0 && k != i {
                    w[i * n + k] += x;
                    w[k * n + i] += x;
                }
                w[j * n + k] = 0.0;
                w[k * n + j] = 0.0;
            }
            w[i * n + i] = 0.0;
            degree[i] += degree[j];
            alive[j] = false;
            stamp[i] += 1;
            let moved = std::mem::take(&mut members[j]);
            members[i].extend(moved);
            for k in 0..n {
                if alive[k] && k != i && w[i * n + k] > 0.0 {
                    heap.push(Merge {
                        dq: gain(&w, &degree, i, k),
                        a: i as u32,
                        b: k as u32,
                        stamp_a: stamp[i],
                        stamp_b: stamp[k],
                    });
                }
            }
        }
    }
    let mut clusters: Vec<Vec<usize>> = members
        .into_iter()
        .filter(|m| !m.is_empty() && m.len() >= min_size.max(1))
        .map(|mut m| {
            m.sort_unstable();
            m
        })
        .collect();
    clusters.sort_by(|a, b| b.len().cmp(&a.len()).then(a[0].cmp(&b[0])));
    clusters
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pae_of(n: usize, f: impl Fn(usize, usize) -> f32) -> Pae {
        Pae {
            n,
            values: (0..n * n).map(|k| f(k / n, k % n)).collect(),
            rows: (0..n as u32).map(PaeRow::Residue).collect(),
            file: None,
        }
    }

    #[test]
    fn interface_scores_of_a_dimer() {
        use crate::structure::{AtomRecord, StructureBuilder};
        let mut b = StructureBuilder::new("dimer");
        for (chain, y) in [("A", 0.0), ("B", 5.0)] {
            for i in 0..30 {
                b.add_atom(AtomRecord {
                    chain_id: chain,
                    residue_name: "ALA",
                    residue_number: i + 1,
                    insertion: b' ',
                    atom_name: "CA",
                    element: crate::Element::C,
                    coord: glam::Vec3::new(i as f32 * 3.8, y, 0.0),
                    bfactor: if chain == "A" { 80.0 } else { 60.0 },
                    occupancy: 1.0,
                    hetero: false,
                });
            }
        }
        let st = b.finish();
        let pae = Pae::new(
            60,
            (0..3600)
                .map(|k| {
                    if (k / 60 < 30) == (k % 60 < 30) {
                        2.0
                    } else {
                        4.0
                    }
                })
                .collect(),
            &st,
            None,
        )
        .unwrap();
        let s: std::collections::HashMap<_, _> = interface_scores(&pae, &st).into_iter().collect();
        assert_eq!(s["ipae"], 4.0);
        assert_eq!(s["ipae_min"], 4.0);
        let d0 = ipsae_d0(30);
        assert!((s["ipsae"] - 1.0 / (1.0 + (4.0 / d0) * (4.0 / d0))).abs() < 1e-5);
        assert_eq!(s["iplddt"], 70.0);
        // One chain: nothing.
        let mono = pae_of(30, |_, _| 1.0);
        let one = st.subset(&(0..60).map(|a| a < 30).collect::<Vec<_>>());
        assert!(interface_scores(&mono, &one).is_empty());
        assert!((ipsae_d0(10) - ipsae_d0(27)).abs() < 1e-6 && ipsae_d0(1000) > 10.0);
    }

    #[test]
    fn two_rigid_domains_and_a_floppy_tail() {
        // Rows 0..30 and 30..60 are confident within, uncertain between;
        // 60..64 is uncertain to everything.
        let domain = |i: usize| {
            if i < 30 {
                0
            } else if i < 60 {
                1
            } else {
                2 + i
            }
        };
        let pae = pae_of(64, |i, j| {
            if i == j {
                0.0
            } else if domain(i) == domain(j) {
                1.0 + (i + j) as f32 % 3.0
            } else {
                25.0
            }
        });
        let d = domains(&pae, 5.0, 0.5, 10);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0], (0..30).collect::<Vec<_>>());
        assert_eq!(d[1], (30..60).collect::<Vec<_>>());
        // Without the size cut the tail rows stay single.
        assert_eq!(domains(&pae, 5.0, 0.5, 1).len(), 6);
    }

    /// `cargo test --release -p flexview-core domains_speed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn domains_speed() {
        for n in [500, 1000, 2700] {
            // Five domains with noisy confident blocks.
            let pae = pae_of(n, |i, j| {
                if i * 5 / n == j * 5 / n {
                    1.0 + ((i * 7 + j * 13) % 40) as f32 / 10.0
                } else {
                    20.0
                }
            });
            let t = std::time::Instant::now();
            let d = domains(&pae, 5.0, 0.5, 10);
            println!("n {n}: {} domains in {:?}", d.len(), t.elapsed());
            assert_eq!(d.len(), 5);
        }
    }

    #[test]
    fn no_edges_gives_singletons() {
        let pae = pae_of(5, |_, _| 30.0);
        assert_eq!(domains(&pae, 5.0, 0.5, 1).len(), 5);
        assert!(domains(&pae, 5.0, 0.5, 2).is_empty());
    }
}
