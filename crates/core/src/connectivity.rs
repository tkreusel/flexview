//! Distance-based covalent bond detection.
//!
//! Two atoms are bonded when their distance is below the sum of covalent radii
//! plus [`TOLERANCE`]. Metals are never bonded this way and hydrogens never to
//! each other. Uses a uniform spatial hash so the cost is linear in atom count.
//!
//! ChimeraX instead uses residue templates (CCD) for standard residues and
//! falls back to distances; templates are on the roadmap. For design models
//! with sane geometry the distance rule gives the same result.

use std::collections::HashMap;

use crate::element::Element;
use crate::structure::Atoms;

pub const TOLERANCE: f32 = 0.4;
const MIN_DISTANCE: f32 = 0.4;

pub fn compute_bonds(atoms: &Atoms) -> Vec<[u32; 2]> {
    let n = atoms.len();
    let radius = |i: usize| atoms.element[i].data().covalent_radius;
    let bondable = |i: usize| !atoms.element[i].data().metal;

    let max_r = (0..n)
        .filter(|&i| bondable(i))
        .map(radius)
        .fold(0.0f32, f32::max);
    let cell = (2.0 * max_r + TOLERANCE).max(1.0);
    let key = |i: usize| {
        let p = atoms.coord[i] / cell;
        (p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32)
    };

    let mut grid: HashMap<(i32, i32, i32), Vec<u32>> = HashMap::new();
    for i in (0..n).filter(|&i| bondable(i)) {
        grid.entry(key(i)).or_default().push(i as u32);
    }

    let mut bonds = Vec::new();
    for i in (0..n).filter(|&i| bondable(i)) {
        let (kx, ky, kz) = key(i);
        let pi = atoms.coord[i];
        let ri = radius(i);
        let hi = atoms.element[i] == Element::H;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let Some(cell_atoms) = grid.get(&(kx + dx, ky + dy, kz + dz)) else {
                        continue;
                    };
                    for &j in cell_atoms {
                        let j = j as usize;
                        if j <= i || (hi && atoms.element[j] == Element::H) {
                            continue;
                        }
                        let max = ri + radius(j) + TOLERANCE;
                        let d2 = pi.distance_squared(atoms.coord[j]);
                        if d2 <= max * max && d2 >= MIN_DISTANCE * MIN_DISTANCE {
                            bonds.push([i as u32, j as u32]);
                        }
                    }
                }
            }
        }
    }
    bonds.sort_unstable();
    bonds
}
