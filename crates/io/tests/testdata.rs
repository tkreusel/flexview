//! Readers against real PDB entries in /testdata.

use std::path::PathBuf;

use flexview_core::{ResidueKind, SecStruct};
use flexview_io::read_path;

fn testdata(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata")
        .join(name)
}

#[test]
fn pdb_and_mmcif_agree_on_1a0m() {
    let p = read_path(&testdata("1a0m.pdb")).unwrap().structure;
    let c = read_path(&testdata("1a0m.cif")).unwrap().structure;
    assert_eq!(p.atoms.len(), c.atoms.len());
    assert_eq!(p.residues.len(), c.residues.len());
    assert_eq!(p.residues.number, c.residues.number);
    assert_eq!(p.residues.name, c.residues.name);
    assert_eq!(p.chains.id, c.chains.id);
    assert_eq!(p.bonds, c.bonds);
    for i in 0..p.atoms.len() {
        assert!(p.atoms.coord[i].distance(c.atoms.coord[i]) < 1e-3);
        assert_eq!(p.atoms.element[i], c.atoms.element[i], "atom {i}");
        assert_eq!(p.atoms.bfactor[i], c.atoms.bfactor[i]);
    }
}

#[test]
fn every_protein_residue_has_a_principal_atom_and_backbone_bonds() {
    for f in ["3fx2.pdb", "9rsa.cif", "1a0m.cif"] {
        let s = read_path(&testdata(f)).unwrap().structure;
        let protein: Vec<usize> = (0..s.residues.len())
            .filter(|&r| s.residues.kind[r] == ResidueKind::Protein)
            .collect();
        assert!(!protein.is_empty(), "{f}");
        for &r in &protein {
            assert_ne!(
                s.residues.principal[r],
                flexview_core::structure::NONE,
                "{f} residue {r}"
            );
        }
        // Roughly one bond per heavy atom in proteins; catches unit mistakes.
        let ratio = s.bonds.len() as f32 / s.atoms.len() as f32;
        assert!((0.8..1.2).contains(&ratio), "{f}: {ratio}");
    }
}

#[test]
fn secondary_structure_from_file() {
    let s = read_path(&testdata("3fx2.pdb")).unwrap().structure;
    assert!(s.ss_from_file);
    let helices = s
        .residues
        .ss
        .iter()
        .filter(|&&x| x == SecStruct::Helix)
        .count();
    let strands = s
        .residues
        .ss
        .iter()
        .filter(|&&x| x == SecStruct::Strand)
        .count();
    assert!(helices > 20 && strands > 10, "{helices} {strands}");

    let c = read_path(&testdata("9rsa.cif")).unwrap().structure;
    assert!(c.ss_from_file);
    assert!(c.residues.ss.contains(&SecStruct::Strand));
}
