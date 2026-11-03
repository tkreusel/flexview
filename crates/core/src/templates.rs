//! Heavy-atom bonds of standard residues, as in the PDB Chemical Component
//! Dictionary (Kekulé bond orders for aromatic rings). Used for bonding by
//! atom name, which does not depend on geometry (ChimeraX does the same).
//!
//! Format: space-separated bonds, `-` single, `=` double.

const BACKBONE: &str = "N-CA CA-C C=O C-OXT";
const CB: &str = "CA-CB";

/// Side chain (and CB) bonds by residue name, without the backbone.
fn amino_acid(name: &str) -> Option<&'static str> {
    Some(match name {
        "GLY" => "",
        "ALA" => CB,
        "ARG" | "ARN" => "CA-CB CB-CG CG-CD CD-NE NE-CZ CZ-NH1 CZ=NH2",
        "ASN" => "CA-CB CB-CG CG=OD1 CG-ND2",
        "ASP" | "ASH" => "CA-CB CB-CG CG=OD1 CG-OD2",
        "CYS" | "CYX" | "CYM" => "CA-CB CB-SG",
        "GLN" => "CA-CB CB-CG CG-CD CD=OE1 CD-NE2",
        "GLU" | "GLH" => "CA-CB CB-CG CG-CD CD=OE1 CD-OE2",
        "HIS" | "HID" | "HIE" | "HIP" | "HSD" | "HSE" | "HSP" => {
            "CA-CB CB-CG CG-ND1 CG=CD2 ND1=CE1 CE1-NE2 NE2-CD2"
        }
        "ILE" => "CA-CB CB-CG1 CB-CG2 CG1-CD1",
        "LEU" => "CA-CB CB-CG CG-CD1 CG-CD2",
        "LYS" | "LYN" => "CA-CB CB-CG CG-CD CD-CE CE-NZ",
        "MET" => "CA-CB CB-CG CG-SD SD-CE",
        "MSE" => "CA-CB CB-CG CG-SE SE-CE",
        "PHE" => "CA-CB CB-CG CG=CD1 CG-CD2 CD1-CE1 CD2=CE2 CE1=CZ CE2-CZ",
        "PRO" => "CA-CB CB-CG CG-CD CD-N",
        "SER" => "CA-CB CB-OG",
        "THR" => "CA-CB CB-OG1 CB-CG2",
        "TRP" => {
            "CA-CB CB-CG CG=CD1 CG-CD2 CD1-NE1 NE1-CE2 CD2=CE2 CD2-CE3 CE2-CZ2 CE3=CZ3 \
             CZ2=CH2 CZ3-CH2"
        }
        "TYR" => "CA-CB CB-CG CG=CD1 CG-CD2 CD1-CE1 CD2=CE2 CE1=CZ CE2-CZ CZ-OH",
        "VAL" => "CA-CB CB-CG1 CB-CG2",
        "SEC" => "CA-CB CB-SE",
        _ => return None,
    })
}

const SUGAR_PHOSPHATE: &str = "OP3-P P=OP1 P-OP2 P-O5' O5'-C5' C5'-C4' C4'-O4' C4'-C3' \
    C3'-O3' C3'-C2' C2'-C1' C1'-O4'";
const ADENINE: &str = "C1'-N9 N9-C8 N9-C4 C8=N7 N7-C5 C5-C6 C5=C4 C6-N6 C6=N1 N1-C2 C2=N3 N3-C4";
const GUANINE: &str =
    "C1'-N9 N9-C8 N9-C4 C8=N7 N7-C5 C5-C6 C5=C4 C6=O6 C6-N1 N1-C2 C2-N2 C2=N3 N3-C4";
const CYTOSINE: &str = "C1'-N1 N1-C2 N1-C6 C2=O2 C2-N3 N3=C4 C4-N4 C4-C5 C5=C6";
const URACIL: &str = "C1'-N1 N1-C2 N1-C6 C2=O2 C2-N3 N3-C4 C4=O4 C4-C5 C5=C6";
const THYMINE: &str = "C1'-N1 N1-C2 N1-C6 C2=O2 C2-N3 N3-C4 C4=O4 C4-C5 C5=C6 C5-C7";

/// (sugar-phosphate, base, ribose 2'-OH) for nucleotides.
fn nucleotide(name: &str) -> Option<(&'static str, bool)> {
    Some(match name {
        "A" => (ADENINE, true),
        "G" => (GUANINE, true),
        "C" => (CYTOSINE, true),
        "U" => (URACIL, true),
        "DA" => (ADENINE, false),
        "DG" => (GUANINE, false),
        "DC" => (CYTOSINE, false),
        "DT" => (THYMINE, false),
        "DU" => (URACIL, false),
        _ => return None,
    })
}

/// Bonds of a standard residue as (atom name, atom name, order), or `None`
/// for residues without a template (ligands, modified residues).
pub fn template(residue_name: &str) -> Option<Vec<(&'static str, &'static str, u8)>> {
    let upper = residue_name.to_ascii_uppercase();
    let mut text: Vec<&'static str> = Vec::new();
    if let Some(side) = amino_acid(&upper) {
        text.push(BACKBONE);
        text.push(side);
    } else if let Some((base, ribose)) = nucleotide(&upper) {
        text.push(SUGAR_PHOSPHATE);
        text.push(base);
        if ribose {
            text.push("C2'-O2'");
        }
    } else {
        return None;
    }
    let mut bonds = Vec::new();
    for bond in text.iter().flat_map(|t| t.split_whitespace()) {
        let (sep, order) = if bond.contains('=') {
            ('=', 2)
        } else {
            ('-', 1)
        };
        let (a, b) = bond.split_once(sep).expect("template bond");
        bonds.push((a, b, order));
    }
    Some(bonds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_parse() {
        let phe = template("PHE").unwrap();
        assert_eq!(phe.len(), 4 + 8);
        assert_eq!(phe.iter().filter(|b| b.2 == 2).count(), 1 + 3); // C=O + ring
        assert!(template("gly").unwrap().iter().all(|b| b.0 != "CB"));
        let rna = template("A").unwrap();
        assert!(rna.iter().any(|b| b.1 == "O2'"));
        assert!(!template("DA").unwrap().iter().any(|b| b.1 == "O2'"));
        assert!(template("HEM").is_none());
        // Proline closes its ring on N.
        assert!(template("PRO").unwrap().contains(&("CD", "N", 1)));
    }
}
