//! Assemblies and crystal symmetry read from the test files.

use std::path::Path;

use flexview_core::Structure;
use flexview_core::glam::{Affine3A, Vec3};

fn load(name: &str) -> Structure {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata")
        .join(name);
    flexview_io::read_path(&path).unwrap().structure
}

#[test]
fn assemblies_from_mmcif_and_pdb() {
    let cif = load("9rsa.cif");
    assert_eq!(cif.assemblies.len(), 1);
    let a = &cif.assemblies[0];
    assert_eq!(
        (a.id.as_str(), a.details.as_str()),
        ("1", "author_defined_assembly")
    );
    assert_eq!(a.parts[0].chains, vec!["A", "C", "E", "B", "D", "F"]);
    assert_eq!(a.parts[0].operators, vec![Affine3A::IDENTITY]);
    // label_asym_id per residue: the protein chains are A and B.
    assert_eq!(cif.mmcif_chain.len(), cif.residues.len());
    assert!(cif.chain_mask(&["A".into()]).iter().filter(|&&m| m).count() > 900);

    let pdb = load("1a0m.pdb");
    assert_eq!(pdb.assemblies.len(), 1);
    assert_eq!(pdb.assemblies[0].parts[0].chains, vec!["A", "B"]);
    assert_eq!(pdb.assemblies[0].copies(), 1);
    assert!(pdb.assemblies[0].details.starts_with("author determined"));
    assert!(pdb.mmcif_chain.is_empty());
}

#[test]
fn crystal_operators_from_file_and_table_agree() {
    // 1a0m is I 4: the PDB file lists 8 SMTRY operators, the mmCIF file
    // only the space group name (operators from flexview's table).
    let pdb = load("1a0m.pdb").crystal.unwrap();
    let cif = load("1a0m.cif").crystal.unwrap();
    assert_eq!(cif.space_group, "I 4");
    assert_eq!(pdb.cell, cif.cell);
    let from_file = pdb.cartesian_operators().unwrap();
    let from_table = cif.cartesian_operators().unwrap();
    assert_eq!(from_file.len(), 8);
    assert_eq!(from_table.len(), 8);
    let p = Vec3::new(3.0, -7.0, 11.0);
    for op in &from_file {
        let q = op.transform_point3(p);
        assert!(
            from_table
                .iter()
                .any(|t| t.transform_point3(p).abs_diff_eq(q, 1e-3)),
            "{q}"
        );
    }
    // Unit cell packing keeps the copies' centers in one cell.
    assert_eq!(pdb.unit_cell(p, [1, 1, 1]).unwrap().len(), 8);
}
