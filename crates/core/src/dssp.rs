//! Secondary structure from backbone hydrogen bonds (Kabsch & Sander DSSP),
//! following ChimeraX's choices: H-bond energy cutoff −0.5 kcal/mol,
//! α (4-turn) and 3₁₀ (3-turn) helices both count as helix, π-helices are
//! ignored, β-bulges join ladders, helices and strands shorter than 3
//! residues are dropped, and every helix and strand gets its own element id.
//!
//! Cost is linear in the number of residues: candidate pairs come from a
//! 9 Å grid of CA atoms, only the two best acceptors are kept per donor, and
//! donors are processed in parallel. Called by `StructureBuilder::finish`
//! when the file has no secondary structure, and by the `dssp` command.

use glam::Vec3;
use rayon::prelude::*;

use crate::residue::{ResidueKind, SecStruct};
use crate::structure::Structure;

/// Parameters (ChimeraX `dssp` keywords).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DsspParams {
    /// kcal/mol; a bond needs a lower energy.
    pub energy_cutoff: f32,
    pub min_helix_len: usize,
    pub min_strand_len: usize,
}

impl Default for DsspParams {
    fn default() -> Self {
        DsspParams {
            energy_cutoff: -0.5,
            min_helix_len: 3,
            min_strand_len: 3,
        }
    }
}

/// Only residues whose CAs are closer than this can H-bond (DSSP).
const MAX_CA_DISTANCE: f32 = 9.0;
const MAX_CA_DISTANCE2: f32 = MAX_CA_DISTANCE * MAX_CA_DISTANCE;
/// Longest C(i)–N(i+1) distance that still counts as a peptide bond.
const MAX_PEPTIDE_BOND: f32 = 2.5;

/// Per protein residue with a complete backbone.
#[derive(Clone, Copy)]
struct Backbone {
    /// Residue index in the structure.
    residue: u32,
    /// Continuous chain piece; H-bond patterns never cross a break.
    piece: u32,
    n: Vec3,
    ca: Vec3,
    c: Vec3,
    o: Vec3,
    /// Amide hydrogen (none for prolines and after chain breaks).
    h: Option<Vec3>,
}

/// Result per structure residue: the secondary structure and the element
/// id (0 for coil; helices and strands numbered from 1 in chain order).
pub struct DsspResult {
    pub ss: Vec<SecStruct>,
    pub ss_id: Vec<u32>,
    pub helices: usize,
    pub strands: usize,
}

/// Compute secondary structure for every protein residue of `st`.
pub fn compute(st: &Structure, params: &DsspParams) -> DsspResult {
    let bb = backbone(st);
    let n = bb.len();
    let mut result = DsspResult {
        ss: vec![SecStruct::Coil; st.residues.len()],
        ss_id: vec![0; st.residues.len()],
        helices: 0,
        strands: 0,
    };
    if n < 3 {
        return result;
    }
    let cas: Vec<Vec3> = bb.iter().map(|b| b.ca).collect();
    let grid = Grid::new(&cas);
    let acc = hbonds(&bb, &grid, params.energy_cutoff);
    // hb(i, j): C=O of i accepts from N-H of j.
    let hb = |i: usize, j: usize| -> bool { acc[j].iter().any(|&(a, _)| a as usize == i) };
    let same_piece = |i: usize, j: usize| bb[i].piece == bb[j].piece;

    // Helices: two consecutive n-turns start a helix of n residues.
    let turn = |i: usize, k: usize| i + k < n && same_piece(i, i + k) && hb(i, i + k);
    let mut kind = vec![0u8; n]; // 0 coil, b'H', b'G', b'E'
    for i in 1..n.saturating_sub(4) {
        if turn(i - 1, 4) && turn(i, 4) {
            kind[i..i + 4].fill(b'H');
        }
    }

    // Bridges and ladders.
    let mut ladders: Vec<Ladder> = Vec::new();
    let mut partners = Vec::new();
    for i in 1..n - 1 {
        if !same_piece(i - 1, i + 1) {
            continue;
        }
        partners.clear();
        grid.for_near(bb[i].ca, |j| {
            if j >= i + 3 && j + 1 < n && bb[i].ca.distance_squared(bb[j].ca) < MAX_CA_DISTANCE2 {
                partners.push(j);
            }
        });
        partners.sort_unstable();
        for &j in &partners {
            if !same_piece(j - 1, j + 1) {
                continue;
            }
            let parallel = (hb(i - 1, j) && hb(j, i + 1)) || (hb(j - 1, i) && hb(i, j + 1));
            let anti = (hb(i, j) && hb(j, i)) || (hb(i - 1, j + 1) && hb(j - 1, i + 1));
            if parallel || anti {
                add_bridge(&mut ladders, i, j, parallel);
            }
        }
    }
    merge_bulges(&mut ladders);
    for l in &ladders {
        if l.i_end > l.i_start || l.bulge {
            // DSSP priority: helix (H) wins over strand (E).
            for range in [l.i_start..=l.i_end, l.j_start..=l.j_end] {
                for k in &mut kind[range] {
                    if *k != b'H' {
                        *k = b'E';
                    }
                }
            }
        }
    }

    // 3₁₀ helices where nothing else was assigned (DSSP priority H > E > G).
    for i in 1..n.saturating_sub(3) {
        if turn(i - 1, 3) && turn(i, 3) && kind[i..i + 3].iter().all(|&k| k == 0 || k == b'G') {
            kind[i..i + 3].fill(b'G');
        }
    }

    // Elements: runs of helix (H or G) or strand, split at chain breaks.
    let class = |k: u8| match k {
        b'H' | b'G' => 1,
        b'E' => 2,
        _ => 0,
    };
    let mut next_id = 1;
    let mut s = 0;
    while s < n {
        let c = class(kind[s]);
        let mut e = s;
        while e + 1 < n && class(kind[e + 1]) == c && same_piece(e, e + 1) {
            e += 1;
        }
        let len = e - s + 1;
        let (ss, min) = match c {
            1 => (SecStruct::Helix, params.min_helix_len),
            2 => (SecStruct::Strand, params.min_strand_len),
            _ => (SecStruct::Coil, usize::MAX),
        };
        if c != 0 && len >= min {
            for b in &bb[s..=e] {
                result.ss[b.residue as usize] = ss;
                result.ss_id[b.residue as usize] = next_id;
            }
            next_id += 1;
            if c == 1 {
                result.helices += 1;
            } else {
                result.strands += 1;
            }
        }
        s = e + 1;
    }
    result
}

/// Apply [`compute`] to the structure in place.
pub fn assign(st: &mut Structure, params: &DsspParams) -> DsspResult {
    let r = compute(st, params);
    st.residues.ss.clone_from(&r.ss);
    st.residues.ss_id.clone_from(&r.ss_id);
    r
}

fn backbone(st: &Structure) -> Vec<Backbone> {
    let mut out: Vec<Backbone> = Vec::new();
    let mut piece = 0u32;
    for r in 0..st.residues.len() {
        if st.residues.kind[r] != ResidueKind::Protein {
            continue;
        }
        let mut atoms = [None; 4];
        for a in st.residues.atoms(r) {
            let slot = match st.atoms.name[a].as_str() {
                "N" => 0,
                "CA" => 1,
                "C" => 2,
                "O" => 3,
                _ => continue,
            };
            atoms[slot].get_or_insert(st.atoms.coord[a]);
        }
        let [Some(n), Some(ca), Some(c), Some(o)] = atoms else {
            continue;
        };
        let bonded_prev = out.last().filter(|p| {
            p.residue + 1 == r as u32
                && st.residues.chain[p.residue as usize] == st.residues.chain[r]
                && p.c.distance(n) < MAX_PEPTIDE_BOND
        });
        let h = match bonded_prev {
            Some(p) if !st.residues.name[r].as_str().eq_ignore_ascii_case("PRO") => {
                Some(n + (p.c - p.o).normalize_or_zero())
            }
            _ => None,
        };
        if bonded_prev.is_none() {
            piece += 1;
        }
        out.push(Backbone {
            residue: r as u32,
            piece,
            n,
            ca,
            c,
            o,
            h,
        });
    }
    out
}

/// Kabsch–Sander electrostatic H-bond energy (kcal/mol) between the C=O of
/// `acc` and the N-H of `don`.
fn energy(don: &Backbone, acc: &Backbone) -> f32 {
    let Some(h) = don.h else { return 0.0 };
    let r_on = acc.o.distance(don.n);
    let r_ch = acc.c.distance(h);
    let r_oh = acc.o.distance(h);
    let r_cn = acc.c.distance(don.n);
    if r_on < 0.5 || r_ch < 0.5 || r_oh < 0.5 || r_cn < 0.5 {
        return -9.9; // DSSP's floor for overlapping atoms
    }
    let e = 0.084 * 332.0 * (1.0 / r_on + 1.0 / r_ch - 1.0 / r_oh - 1.0 / r_cn);
    e.max(-9.9)
}

/// Uniform grid over CA positions for neighbor queries within 9 Å.
struct Grid {
    origin: Vec3,
    cell: f32,
    dims: [usize; 3],
    /// Residues sorted by cell; `start[c]..start[c + 1]` are in cell `c`.
    start: Vec<u32>,
    items: Vec<u32>,
}

impl Grid {
    fn new(points: &[Vec3]) -> Grid {
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for p in points {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        // Cells of at least 9 Å, and no more cells than 4 per residue.
        let mut cell = MAX_CA_DISTANCE;
        let dims = loop {
            let d = ((hi - lo) / cell).floor() + Vec3::ONE;
            let dims = [d.x as usize, d.y as usize, d.z as usize];
            if dims[0] * dims[1] * dims[2] <= 4 * points.len().max(1) {
                break dims;
            }
            cell *= 1.5;
        };
        let index = |p: Vec3| {
            let c = ((p - lo) / cell).floor();
            let c = [
                (c.x as usize).min(dims[0] - 1),
                (c.y as usize).min(dims[1] - 1),
                (c.z as usize).min(dims[2] - 1),
            ];
            (c[2] * dims[1] + c[1]) * dims[0] + c[0]
        };
        let ncells = dims[0] * dims[1] * dims[2];
        let mut start = vec![0u32; ncells + 1];
        let cells: Vec<usize> = points.iter().map(|p| index(*p)).collect();
        for &c in &cells {
            start[c + 1] += 1;
        }
        for c in 0..ncells {
            start[c + 1] += start[c];
        }
        let mut fill = start.clone();
        let mut items = vec![0u32; points.len()];
        for (i, &c) in cells.iter().enumerate() {
            items[fill[c] as usize] = i as u32;
            fill[c] += 1;
        }
        Grid {
            origin: lo,
            cell,
            dims,
            start,
            items,
        }
    }

    /// Calls `f(j)` for every point in the 27 cells around `p` (a superset
    /// of the points within 9 Å).
    fn for_near(&self, p: Vec3, mut f: impl FnMut(usize)) {
        let c = ((p - self.origin) / self.cell).floor();
        let c = [c.x as isize, c.y as isize, c.z as isize];
        for dz in -1..=1 {
            let z = c[2] + dz;
            if z < 0 || z >= self.dims[2] as isize {
                continue;
            }
            for dy in -1..=1 {
                let y = c[1] + dy;
                if y < 0 || y >= self.dims[1] as isize {
                    continue;
                }
                for dx in -1..=1 {
                    let x = c[0] + dx;
                    if x < 0 || x >= self.dims[0] as isize {
                        continue;
                    }
                    let cell = (z as usize * self.dims[1] + y as usize) * self.dims[0] + x as usize;
                    for &j in &self.items[self.start[cell] as usize..self.start[cell + 1] as usize]
                    {
                        f(j as usize);
                    }
                }
            }
        }
    }
}

/// For each donor residue, its two lowest-energy acceptors below `cutoff`.
fn hbonds(bb: &[Backbone], grid: &Grid, cutoff: f32) -> Vec<[(u32, f32); 2]> {
    const NONE: (u32, f32) = (u32::MAX, 0.0);
    bb.par_iter()
        .enumerate()
        .map(|(j, don)| {
            let mut best = [NONE; 2];
            if don.h.is_none() {
                return best;
            }
            grid.for_near(don.ca, |i| {
                // DSSP skips the residue itself and its predecessor as acceptor.
                if i == j || i + 1 == j || bb[i].ca.distance_squared(don.ca) >= MAX_CA_DISTANCE2 {
                    return;
                }
                let e = energy(don, &bb[i]);
                if e >= cutoff {
                    return;
                }
                if e < best[0].1 {
                    best[1] = best[0];
                    best[0] = (i as u32, e);
                } else if e < best[1].1 {
                    best[1] = (i as u32, e);
                }
            });
            best
        })
        .collect()
}

struct Ladder {
    parallel: bool,
    i_start: usize,
    i_end: usize,
    /// Partner range on the other strand (j_start ≤ j_end).
    j_start: usize,
    j_end: usize,
    bulge: bool,
}

fn add_bridge(ladders: &mut Vec<Ladder>, i: usize, j: usize, parallel: bool) {
    // Extend a ladder whose last bridge is (i-1, j∓1).
    for l in ladders.iter_mut() {
        if l.parallel != parallel || l.i_end + 1 != i {
            continue;
        }
        if parallel && l.j_end + 1 == j {
            l.i_end = i;
            l.j_end = j;
            return;
        }
        if !parallel && l.j_start == j + 1 {
            l.i_end = i;
            l.j_start = j;
            return;
        }
    }
    ladders.push(Ladder {
        parallel,
        i_start: i,
        i_end: i,
        j_start: j,
        j_end: j,
        bulge: false,
    });
}

/// K&S β-bulge: two ladders of the same type joined when the gap is at most
/// 1 residue on one strand and at most 4 on the other. Ladders are sorted by
/// start, so only ladders starting within 5 residues are compared.
fn merge_bulges(ladders: &mut Vec<Ladder>) {
    loop {
        ladders.sort_by_key(|l| l.i_start);
        let mut merge = None;
        'outer: for a in 0..ladders.len() {
            let la = &ladders[a];
            for (b, lb) in ladders.iter().enumerate().skip(a + 1) {
                if lb.i_start > la.i_end + 5 {
                    break;
                }
                if la.parallel != lb.parallel || lb.i_start <= la.i_end {
                    continue;
                }
                let gi = lb.i_start - la.i_end - 1;
                let gj = if la.parallel {
                    if lb.j_start <= la.j_end {
                        continue;
                    }
                    lb.j_start - la.j_end - 1
                } else {
                    if la.j_start <= lb.j_end {
                        continue;
                    }
                    la.j_start - lb.j_end - 1
                };
                if (gi <= 1 && gj <= 4) || (gi <= 4 && gj <= 1) {
                    merge = Some((a, b));
                    break 'outer;
                }
            }
        }
        let Some((a, b)) = merge else { break };
        let lb = ladders.remove(b);
        let la = &mut ladders[a];
        la.i_end = lb.i_end;
        la.j_start = la.j_start.min(lb.j_start);
        la.j_end = la.j_end.max(lb.j_end);
        la.bulge = true;
    }
}
