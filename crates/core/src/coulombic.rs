//! Coulombic potential on molecular surfaces (ChimeraX `coulombic`) and the
//! Kyte–Doolittle hydrophobicity scale.
//!
//! Potential (kcal/mol·e) at a point: 332 Σ qᵢ / (ε rᵢ), with a
//! distance-dependent dielectric ε = 4r by default, as ChimeraX. Charges
//! here are a simple set for pH 7 on heavy atoms (charged side chains,
//! chain termini, nucleic acid phosphates, common ions) rather than
//! ChimeraX's full AMBER charges after adding hydrogens: the potential's
//! sign and large patches match, fine detail does not.

use glam::Vec3;
use rayon::prelude::*;

use crate::element::Element;
use crate::residue::ResidueKind;
use crate::structure::Structure;

/// Kyte & Doolittle (1982) hydropathy of an amino acid.
pub fn kd_hydrophobicity(residue: &str) -> Option<f32> {
    Some(match residue.to_ascii_uppercase().as_str() {
        "ILE" => 4.5,
        "VAL" => 4.2,
        "LEU" => 3.8,
        "PHE" => 2.8,
        "CYS" | "CYX" => 2.5,
        "MET" | "MSE" => 1.9,
        "ALA" => 1.8,
        "GLY" => -0.4,
        "THR" => -0.7,
        "SER" => -0.8,
        "TRP" => -0.9,
        "TYR" => -1.3,
        "PRO" => -1.6,
        "HIS" | "HID" | "HIE" | "HIP" => -3.2,
        "GLU" | "GLN" | "ASP" | "ASN" => -3.5,
        "LYS" => -3.9,
        "ARG" => -4.5,
        _ => return None,
    })
}

/// Partial charges (atom index, charge) of a structure, pH 7.
pub fn charges(st: &Structure) -> Vec<(u32, f32)> {
    let mut out = Vec::new();
    for c in 0..st.chains.len() {
        let residues: Vec<usize> = st.chains.residues(c).collect();
        let protein: Vec<usize> = residues
            .iter()
            .copied()
            .filter(|&r| st.residues.kind[r] == ResidueKind::Protein)
            .collect();
        for &r in &residues {
            let res = st.residues.name[r].as_str().to_ascii_uppercase();
            for a in st.residues.atoms(r) {
                let name = st.atoms.name[a].as_str().to_ascii_uppercase();
                let q = match st.residues.kind[r] {
                    ResidueKind::Protein => match (res.as_str(), name.as_str()) {
                        ("ASP", "OD1" | "OD2") | ("GLU", "OE1" | "OE2") => -0.5,
                        ("LYS", "NZ") => 1.0,
                        ("ARG", "NE" | "NH1" | "NH2") => 1.0 / 3.0,
                        ("HIP", "ND1" | "NE2") => 0.5,
                        _ => 0.0,
                    },
                    ResidueKind::Nucleic => match name.as_str() {
                        "OP1" | "OP2" | "O1P" | "O2P" => -0.5,
                        _ => 0.0,
                    },
                    _ => match st.atoms.element[a] {
                        e if e == Element::from_symbol("Na") || e == Element::from_symbol("K") => {
                            1.0
                        }
                        e if ["Mg", "Ca", "Zn", "Mn", "Fe", "Co", "Ni", "Cu"]
                            .iter()
                            .any(|s| e == Element::from_symbol(s))
                            && st.residues.atoms(r).len() == 1 =>
                        {
                            2.0
                        }
                        e if e == Element::from_symbol("Cl") && st.residues.atoms(r).len() == 1 => {
                            -1.0
                        }
                        _ => 0.0,
                    },
                };
                if q != 0.0 {
                    out.push((a as u32, q));
                }
            }
        }
        // Termini of each protein chain: NH3+ and COO-.
        if let (Some(&first), Some(&last)) = (protein.first(), protein.last()) {
            if let Some(n) = st.residues.atoms(first).find(|&a| st.atoms.name[a] == "N") {
                out.push((n as u32, 1.0));
            }
            let ends: Vec<usize> = st
                .residues
                .atoms(last)
                .filter(|&a| matches!(st.atoms.name[a].as_str(), "O" | "OXT"))
                .collect();
            for a in &ends {
                out.push((*a as u32, -1.0 / ends.len() as f32));
            }
        }
    }
    out
}

/// Potential at each point from charges (position, charge).
pub fn potential(
    points: &[Vec3],
    charges: &[(Vec3, f32)],
    dist_dep: bool,
    dielectric: f32,
) -> Vec<f32> {
    points
        .par_iter()
        .map(|&p| {
            charges
                .iter()
                .map(|&(c, q)| {
                    let r = p.distance(c).max(0.5);
                    let eps = if dist_dep { dielectric * r } else { dielectric };
                    332.0 * q / (eps * r)
                })
                .sum()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_and_potential() {
        assert_eq!(kd_hydrophobicity("ile"), Some(4.5));
        assert_eq!(kd_hydrophobicity("ARG"), Some(-4.5));
        assert_eq!(kd_hydrophobicity("HOH"), None);
        // One +1 charge at 5 Å with ε = 4r: 332 / (4 · 25) = 3.32.
        let v = potential(&[Vec3::new(5.0, 0.0, 0.0)], &[(Vec3::ZERO, 1.0)], true, 4.0);
        assert!((v[0] - 3.32).abs() < 1e-4);
        let v = potential(
            &[Vec3::new(5.0, 0.0, 0.0)],
            &[(Vec3::ZERO, -1.0)],
            false,
            4.0,
        );
        assert!((v[0] + 16.6).abs() < 1e-3);
    }
}
