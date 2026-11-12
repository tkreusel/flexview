//! flexcraft `DesignData` saved as `.npz` (`np.savez_compressed(path, **data)`).
//!
//! Per residue: `aa` (AlphaFold order `ARNDCQEGHILKMFPSTWYV`, 20 = unknown;
//! or `aa_profile`, whose argmax is used), `atom_positions` (atom14, or
//! atom37), `atom_mask`, `mask`, `residue_index`, `chain_index`,
//! `batch_index`, `tie_index`, `plddt`. Only `atom_positions` is required.
//!
//! One file can hold several designs, which become separate models:
//! - with a leading design axis (`atom_positions` of shape B × N × 14 × 3);
//! - stacked along the residue axis, as the Bindome set is. Designs are
//!   then split where `batch_index` changes, where `chain_index` goes back
//!   down (chain 0 after chain 1), or where `tie_index` or `residue_index`
//!   restarts within a chain. A tied homo-oligomer (`tie_homomer`) restarts
//!   `tie_index` only at a chain change, so it stays one design.
//!
//! Chains are named A, B, … by `chain_index` and residues numbered by
//! `residue_index`, as flexcraft's `save_pdb` writes them. `plddt` goes to
//! the B-factor as stored (flexcraft predictions store 0–1).

use flexview_core::glam::Vec3;
use flexview_core::{AtomRecord, Element, StructureBuilder};

use crate::npz::Npz;
use crate::{IoError, Parsed};

const RESIDUE_NAMES: [&str; 21] = [
    "ALA", "ARG", "ASN", "ASP", "CYS", "GLN", "GLU", "GLY", "HIS", "ILE", "LEU", "LYS", "MET",
    "PHE", "PRO", "SER", "THR", "TRP", "TYR", "VAL", "UNK",
];

/// AlphaFold atom14 names per residue type (AF2 order); unknown residues
/// (and masked designs) use the backbone and CB.
const ATOM14: [&str; 21] = [
    "N CA C O CB",
    "N CA C O CB CG CD NE CZ NH1 NH2",
    "N CA C O CB CG OD1 ND2",
    "N CA C O CB CG OD1 OD2",
    "N CA C O CB SG",
    "N CA C O CB CG CD OE1 NE2",
    "N CA C O CB CG CD OE1 OE2",
    "N CA C O",
    "N CA C O CB CG ND1 CD2 CE1 NE2",
    "N CA C O CB CG1 CG2 CD1",
    "N CA C O CB CG CD1 CD2",
    "N CA C O CB CG CD CE NZ",
    "N CA C O CB CG SD CE",
    "N CA C O CB CG CD1 CD2 CE1 CE2 CZ",
    "N CA C O CB CG CD",
    "N CA C O CB OG",
    "N CA C O CB OG1 CG2",
    "N CA C O CB CG CD1 CD2 NE1 CE2 CE3 CZ2 CZ3 CH2",
    "N CA C O CB CG CD1 CD2 CE1 CE2 CZ OH",
    "N CA C O CB CG1 CG2",
    "N CA C O CB",
];

/// AlphaFold atom37 order.
const ATOM37: [&str; 37] = [
    "N", "CA", "C", "CB", "O", "CG", "CG1", "CG2", "OG", "OG1", "SG", "CD", "CD1", "CD2", "ND1",
    "ND2", "OD1", "OD2", "SD", "CE", "CE1", "CE2", "CE3", "NE", "NE1", "NE2", "OE1", "OE2", "CH2",
    "NH1", "NH2", "OH", "CZ", "CZ2", "CZ3", "NZ", "OXT",
];

/// Chain IDs of flexcraft's PDB writer.
const CHAIN_IDS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// Whether an `.npz` holds DesignData (has `atom_positions`).
pub fn is_designdata(npz: &Npz) -> bool {
    npz.contains("atom_positions")
}

fn bad(msg: String) -> IoError {
    IoError::Parse { line: 0, msg }
}

pub fn parse(bytes: Vec<u8>, name: &str) -> Result<Parsed, IoError> {
    let npz = Npz::new(bytes)?;
    let Some(pos) = npz.array("atom_positions")? else {
        let arrays: Vec<&str> = npz.names().collect();
        return Err(bad(format!(
            "not a DesignData file: no atom_positions (arrays: {})",
            arrays.join(", ")
        )));
    };
    // (B,) N, A, 3
    let (designs, n, per) = match pos.shape.as_slice() {
        [n, a, 3] => (1, *n, *a),
        [b, n, a, 3] => (*b, *n, *a),
        s => {
            return Err(bad(format!(
                "atom_positions has shape {s:?}; expected (N, 14, 3)"
            )));
        }
    };
    let names: &[&str] = match per {
        14 => &[],
        37 => &ATOM37,
        a => {
            return Err(bad(format!(
                "{a} atoms per residue; expected atom14 or atom37"
            )));
        }
    };
    let total = designs * n;
    let coords = pos.to_f32();

    // A per-residue array: one value per residue, per residue of one design
    // (repeated for each design), or `per_item` values per residue.
    let per_residue = |key: &str, per_item: usize| -> Result<Option<Vec<f32>>, IoError> {
        let Some(a) = npz.array(key)? else {
            return Ok(None);
        };
        let v = a.to_f32();
        if v.len() == total * per_item {
            Ok(Some(v))
        } else if designs > 1 && v.len() == n * per_item {
            Ok(Some(v.repeat(designs)))
        } else {
            Err(bad(format!(
                "{key} has {} values for {total} residues",
                v.len()
            )))
        }
    };
    let ints = |key: &str| -> Result<Option<Vec<i64>>, IoError> {
        Ok(per_residue(key, 1)?.map(|v| v.into_iter().map(|x| x as i64).collect()))
    };
    let aa: Vec<usize> = match ints("aa")? {
        Some(v) => v.into_iter().map(|x| x.clamp(0, 20) as usize).collect(),
        None => match per_residue("aa_profile", 20)? {
            Some(p) => p
                .chunks_exact(20)
                .map(|row| {
                    (0..20)
                        .max_by(|&a, &b| row[a].total_cmp(&row[b]))
                        .unwrap_or(20)
                })
                .collect(),
            None => vec![20; total],
        },
    };
    let atom_mask = per_residue("atom_mask", per)?;
    let mask = per_residue("mask", 1)?;
    let residue_index = ints("residue_index")?;
    let chain_index = ints("chain_index")?.unwrap_or_else(|| vec![0; total]);
    let batch_index = ints("batch_index")?.unwrap_or_else(|| vec![0; total]);
    let tie_index = ints("tie_index")?;
    let plddt = per_residue("plddt", 1)?;

    // Where each design starts.
    let starts: Vec<usize> = if designs > 1 {
        (0..designs).map(|d| d * n).collect()
    } else {
        let restarts = |v: &Option<Vec<i64>>, i: usize| v.as_ref().is_some_and(|v| v[i] < v[i - 1]);
        std::iter::once(0)
            .chain((1..total).filter(|&i| {
                batch_index[i] != batch_index[i - 1]
                    || chain_index[i] < chain_index[i - 1]
                    || (chain_index[i] == chain_index[i - 1]
                        && (restarts(&tie_index, i) || restarts(&residue_index, i)))
            }))
            .collect()
    };

    let mut builders = Vec::with_capacity(starts.len());
    for (k, &start) in starts.iter().enumerate() {
        let end = starts.get(k + 1).copied().unwrap_or(total);
        let mut b = StructureBuilder::new(name);
        for i in start..end {
            if mask.as_ref().is_some_and(|m| m[i] < 0.5) {
                continue;
            }
            let chain = chain_index[i].max(0) as usize;
            let chain_id = match CHAIN_IDS.get(chain) {
                Some(c) => (*c as char).to_string(),
                None => chain.to_string(),
            };
            let residue_name = RESIDUE_NAMES[aa[i]];
            let atom14: Vec<&str> = ATOM14[aa[i]].split(' ').collect();
            for j in 0..per {
                let atom_name = if per == 14 {
                    match atom14.get(j) {
                        Some(a) => *a,
                        None => continue,
                    }
                } else {
                    names[j]
                };
                let at = (i * per + j) * 3;
                let p = Vec3::new(coords[at], coords[at + 1], coords[at + 2]);
                let present = match &atom_mask {
                    Some(m) => m[i * per + j] > 0.5,
                    // No mask: the atoms of the residue type that were placed.
                    None => p != Vec3::ZERO,
                };
                if !present {
                    continue;
                }
                b.add_atom(AtomRecord {
                    chain_id: &chain_id,
                    residue_name,
                    residue_number: residue_index.as_ref().map_or((i - start) as i64, |r| r[i])
                        as i32,
                    insertion: b' ',
                    atom_name,
                    element: Element::from_symbol(&atom_name[..1]),
                    coord: p,
                    bfactor: plddt.as_ref().map_or(0.0, |v| v[i]),
                    occupancy: 1.0,
                    hetero: false,
                });
            }
        }
        builders.push(b);
    }
    let n_designs = builders.len();
    Parsed::from_builders(builders, Vec::new()).map_err(|e| match e {
        IoError::NoAtoms => bad(format!(
            "no atoms: every residue of the {n_designs} design(s) is masked"
        )),
        e => e,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_line_up() {
        const AF2_CODE: &[u8; 20] = b"ARNDCQEGHILKMFPSTWYV";
        for (k, three) in RESIDUE_NAMES.iter().take(20).enumerate() {
            assert_eq!(
                flexview_core::residue::amino_acid_letter(three),
                Some(AF2_CODE[k]),
                "{three}"
            );
            let atoms: Vec<&str> = ATOM14[k].split(' ').collect();
            assert!(atoms.len() <= 14 && atoms[..4] == ["N", "CA", "C", "O"]);
            assert!(atoms.iter().all(|a| ATOM37.contains(a)), "{three}");
        }
    }
}
