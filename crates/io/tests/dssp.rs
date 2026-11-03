//! DSSP against the secondary structure recorded in the test files (which
//! the PDB derives from its own DSSP run), plus a speed check.

use std::path::Path;
use std::time::Instant;

use flexview_core::dssp::{DsspParams, compute};
use flexview_core::{ResidueKind, SecStruct, Structure};

fn load(name: &str) -> Structure {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata")
        .join(name);
    flexview_io::read_path(&p).unwrap().structure
}

/// Fraction of protein residues where DSSP and the file agree on
/// helix/strand/coil.
fn agreement(st: &Structure) -> (f32, usize) {
    let r = compute(st, &DsspParams::default());
    let mut same = 0;
    let mut total = 0;
    for i in 0..st.residues.len() {
        if st.residues.kind[i] != ResidueKind::Protein {
            continue;
        }
        total += 1;
        if r.ss[i] == st.residues.ss[i] {
            same += 1;
        }
    }
    (same as f32 / total as f32, r.helices + r.strands)
}

#[test]
fn matches_file_secondary_structure() {
    // Author annotation runs a residue or two longer at element ends and
    // merges strands across bulges, so expect about 80%, not 100%.
    for (name, min) in [("3fx2.pdb", 0.75), ("9rsa.cif", 0.75), ("1a0m.pdb", 0.95)] {
        let st = load(name);
        assert!(st.ss_from_file, "{name}");
        let (frac, elements) = agreement(&st);
        eprintln!(
            "{name}: {:.1}% agreement, {elements} elements",
            frac * 100.0
        );
        assert!(frac >= min, "{name}: only {:.1}% agreement", frac * 100.0);
    }
}

#[test]
fn elements_have_ids_and_minimum_length() {
    let st = load("3fx2.pdb");
    let r = compute(&st, &DsspParams::default());
    assert!(
        r.helices >= 4 && r.strands >= 4,
        "{} {}",
        r.helices,
        r.strands
    );
    // Every assigned residue has an id; every element is at least 3 long.
    let mut lengths = std::collections::HashMap::new();
    for i in 0..st.residues.len() {
        assert_eq!(r.ss[i] == SecStruct::Coil, r.ss_id[i] == 0);
        if r.ss_id[i] != 0 {
            *lengths.entry(r.ss_id[i]).or_insert(0) += 1;
        }
    }
    assert_eq!(lengths.len(), r.helices + r.strands);
    assert!(lengths.values().all(|&n| n >= 3));
}

#[test]
fn file_without_ss_gets_dssp_on_open() {
    // Strip HELIX/SHEET records: opening must compute secondary structure.
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/3fx2.pdb");
    let text: String = std::fs::read_to_string(p)
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with("HELIX") && !l.starts_with("SHEET"))
        .map(|l| format!("{l}\n"))
        .collect();
    let st = flexview_io::parse(&text, flexview_io::Format::Pdb, "design.pdb")
        .unwrap()
        .structure;
    assert!(!st.ss_from_file);
    assert!(st.residues.ss.contains(&SecStruct::Helix));
    assert!(st.residues.ss.contains(&SecStruct::Strand));
}

#[test]
fn is_fast_on_large_structures() {
    // 3fx2 copied to about 100k residues (copies shifted apart): DSSP must
    // stay linear. Generous bound so debug builds and slow CI pass.
    let base = load("3fx2.pdb");
    let mut b = flexview_core::StructureBuilder::new("big");
    let copies = 700;
    let chains = ["A", "B", "C", "D", "E", "F", "G", "H"];
    for k in 0..copies {
        let shift = flexview_core::glam::Vec3::new(
            (k % 10) as f32 * 60.0,
            ((k / 10) % 10) as f32 * 60.0,
            (k / 100) as f32 * 60.0,
        );
        for r in 0..base.residues.len() {
            if base.residues.kind[r] != ResidueKind::Protein {
                continue;
            }
            for a in base.residues.atoms(r) {
                b.add_atom(flexview_core::AtomRecord {
                    chain_id: chains[k % chains.len()],
                    residue_name: base.residues.name[r].as_str(),
                    residue_number: base.residues.number[r] + (k as i32 / 8) * 1000,
                    insertion: b' ',
                    atom_name: base.atoms.name[a].as_str(),
                    element: base.atoms.element[a],
                    coord: base.atoms.coord[a] + shift,
                    bfactor: 0.0,
                    occupancy: 1.0,
                    hetero: false,
                });
            }
        }
    }
    let t = Instant::now();
    let st = b.finish(); // runs DSSP (no ranges given)
    let total = t.elapsed();
    let t = Instant::now();
    let r = compute(&st, &DsspParams::default());
    let dssp = t.elapsed();
    let t = Instant::now();
    let _ = flexview_core::connectivity::compute_bonds(&st, &[]);
    eprintln!("bonds alone: {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
    eprintln!(
        "{} residues: finish {:.0} ms, DSSP {:.0} ms, {} helices, {} strands",
        st.residues.len(),
        total.as_secs_f64() * 1000.0,
        dssp.as_secs_f64() * 1000.0,
        r.helices,
        r.strands
    );
    assert!(st.residues.len() > 90_000);
    assert!(dssp.as_secs_f64() < 2.0, "DSSP too slow: {dssp:?}");
    assert_eq!(
        r.helices % copies,
        0,
        "every copy should get the same helices"
    );
}

#[test]
#[ignore]
fn show_differences() {
    for name in ["3fx2.pdb", "9rsa.cif", "1a0m.pdb"] {
        let st = load(name);
        let r = compute(&st, &DsspParams::default());
        let code = |s: SecStruct| match s {
            SecStruct::Helix => 'H',
            SecStruct::Strand => 'E',
            SecStruct::Coil => '-',
        };
        let (mut f, mut d) = (String::new(), String::new());
        for i in 0..st.residues.len() {
            if st.residues.kind[i] == ResidueKind::Protein {
                f.push(code(st.residues.ss[i]));
                d.push(code(r.ss[i]));
            }
        }
        eprintln!("{name}\nfile {f}\ndssp {d}");
    }
}
