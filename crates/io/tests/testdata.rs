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

#[test]
fn gzip_files_read_like_plain_ones() {
    use std::io::Write;
    let plain = read_path(&testdata("1a0m.pdb")).unwrap().structure;
    let dir = std::env::temp_dir().join(format!("flexview-gz-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let gz = dir.join("1a0m.pdb.gz");
    let text = std::fs::read(testdata("1a0m.pdb")).unwrap();
    let mut enc = flate2::write::GzEncoder::new(
        std::fs::File::create(&gz).unwrap(),
        flate2::Compression::default(),
    );
    enc.write_all(&text).unwrap();
    enc.finish().unwrap();
    assert_eq!(
        flexview_io::Format::from_path(&gz),
        Some(flexview_io::Format::Pdb)
    );
    let s = read_path(&gz).unwrap().structure;
    assert_eq!(s.atoms.len(), plain.atoms.len());
    assert_eq!(s.bonds, plain.bonds);
    assert_eq!(s.name, "1a0m.pdb.gz");
    std::fs::remove_dir_all(&dir).ok();
}

/// Rebuild a structure from its atoms, letting `f` edit each record.
fn rebuild(
    s: &flexview_core::Structure,
    mut f: impl FnMut(usize, &mut flexview_core::AtomRecord),
) -> flexview_core::Structure {
    let mut b = flexview_core::StructureBuilder::new("rebuilt");
    for a in 0..s.atoms.len() {
        let r = s.atoms.residue[a] as usize;
        let mut rec = flexview_core::AtomRecord {
            chain_id: s.chains.id[s.residues.chain[r] as usize].as_str(),
            residue_name: s.residues.name[r].as_str(),
            residue_number: s.residues.number[r],
            insertion: s.residues.insertion[r],
            atom_name: s.atoms.name[a].as_str(),
            element: s.atoms.element[a],
            coord: s.atoms.coord[a],
            bfactor: s.atoms.bfactor[a],
            occupancy: s.atoms.occupancy[a],
            hetero: s.atoms.hetero[a],
        };
        f(a, &mut rec);
        b.add_atom(rec);
    }
    b.finish()
}

#[test]
fn templates_bond_by_name_with_orders() {
    let s = read_path(&testdata("3fx2.pdb")).unwrap().structure;
    let atom = |r: usize, name: &str| {
        s.residues
            .atoms(r)
            .find(|&a| s.atoms.name[a] == name)
            .unwrap() as u32
    };
    let bonded = |s: &flexview_core::Structure, a: u32, b: u32| {
        s.bonds.binary_search(&[a.min(b), a.max(b)]).is_ok()
    };
    let order = |s: &flexview_core::Structure, a: u32, b: u32| {
        let i = s.bonds.binary_search(&[a.min(b), a.max(b)]).unwrap();
        s.bond_order[i]
    };
    assert_eq!(s.bonds.len(), s.bond_order.len());
    // Carbonyls are double, peptide links single.
    let r = (0..s.residues.len())
        .find(|&r| s.residues.name[r] == "PHE")
        .unwrap();
    assert_eq!(order(&s, atom(r, "C"), atom(r, "O")), 2);
    assert_eq!(order(&s, atom(r, "CA"), atom(r, "CB")), 1);
    assert!(bonded(&s, atom(r - 1, "C"), atom(r, "N")));
    // Aromatic ring in Kekulé form: three double bonds.
    let ring = ["CG", "CD1", "CD2", "CE1", "CE2", "CZ"];
    let doubles = s
        .bonds
        .iter()
        .zip(&s.bond_order)
        .filter(|(b, o)| {
            **o == 2
                && ring.iter().any(|n| atom(r, n) == b[0])
                && ring.iter().any(|n| atom(r, n) == b[1])
        })
        .count();
    assert_eq!(doubles, 3);

    // Poor geometry: pull CB 1.2 Å away from CA. Distances alone would
    // drop the bond; the template keeps it.
    let (ca, cb) = (atom(r, "CA") as usize, atom(r, "CB") as usize);
    let dir = (s.atoms.coord[cb] - s.atoms.coord[ca]).normalize();
    let bad = rebuild(&s, |a, rec| {
        if a == cb {
            rec.coord += dir * 1.2;
        }
    });
    assert!(bonded(&bad, ca as u32, cb as u32));
    // Ligand (FMN, no template) still bonds by distance.
    let fmn = (0..s.residues.len())
        .find(|&r| s.residues.name[r] == "FMN")
        .unwrap();
    let fmn_atoms = s.residues.atoms(fmn);
    let ligand_bonds = s
        .bonds
        .iter()
        .filter(|b| fmn_atoms.contains(&(b[0] as usize)) && fmn_atoms.contains(&(b[1] as usize)))
        .count();
    assert!(ligand_bonds >= fmn_atoms.len() - 1, "{ligand_bonds}");
}
