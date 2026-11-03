//! PDB format reader (fixed columns).
//!
//! Reads ATOM/HETATM, HELIX, SHEET, MODEL/ENDMDL. Only the first MODEL is
//! read. For alternate locations the first alt-loc character seen is kept.
//! Not handled yet: hybrid-36 numbering (>9999 residues / >99999 atoms),
//! CONECT records (bonds come from distances).

use flexview_core::glam::Vec3;
use flexview_core::{AtomRecord, Element, SecStruct, StructureBuilder};

use crate::{IoError, Parsed};

fn col(line: &str, start: usize, end: usize) -> &str {
    let end = end.min(line.len());
    if start >= end {
        ""
    } else {
        line.get(start..end).unwrap_or("")
    }
}

pub fn parse(text: &str, name: &str) -> Result<Parsed, IoError> {
    let mut b = StructureBuilder::new(name);
    let mut warnings = Vec::new();
    let mut alt_keep: Option<u8> = None;
    let mut models_seen = 0;

    for (lineno, line) in text.lines().enumerate() {
        let record = col(line, 0, 6);
        match record {
            "MODEL " | "MODEL" => {
                models_seen += 1;
                if models_seen > 1 {
                    warnings.push("only the first MODEL was read".to_string());
                    break;
                }
            }
            "ATOM  " | "HETATM" | "ATOM" => {
                if line.len() < 54 {
                    return Err(IoError::Parse {
                        line: lineno + 1,
                        msg: "ATOM/HETATM record shorter than 54 columns".into(),
                    });
                }
                let alt = line.as_bytes()[16];
                if alt != b' ' {
                    match alt_keep {
                        None => alt_keep = Some(alt),
                        Some(k) if k != alt => continue,
                        _ => {}
                    }
                }
                let num = |s: &str, what: &str| -> Result<f32, IoError> {
                    s.trim().parse().map_err(|_| IoError::Parse {
                        line: lineno + 1,
                        msg: format!("bad {what} \"{}\"", s.trim()),
                    })
                };
                let x = num(col(line, 30, 38), "x coordinate")?;
                let y = num(col(line, 38, 46), "y coordinate")?;
                let z = num(col(line, 46, 54), "z coordinate")?;
                let occupancy = col(line, 54, 60).trim().parse().unwrap_or(1.0);
                let bfactor = col(line, 60, 66).trim().parse().unwrap_or(0.0);
                let raw_name = col(line, 12, 16);
                let atom_name = raw_name.trim();
                let element = element_of(col(line, 76, 78), raw_name);
                let residue_number: i32 =
                    col(line, 22, 26)
                        .trim()
                        .parse()
                        .map_err(|_| IoError::Parse {
                            line: lineno + 1,
                            msg: format!("bad residue number \"{}\"", col(line, 22, 26).trim()),
                        })?;
                b.add_atom(AtomRecord {
                    chain_id: col(line, 21, 22).trim(),
                    residue_name: col(line, 17, 20).trim(),
                    residue_number,
                    insertion: line.as_bytes().get(26).copied().unwrap_or(b' '),
                    atom_name,
                    element,
                    coord: Vec3::new(x, y, z),
                    bfactor,
                    occupancy,
                    hetero: record == "HETATM",
                });
            }
            "HELIX " => {
                if let (Ok(a), Ok(e)) = (
                    col(line, 21, 25).trim().parse(),
                    col(line, 33, 37).trim().parse(),
                ) {
                    b.add_ss_range(SecStruct::Helix, col(line, 19, 20).trim(), a, e);
                }
            }
            "SHEET " => {
                if let (Ok(a), Ok(e)) = (
                    col(line, 22, 26).trim().parse(),
                    col(line, 33, 37).trim().parse(),
                ) {
                    b.add_ss_range(SecStruct::Strand, col(line, 21, 22).trim(), a, e);
                }
            }
            _ => {}
        }
    }
    if b.atom_count() == 0 {
        return Err(IoError::NoAtoms);
    }
    warnings.dedup();
    Ok(Parsed {
        structure: b.finish(),
        warnings,
    })
}

/// Element from columns 77-78, falling back to the atom name: in PDB files
/// the element symbol is right-justified in columns 13-14, so " CA " is
/// carbon alpha while "CA  " is calcium.
fn element_of(element_field: &str, raw_name: &str) -> Element {
    let e = element_field.trim();
    if !e.is_empty() {
        let el = Element::from_symbol(e);
        if el != Element::UNKNOWN {
            return el;
        }
    }
    let bytes = raw_name.as_bytes();
    if bytes.len() >= 2 {
        let two = raw_name.get(0..2).unwrap_or("").trim();
        if bytes[0] != b' ' && !bytes[0].is_ascii_digit() {
            // Name starts in column 13: two-letter element if it is one.
            let el = Element::from_symbol(two);
            // Hydrogen names like "HG21" start in column 13 too.
            let hydrogen_name = matches!(two, "HA" | "HB" | "HG" | "HD" | "HE" | "HH" | "HN");
            if el != Element::UNKNOWN && two.len() == 2 && !hydrogen_name {
                return el;
            }
        }
    }
    let first_alpha = raw_name
        .trim()
        .trim_start_matches(|c: char| c.is_ascii_digit());
    first_alpha
        .get(0..1)
        .map_or(Element::UNKNOWN, Element::from_symbol)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn element_fallback() {
        assert_eq!(element_of("", " CA "), Element::C);
        assert_eq!(element_of("", "CA  "), Element(20));
        assert_eq!(element_of("", "1HB "), Element::H);
        assert_eq!(element_of("", "HG21"), Element::H);
        assert_eq!(element_of("FE", "FE  "), Element(26));
        assert_eq!(element_of(" N", " N  "), Element::N);
    }

    #[test]
    fn parses_minimal_file() {
        let text = "\
HELIX    1   1 ALA A    1  ALA A    2  1
ATOM      1  N   ALA A   1      11.104   6.134  -6.504  1.00 90.00           N
ATOM      2  CA  ALA A   1      11.639   6.071  -5.147  1.00 80.00           C
ATOM      3  C   ALA A   1      13.140   5.904  -5.193  1.00 70.00           C
ATOM      4  N   ALA A   2      13.669   5.891  -6.411  1.00 60.00           N
ATOM      5  CA  ALA A   2      15.098   5.789  -6.648  1.00 50.00           C
ATOM      6  C   ALA A   2      15.574   4.388  -6.315  1.00 40.00           C
HETATM    7 ZN    ZN A 101      20.000   5.000  -6.000  1.00 30.00          ZN
END
";
        let p = parse(text, "t").unwrap();
        let s = p.structure;
        assert_eq!(s.atoms.len(), 7);
        assert_eq!(s.residues.len(), 3);
        assert_eq!(s.atoms.bfactor[1], 80.0);
        assert!(s.ss_from_file);
        assert_eq!(s.residues.ss[0], SecStruct::Helix);
        assert!(s.atoms.hetero[6]);
        assert_eq!(s.atoms.element[6], Element(30));
        // N-CA, CA-C, C-N (peptide), N-CA, CA-C; zinc not bonded.
        assert_eq!(s.bonds.len(), 5);
    }
}
