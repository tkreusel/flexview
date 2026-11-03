//! Covalent bonds: residue templates for standard residues, distances for
//! everything else, plus explicit bonds from the file (CONECT).
//!
//! * Standard residues ([`crate::templates`]): heavy-atom bonds and orders
//!   by atom name, whatever the geometry (as ChimeraX does with CCD
//!   templates); each hydrogen bonds to the nearest heavy atom of its
//!   residue.
//! * All other pairs (links between residues such as peptide and disulfide
//!   bonds, ligands, atoms with non-standard names) bond when closer than
//!   the sum of covalent radii plus [`TOLERANCE`]. Metals never bond by
//!   distance and hydrogens never to each other.
//!
//! Linear in the number of atoms (uniform grid, no hashing).

use std::collections::HashMap;

use rayon::prelude::*;

use crate::element::Element;
use crate::grid::Grid;
use crate::name::Name;
use crate::structure::Structure;
use crate::templates::template;

type Template = Vec<(&'static str, &'static str, u8)>;

pub const TOLERANCE: f32 = 0.4;
const MIN_DISTANCE: f32 = 0.4;
/// Template bonds longer than this are treated as missing atoms, not bonds.
const MAX_TEMPLATE_BOND: f32 = 3.0;
/// Farthest a hydrogen may be from the heavy atom it is attached to.
const MAX_H_BOND: f32 = 1.4;

/// Bonds (`a < b`, sorted) and their orders (1 single, 2 double).
pub fn compute_bonds(s: &Structure, explicit: &[[u32; 2]]) -> (Vec<[u32; 2]>, Vec<u8>) {
    let atoms = &s.atoms;
    let n = atoms.len();
    let mut found: Vec<([u32; 2], u8)> = Vec::with_capacity(n + n / 8);
    let push = |found: &mut Vec<([u32; 2], u8)>, a: usize, b: usize, order: u8| {
        if a != b {
            found.push(([a.min(b) as u32, a.max(b) as u32], order));
        }
    };

    // Atoms bonded by template: their intra-residue bonds come only from it.
    let mut templated = vec![false; n];
    // Templates parsed once per residue name.
    let mut cache: HashMap<Name, Option<Template>> = HashMap::new();
    for r in 0..s.residues.len() {
        let name = s.residues.name[r];
        let Some(bonds) = cache.entry(name).or_insert_with(|| template(name.as_str())) else {
            continue;
        };
        let range = s.residues.atoms(r);
        let find = |name: &str| range.clone().find(|&a| atoms.name[a] == name);
        for &(na, nb, order) in bonds.iter() {
            if let (Some(a), Some(b)) = (find(na), find(nb)) {
                templated[a] = true;
                templated[b] = true;
                if atoms.coord[a].distance(atoms.coord[b]) <= MAX_TEMPLATE_BOND {
                    push(&mut found, a, b, order);
                }
            }
        }
        // Hydrogens: nearest heavy atom of the residue.
        for h in range.clone().filter(|&a| atoms.element[a].is_hydrogen()) {
            templated[h] = true;
            let nearest = range
                .clone()
                .filter(|&a| !atoms.element[a].is_hydrogen())
                .map(|a| (a, atoms.coord[a].distance_squared(atoms.coord[h])))
                .min_by(|x, y| x.1.total_cmp(&y.1));
            if let Some((a, d2)) = nearest {
                if d2 <= MAX_H_BOND * MAX_H_BOND {
                    push(&mut found, a, h, 1);
                }
            }
        }
    }

    // Distances for everything the templates do not decide.
    let radius = |i: usize| atoms.element[i].data().covalent_radius;
    let bondable: Vec<usize> = (0..n).filter(|&i| !atoms.element[i].data().metal).collect();
    let max_r = bondable.iter().map(|&i| radius(i)).fold(0.0f32, f32::max);
    let max_d2 = (2.0 * max_r + TOLERANCE).powi(2);
    let points: Vec<_> = bondable.iter().map(|&i| atoms.coord[i]).collect();
    let grid = Grid::new(&points, (2.0 * max_r + TOLERANCE).max(1.0));
    // In parallel over atoms; each atom finds its partners with a higher
    // index, so every pair is seen once.
    let by_distance: Vec<[u32; 2]> = (0..bondable.len())
        .into_par_iter()
        .fold(Vec::new, |mut out, k| {
            let i = bondable[k];
            let pi = points[k];
            let ri = radius(i);
            let hi = atoms.element[i] == Element::H;
            grid.for_near(pi, |kj| {
                // Cheap rejections first: index order and the largest
                // possible bond length.
                if kj <= k || pi.distance_squared(points[kj]) > max_d2 {
                    return;
                }
                let j = bondable[kj];
                if hi && atoms.element[j] == Element::H {
                    return;
                }
                let same_residue = atoms.residue[i] == atoms.residue[j];
                if (same_residue && templated[i] && templated[j])
                    || (hi && templated[i])
                    || (atoms.element[j] == Element::H && templated[j])
                {
                    return;
                }
                let max = ri + radius(j) + TOLERANCE;
                let d2 = pi.distance_squared(points[kj]);
                if d2 <= max * max && d2 >= MIN_DISTANCE * MIN_DISTANCE {
                    out.push([i.min(j) as u32, i.max(j) as u32]);
                }
            });
            out
        })
        .reduce(Vec::new, |mut a, mut b| {
            a.append(&mut b);
            a
        });
    found.extend(by_distance.into_iter().map(|p| (p, 1)));

    for &[a, b] in explicit {
        if (a as usize) < n && (b as usize) < n {
            push(&mut found, a as usize, b as usize, 1);
        }
    }

    // Sort and merge duplicates, keeping the highest order.
    found.sort_unstable_by(|x, y| x.0.cmp(&y.0).then(y.1.cmp(&x.1)));
    found.dedup_by_key(|x| x.0);
    found.into_iter().unzip()
}
