//! PDB format reader (fixed columns).
//!
//! Reads ATOM/HETATM, HELIX, SHEET, CONECT, MODEL/ENDMDL. Every MODEL
//! becomes its own structure (HELIX/SHEET and CONECT apply to all). For
//! alternate locations the first alt-loc character seen is kept. Residue numbers and atom serials may use hybrid-36 (used by
//! large structures beyond 9999 residues / 99999 atoms).

use std::collections::HashMap;

use flexview_core::glam::{Affine3A, Vec3};
use flexview_core::symmetry::{self, Assembly, AssemblyPart, Crystal};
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
    // One builder per MODEL, with its atom serial → atom index map (CONECT).
    let mut models: Vec<(StructureBuilder, HashMap<i32, u32>)> =
        vec![(StructureBuilder::new(name), HashMap::new())];
    let warnings = Vec::new();
    let mut alt_keep: Option<u8> = None;
    let mut conect: Vec<(i32, i32)> = Vec::new();
    let mut ss_ranges: Vec<(SecStruct, String, i32, i32)> = Vec::new();
    let mut sym = SymmetryRecords::default();

    for (lineno, line) in text.lines().enumerate() {
        let record = col(line, 0, 6);
        match record {
            "MODEL " | "MODEL" => {
                if models.last().is_some_and(|(b, _)| b.atom_count() > 0) {
                    models.push((StructureBuilder::new(name), HashMap::new()));
                    alt_keep = None;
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
                let residue_number = hybrid36(col(line, 22, 26)).ok_or_else(|| IoError::Parse {
                    line: lineno + 1,
                    msg: format!("bad residue number \"{}\"", col(line, 22, 26).trim()),
                })?;
                let (b, serials) = models.last_mut().expect("a model");
                if let Some(serial) = hybrid36(col(line, 6, 11)) {
                    serials.insert(serial, b.atom_count() as u32);
                }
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
            "CONECT" => {
                if let Some(from) = hybrid36(col(line, 6, 11)) {
                    for start in [11, 16, 21, 26] {
                        if let Some(to) = hybrid36(col(line, start, start + 5)) {
                            conect.push((from, to));
                        }
                    }
                }
            }
            "REMARK" => sym.remark(line),
            "CRYST1" => sym.cryst1(line),
            "HELIX " => {
                if let (Ok(a), Ok(e)) = (
                    col(line, 21, 25).trim().parse(),
                    col(line, 33, 37).trim().parse(),
                ) {
                    ss_ranges.push((SecStruct::Helix, col(line, 19, 20).trim().into(), a, e));
                }
            }
            "SHEET " => {
                if let (Ok(a), Ok(e)) = (
                    col(line, 22, 26).trim().parse(),
                    col(line, 33, 37).trim().parse(),
                ) {
                    ss_ranges.push((SecStruct::Strand, col(line, 21, 22).trim().into(), a, e));
                }
            }
            _ => {}
        }
    }
    let builders = models
        .into_iter()
        .map(|(mut b, serials)| {
            for (ss, chain, first, last) in &ss_ranges {
                b.add_ss_range(*ss, chain, *first, *last);
            }
            for &(from, to) in &conect {
                if let (Some(&a), Some(&c)) = (serials.get(&from), serials.get(&to)) {
                    b.add_bond(a, c);
                }
            }
            b
        })
        .collect();
    let mut parsed = Parsed::from_builders(builders, warnings)?;
    let (assemblies, crystal) = sym.finish();
    for st in std::iter::once(&mut parsed.structure).chain(parsed.other_models.iter_mut()) {
        st.assemblies = assemblies.clone();
        st.crystal = crystal.clone();
    }
    Ok(parsed)
}

/// `REMARK 350` assemblies (BIOMT), `REMARK 290` crystal operators
/// (SMTRY) and `CRYST1`.
#[derive(Default)]
struct SymmetryRecords {
    assemblies: Vec<Assembly>,
    rows: Vec<[f32; 4]>,
    smtry: Vec<Affine3A>,
    smtry_rows: Vec<[f32; 4]>,
    cell: Option<[f32; 6]>,
    space_group: String,
}

impl SymmetryRecords {
    fn remark(&mut self, line: &str) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let matrix_row = |w: &[&str]| -> Option<[f32; 4]> {
            let v: Vec<f32> = w
                .get(4..8)?
                .iter()
                .map(|x| x.parse().ok())
                .collect::<Option<_>>()?;
            Some([v[0], v[1], v[2], v[3]])
        };
        match words.get(1).copied() {
            Some("350") => {
                let text = line.get(10..).unwrap_or("").trim();
                if let Some(id) = text.strip_prefix("BIOMOLECULE:") {
                    self.assemblies.push(Assembly {
                        id: id.trim().to_string(),
                        details: String::new(),
                        parts: Vec::new(),
                    });
                } else if let Some(a) = self.assemblies.last_mut() {
                    let chains = |list: &str| -> Vec<String> {
                        list.split(',')
                            .map(|c| c.trim().to_string())
                            .filter(|c| !c.is_empty())
                            .collect()
                    };
                    if let Some(list) = text.strip_prefix("APPLY THE FOLLOWING TO CHAINS:") {
                        a.parts.push(AssemblyPart {
                            chains: chains(list),
                            operators: Vec::new(),
                        });
                        self.rows.clear();
                    } else if let Some(list) = text.strip_prefix("AND CHAINS:") {
                        if let Some(p) = a.parts.last_mut() {
                            p.chains.extend(chains(list));
                        }
                    } else if (text.starts_with("AUTHOR DETERMINED")
                        || text.starts_with("SOFTWARE DETERMINED"))
                        && a.details.is_empty()
                    {
                        a.details = text.to_ascii_lowercase();
                    } else if words.get(2).is_some_and(|w| w.starts_with("BIOMT")) {
                        if let (Some(row), Some(p)) = (matrix_row(&words), a.parts.last_mut()) {
                            self.rows.push(row);
                            if self.rows.len() == 3 {
                                let m = [self.rows[0], self.rows[1], self.rows[2]];
                                p.operators.push(symmetry::from_rows(&m));
                                self.rows.clear();
                            }
                        }
                    }
                }
            }
            Some("290") if words.get(2).is_some_and(|w| w.starts_with("SMTRY")) => {
                if let Some(row) = matrix_row(&words) {
                    self.smtry_rows.push(row);
                    if self.smtry_rows.len() == 3 {
                        let r = &self.smtry_rows;
                        self.smtry.push(symmetry::from_rows(&[r[0], r[1], r[2]]));
                        self.smtry_rows.clear();
                    }
                }
            }
            _ => {}
        }
    }

    fn cryst1(&mut self, line: &str) {
        let f = |a: usize, b: usize| col(line, a, b).trim().parse::<f32>().ok();
        let cell = [
            f(6, 15),
            f(15, 24),
            f(24, 33),
            f(33, 40),
            f(40, 47),
            f(47, 54),
        ];
        self.cell = cell
            .iter()
            .copied()
            .collect::<Option<Vec<f32>>>()
            .map(|v| [v[0], v[1], v[2], v[3], v[4], v[5]]);
        self.space_group = col(line, 55, 66).trim().to_string();
    }

    fn finish(mut self) -> (Vec<Assembly>, Option<Crystal>) {
        self.assemblies.retain(|a| a.copies() > 0);
        let crystal = if self.cell.is_some() || !self.smtry.is_empty() {
            Some(Crystal {
                cell: self.cell,
                space_group: self.space_group,
                operators: self.smtry,
            })
        } else {
            None
        };
        (self.assemblies, crystal)
    }
}

/// Decimal or hybrid-36 number in a fixed-width field: after the decimal
/// range, `A000`… counts on in base 36 with upper-case letters, then
/// `a000`… with lower-case (PDB convention for > 9999 residues and
/// > 99999 atoms). `None` for blank or malformed fields.
pub fn hybrid36(field: &str) -> Option<i32> {
    let s = field.trim();
    let first = *s.as_bytes().first()?;
    if first == b'-' || first.is_ascii_digit() {
        return s.parse().ok();
    }
    let width = field.len() as u32;
    let digit = |c: u8, upper: bool| -> Option<i64> {
        match c {
            b'0'..=b'9' => Some((c - b'0') as i64),
            b'A'..=b'Z' if upper => Some((c - b'A') as i64 + 10),
            b'a'..=b'z' if !upper => Some((c - b'a') as i64 + 10),
            _ => None,
        }
    };
    // Hybrid-36 fields use the full width (no padding).
    if s.len() as u32 != width {
        return None;
    }
    let upper = first.is_ascii_uppercase();
    if !upper && !first.is_ascii_lowercase() {
        return None;
    }
    let mut v: i64 = 0;
    for &c in s.as_bytes() {
        v = v * 36 + digit(c, upper)?;
    }
    let p36 = 36i64.pow(width - 1);
    let mut n = v - 10 * p36 + 10i64.pow(width);
    if !upper {
        n += 26 * p36;
    }
    i32::try_from(n).ok()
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
    fn models_become_separate_structures() {
        let atom = |serial: u32, x: f32| {
            format!(
                "ATOM  {serial:>5}  CA  GLY A   1    {x:>8.3}   0.000   0.000  1.00  0.00           C\n"
            )
        };
        let text = format!(
            "HELIX    1   1 GLY A    1  GLY A    1  1\nMODEL        1\n{}ENDMDL\nMODEL        2\n{}ENDMDL\nMODEL        3\n{}ENDMDL\nEND\n",
            atom(1, 0.0),
            atom(1, 1.0),
            atom(1, 2.0)
        );
        let p = parse(&text, "nmr.pdb").unwrap();
        assert_eq!(p.model_count(), 3);
        let models = p.into_models();
        assert_eq!(models[2].atoms.coord[0].x, 2.0);
        assert!(models.iter().all(|m| m.ss_from_file && m.name == "nmr.pdb"));
    }

    #[test]
    fn hybrid36_numbers() {
        assert_eq!(hybrid36("   1"), Some(1));
        assert_eq!(hybrid36("9999"), Some(9999));
        assert_eq!(hybrid36("  -5"), Some(-5));
        assert_eq!(hybrid36("A000"), Some(10000));
        assert_eq!(hybrid36("A001"), Some(10001));
        assert_eq!(hybrid36("ZZZZ"), Some(10000 + 26 * 36i32.pow(3) - 1));
        assert_eq!(hybrid36("a000"), Some(10000 + 26 * 36i32.pow(3)));
        assert_eq!(hybrid36("A0000"), Some(100000));
        assert_eq!(hybrid36("99999"), Some(99999));
        assert_eq!(hybrid36("    "), None);
        assert_eq!(hybrid36("  A0"), None); // hybrid-36 is never padded
        assert_eq!(hybrid36("A!00"), None);
    }

    #[test]
    fn conect_and_hybrid36_residues() {
        // Two far-apart atoms bonded only by CONECT; residue A001 = 10001.
        let text = "\
HETATM    1  C1  LIG A9999       0.000   0.000   0.000  1.00  0.00           C
HETATM    2  C2  LIG AA001       5.000   0.000   0.000  1.00  0.00           C
CONECT    1    2
END
";
        let s = parse(text, "t").unwrap().structure;
        assert_eq!(s.residues.number, vec![9999, 10001]);
        assert_eq!(s.bonds, vec![[0, 1]]);
        assert_eq!(s.bond_order, vec![1]);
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
