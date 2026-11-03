//! Residue-name knowledge: one-letter codes and classification.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResidueKind {
    Protein,
    Nucleic,
    Water,
    /// Ligands, ions, anything else.
    Other,
}

impl ResidueKind {
    pub fn is_polymer(self) -> bool {
        matches!(self, ResidueKind::Protein | ResidueKind::Nucleic)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum SecStruct {
    #[default]
    Coil,
    Helix,
    Strand,
}

/// One-letter code of an amino acid residue name, including common modified
/// residues and force-field protonation variants.
pub fn amino_acid_letter(name: &str) -> Option<u8> {
    Some(match name.to_ascii_uppercase().as_str() {
        "ALA" => b'A',
        "ARG" => b'R',
        "ASN" => b'N',
        "ASP" | "ASH" => b'D',
        "CYS" | "CYX" | "CYM" => b'C',
        "GLN" => b'Q',
        "GLU" | "GLH" => b'E',
        "GLY" => b'G',
        "HIS" | "HID" | "HIE" | "HIP" | "HSD" | "HSE" | "HSP" => b'H',
        "ILE" => b'I',
        "LEU" => b'L',
        "LYS" | "LYN" => b'K',
        "MET" | "MSE" => b'M',
        "PHE" => b'F',
        "PRO" => b'P',
        "SER" | "SEP" => b'S',
        "THR" | "TPO" => b'T',
        "TRP" => b'W',
        "TYR" | "PTR" => b'Y',
        "VAL" => b'V',
        "SEC" => b'U',
        "PYL" => b'O',
        "UNK" => b'X',
        _ => return None,
    })
}

/// One-letter code of a nucleotide residue name (RNA and DNA).
pub fn nucleotide_letter(name: &str) -> Option<u8> {
    Some(match name.to_ascii_uppercase().as_str() {
        "A" | "DA" | "ADE" => b'A',
        "C" | "DC" | "CYT" => b'C',
        "G" | "DG" | "GUA" => b'G',
        "U" | "DU" | "URA" => b'U',
        "T" | "DT" | "THY" => b'T',
        "N" | "DN" => b'N',
        _ => return None,
    })
}

pub fn is_water(name: &str) -> bool {
    matches!(
        name.to_ascii_uppercase().as_str(),
        "HOH" | "WAT" | "H2O" | "DOD" | "SOL" | "TIP3"
    )
}

/// Atom names of the protein backbone (used by the `backbone` specifier).
pub fn is_protein_backbone_atom(name: &str) -> bool {
    matches!(name, "N" | "CA" | "C" | "O" | "OXT" | "H" | "HA")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters() {
        assert_eq!(amino_acid_letter("mse"), Some(b'M'));
        assert_eq!(amino_acid_letter("HOH"), None);
        assert_eq!(nucleotide_letter("DT"), Some(b'T'));
        assert!(is_water("HOH"));
    }
}
