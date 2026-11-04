//! Contacts, clashes and hydrogen bonds between atoms, across models
//! (ChimeraX `contacts`, `clashes`, `hbonds`).
//!
//! Contacts and clashes follow ChimeraX: overlap = r₁ + r₂ − distance (van
//! der Waals radii), minus an allowance for pairs that could hydrogen bond;
//! pairs with overlap ≥ the cutoff are reported. Atoms 4 or fewer bonds apart
//! and (by default) atoms in the same residue are skipped.
//!
//! Hydrogen bonds use a simpler geometric test than ChimeraX's per-type
//! Mills & Dean criteria: N/O donor and acceptor (chosen by residue and
//! atom names), donor–acceptor distance ≤ 3.2 Å + `dist_slop`, and angles at
//! the donor's hydrogen (if present) or heavy-atom neighbors.

use std::collections::{HashMap, HashSet};

use glam::Vec3;
use rayon::prelude::*;

use crate::element::Element;
use crate::residue::ResidueKind;
use crate::scene::{ModelId, Scene};
use crate::selection::Selection;
use crate::structure::Structure;

/// An atom in a model.
pub type AtomRef = (ModelId, u32);

/// Which pairs to report, relative to the test atoms.
#[derive(Clone, Debug)]
pub enum Restrict {
    /// One atom in the test set, the other anywhere.
    Any,
    /// One in the test set, the other outside it.
    Cross,
    /// Both in the test set.
    Both,
    /// One in the test set, the other in this set.
    Other(Selection),
}

#[derive(Clone, Debug)]
pub struct PairOptions {
    pub restrict: Restrict,
    pub inter_model: bool,
    pub intra_mol: bool,
    pub intra_res: bool,
}

impl Default for PairOptions {
    fn default() -> Self {
        PairOptions {
            restrict: Restrict::Any,
            inter_model: true,
            intra_mol: true,
            intra_res: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub a: AtomRef,
    pub b: AtomRef,
    pub overlap: f32,
    pub distance: f32,
}

/// One atom of the scene in the search.
struct Atom {
    r: AtomRef,
    p: Vec3,
    test: bool,
    other: bool,
}

/// Per-model topology: molecule of each atom and bonded neighbors.
struct Topology {
    molecule: Vec<u32>,
    neighbors: Vec<Vec<u32>>,
}

fn topology(st: &Structure) -> Topology {
    let n = st.atoms.len();
    let mut neighbors = vec![Vec::new(); n];
    for &[a, b] in &st.bonds {
        neighbors[a as usize].push(b);
        neighbors[b as usize].push(a);
    }
    // Molecules: connected components of the bond graph.
    let mut molecule = vec![u32::MAX; n];
    let mut next = 0;
    for start in 0..n {
        if molecule[start] != u32::MAX {
            continue;
        }
        let mut stack = vec![start as u32];
        molecule[start] = next;
        while let Some(a) = stack.pop() {
            for &b in &neighbors[a as usize] {
                if molecule[b as usize] == u32::MAX {
                    molecule[b as usize] = next;
                    stack.push(b);
                }
            }
        }
        next += 1;
    }
    Topology {
        molecule,
        neighbors,
    }
}

/// Atoms within `depth` bonds of `a` (including `a`).
fn bonded_within(t: &Topology, a: u32, depth: usize) -> HashSet<u32> {
    let mut seen: HashSet<u32> = HashSet::from([a]);
    let mut frontier = vec![a];
    for _ in 0..depth {
        let mut next = Vec::new();
        for x in frontier {
            for &y in &t.neighbors[x as usize] {
                if seen.insert(y) {
                    next.push(y);
                }
            }
        }
        frontier = next;
    }
    seen
}

/// Everything a pair search needs, built once.
struct Search<'a> {
    scene: &'a Scene,
    atoms: Vec<Atom>,
    grid: HashMap<[i32; 3], Vec<u32>>,
    cell: f32,
    topo: HashMap<ModelId, Topology>,
}

impl<'a> Search<'a> {
    fn new(scene: &'a Scene, test: &Selection, opts: &PairOptions, cell: f32) -> Search<'a> {
        let mut atoms = Vec::new();
        let mut topo = HashMap::new();
        for m in scene.models() {
            let st = &m.structure;
            if st.atoms.is_empty() {
                continue;
            }
            let tmask = test.mask(m.id);
            if !opts.inter_model && tmask.is_none() {
                continue;
            }
            let omask = match &opts.restrict {
                Restrict::Other(sel) => sel.mask(m.id),
                _ => None,
            };
            for a in 0..st.atoms.len() {
                atoms.push(Atom {
                    r: (m.id, a as u32),
                    p: m.scene_coord(a),
                    test: tmask.is_some_and(|k| k[a]),
                    other: omask.is_some_and(|k| k[a]),
                });
            }
            topo.insert(m.id, topology(st));
        }
        let mut grid: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
        for (i, a) in atoms.iter().enumerate() {
            grid.entry(key(a.p, cell)).or_default().push(i as u32);
        }
        Search {
            scene,
            atoms,
            grid,
            cell,
            topo,
        }
    }

    fn structure(&self, id: ModelId) -> &Structure {
        &self.scene.get(id).expect("model in search").structure
    }

    /// Candidate pairs (i < j by index, or i test and j not) within `reach`,
    /// passing the restriction and model/molecule/residue/bond filters.
    fn pairs(&self, opts: &PairOptions, reach: f32, separation: usize) -> Vec<(u32, u32, f32)> {
        let reach2 = reach * reach;
        (0..self.atoms.len())
            .into_par_iter()
            .filter(|&i| self.atoms[i].test)
            .flat_map_iter(|i| {
                let a = &self.atoms[i];
                let st_a = self.structure(a.r.0);
                let ta = &self.topo[&a.r.0];
                let near_bonds = bonded_within(ta, a.r.1, separation);
                let [x, y, z] = key(a.p, self.cell);
                let mut out = Vec::new();
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        for dz in -1..=1 {
                            let Some(list) = self.grid.get(&[x + dx, y + dy, z + dz]) else {
                                continue;
                            };
                            for &j in list {
                                let j = j as usize;
                                if j == i {
                                    continue;
                                }
                                let b = &self.atoms[j];
                                // Each test–test pair once.
                                if b.test && j < i {
                                    continue;
                                }
                                let ok = match &opts.restrict {
                                    Restrict::Any => true,
                                    Restrict::Cross => !b.test,
                                    Restrict::Both => b.test,
                                    Restrict::Other(_) => b.other,
                                };
                                if !ok {
                                    continue;
                                }
                                let d2 = a.p.distance_squared(b.p);
                                if d2 > reach2 {
                                    continue;
                                }
                                if a.r.0 == b.r.0 {
                                    let (ia, ib) = (a.r.1 as usize, b.r.1 as usize);
                                    if !opts.intra_res
                                        && st_a.atoms.residue[ia] == st_a.atoms.residue[ib]
                                    {
                                        continue;
                                    }
                                    if !opts.intra_mol && ta.molecule[ia] == ta.molecule[ib] {
                                        continue;
                                    }
                                    if near_bonds.contains(&b.r.1) {
                                        continue;
                                    }
                                } else if !opts.inter_model {
                                    continue;
                                }
                                out.push((i as u32, j as u32, d2.sqrt()));
                            }
                        }
                    }
                }
                out
            })
            .collect()
    }
}

fn key(p: Vec3, cell: f32) -> [i32; 3] {
    (p / cell).floor().as_ivec3().to_array()
}

fn vdw(st: &Structure, a: u32) -> f32 {
    st.atoms.element[a as usize].data().vdw_radius
}

fn polar(st: &Structure, a: u32) -> bool {
    matches!(st.atoms.element[a as usize], Element::N | Element::O)
}

/// Contacts (ChimeraX defaults: cutoff -0.4, allowance 0) or clashes
/// (0.6, 0.4) of the test atoms.
pub fn contacts(
    scene: &Scene,
    test: &Selection,
    opts: &PairOptions,
    overlap_cutoff: f32,
    hbond_allowance: f32,
) -> Vec<Contact> {
    // Largest possible reach: two of the largest radii minus the cutoff.
    let reach = 2.0 * 2.3 - overlap_cutoff + hbond_allowance.max(0.0);
    let search = Search::new(scene, test, opts, reach);
    let mut found: Vec<Contact> = search
        .pairs(opts, reach, 4)
        .into_par_iter()
        .filter_map(|(i, j, d)| {
            let (a, b) = (&search.atoms[i as usize], &search.atoms[j as usize]);
            let (sa, sb) = (search.structure(a.r.0), search.structure(b.r.0));
            let mut overlap = vdw(sa, a.r.1) + vdw(sb, b.r.1) - d;
            if polar(sa, a.r.1) && polar(sb, b.r.1) {
                overlap -= hbond_allowance;
            }
            (overlap >= overlap_cutoff).then_some(Contact {
                a: a.r,
                b: b.r,
                overlap,
                distance: d,
            })
        })
        .collect();
    found.sort_by(|x, y| y.overlap.total_cmp(&x.overlap));
    found
}

/// Can atom `a` donate / accept a hydrogen bond (by residue and atom name)?
fn hbond_roles(st: &Structure, a: usize) -> (bool, bool) {
    let el = st.atoms.element[a];
    if !matches!(el, Element::N | Element::O) {
        return (false, false);
    }
    let r = st.atoms.residue[a] as usize;
    let res = st.residues.name[r].as_str();
    let name = st.atoms.name[a].as_str();
    match st.residues.kind[r] {
        ResidueKind::Water => (true, true),
        ResidueKind::Protein => match (res, name) {
            ("PRO", "N") => (false, false),
            (_, "N") => (true, false),
            (_, "O" | "OXT") => (false, true),
            ("HIS" | "HID" | "HIE" | "HIP", "ND1" | "NE2") => (true, true),
            (_, "OG" | "OG1" | "OH") => (true, true),
            ("TRP", "NE1") => (true, false),
            ("LYS", "NZ") | ("ARG", "NE" | "NH1" | "NH2") => (true, false),
            ("ASN", "ND2") | ("GLN", "NE2") => (true, false),
            ("ASN", "OD1") | ("GLN", "OE1") => (false, true),
            ("ASP", "OD1" | "OD2") | ("GLU", "OE1" | "OE2") => (false, true),
            _ => (el == Element::N, el == Element::O),
        },
        // Nucleic acids and ligands: N and O can do either.
        _ => (true, true),
    }
}

/// Hydrogen bonds of the test atoms: (donor, acceptor, distance).
pub fn hbonds(
    scene: &Scene,
    test: &Selection,
    opts: &PairOptions,
    dist_slop: f32,
    angle_slop: f32,
) -> Vec<(AtomRef, AtomRef, f32)> {
    let max_d = 3.2 + dist_slop;
    let search = Search::new(scene, test, opts, max_d);
    let min_h_angle = (120.0 - angle_slop).to_radians();
    let min_heavy_angle = (90.0 - angle_slop).to_radians();
    let angle = |x: Vec3, at: Vec3, y: Vec3| (x - at).angle_between(y - at);
    // Geometry check with `d` donating to `a`.
    let accepts = |d: &Atom, a: &Atom| -> bool {
        let (sd, sa) = (search.structure(d.r.0), search.structure(a.r.0));
        let (md, ma) = (
            scene.get(d.r.0).expect("model"),
            scene.get(a.r.0).expect("model"),
        );
        if !hbond_roles(sd, d.r.1 as usize).0 || !hbond_roles(sa, a.r.1 as usize).1 {
            return false;
        }
        let td = &search.topo[&d.r.0];
        let ta = &search.topo[&a.r.0];
        let hydrogens: Vec<u32> = td.neighbors[d.r.1 as usize]
            .iter()
            .copied()
            .filter(|&n| sd.atoms.element[n as usize] == Element::H)
            .collect();
        let donor_ok = if hydrogens.is_empty() {
            td.neighbors[d.r.1 as usize]
                .iter()
                .all(|&n| angle(md.scene_coord(n as usize), d.p, a.p) >= min_heavy_angle)
        } else {
            hydrogens
                .iter()
                .any(|&h| angle(d.p, md.scene_coord(h as usize), a.p) >= min_h_angle)
        };
        donor_ok
            && ta.neighbors[a.r.1 as usize].iter().all(|&n| {
                sa.atoms.element[n as usize] == Element::H
                    || angle(ma.scene_coord(n as usize), a.p, d.p) >= min_heavy_angle
            })
    };
    let mut found: Vec<(AtomRef, AtomRef, f32)> = search
        .pairs(opts, max_d, 3)
        .into_par_iter()
        .filter_map(|(i, j, d)| {
            let (x, y) = (&search.atoms[i as usize], &search.atoms[j as usize]);
            let (sx, sy) = (search.structure(x.r.0), search.structure(y.r.0));
            if !polar(sx, x.r.1) || !polar(sy, y.r.1) {
                return None;
            }
            if accepts(x, y) {
                Some((x.r, y.r, d))
            } else if accepts(y, x) {
                Some((y.r, x.r, d))
            } else {
                None
            }
        })
        .collect();
    found.sort_by(|a, b| a.2.total_cmp(&b.2));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_by_name() {
        let mut b = crate::structure::StructureBuilder::new("x");
        let atom = |res: &'static str, num: i32, name: &'static str, el: Element| {
            crate::structure::AtomRecord {
                chain_id: "A",
                residue_name: res,
                residue_number: num,
                insertion: b' ',
                atom_name: name,
                element: el,
                coord: Vec3::new(num as f32 * 4.0, 0.0, 0.0),
                bfactor: 0.0,
                occupancy: 1.0,
                hetero: false,
            }
        };
        // Each residue: a CA (so it counts as protein), then the tested atom.
        for (k, (res, name, el)) in [
            ("ALA", "N", Element::N),
            ("ALA", "O", Element::O),
            ("SER", "OG", Element::O),
            ("PRO", "N", Element::N),
            ("LYS", "NZ", Element::N),
        ]
        .into_iter()
        .enumerate()
        {
            b.add_atom(atom(res, k as i32 + 1, "CA", Element::C));
            b.add_atom(atom(res, k as i32 + 1, name, el));
        }
        let st = b.finish();
        let roles: Vec<(bool, bool)> = (0..5).map(|k| hbond_roles(&st, 2 * k + 1)).collect();
        assert_eq!(
            roles,
            vec![
                (true, false),
                (false, true),
                (true, true),
                (false, false),
                (true, false)
            ]
        );
    }
}
