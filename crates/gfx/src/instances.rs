//! Per-model GPU instance data for atoms (sphere impostors) and bonds
//! (cylinder impostors), plus per-residue ribbon colors. Built on the CPU
//! from `Structure::display` and the selection; pure data, no GPU calls.

use bytemuck::{Pod, Zeroable};
use flexview_core::residue::{ResidueKind, is_protein_backbone_atom};
use flexview_core::{AtomStyle, Rgba, Structure, nucleic};

/// Bond radius and the atom radius in stick style (ChimeraX: 0.2 Å).
pub const STICK_RADIUS: f32 = 0.2;
/// Ball radius as a fraction of the van der Waals radius (ChimeraX: 0.25).
pub const BALL_SCALE: f32 = 0.25;

pub const FLAG_SELECTED: u32 = 1;
/// Cylinder flags: second atom selected.
pub const FLAG_SELECTED_1: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SphereInstance {
    pub center: [f32; 3],
    pub radius: f32,
    pub color: Rgba,
    pub atom: u32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct CylinderInstance {
    pub p0: [f32; 3],
    pub radius: f32,
    pub p1: [f32; 3],
    pub flags: u32,
    pub color0: Rgba,
    pub color1: Rgba,
    pub atom0: u32,
    pub atom1: u32,
}

pub fn atom_radius(st: &Structure, a: usize, bonded: bool) -> f32 {
    let vdw = st.atoms.element[a].data().vdw_radius;
    match st.display.atom_style[a] {
        AtomStyle::Sphere => vdw,
        AtomStyle::Ball => vdw * BALL_SCALE,
        AtomStyle::Stick if bonded => STICK_RADIUS,
        // A lone atom in stick style (an ion, a water oxygen) would be a
        // tiny dot; draw it as a ball instead.
        AtomStyle::Stick => vdw * BALL_SCALE,
    }
}

/// Atoms covered by a drawn cartoon: the protein backbone of residues whose
/// ribbon is shown (ChimeraX hides them the same way). Their bonds to
/// displayed side-chain atoms are still drawn, so side chains reach into
/// the ribbon instead of floating beside it.
fn ribbon_hidden(st: &Structure) -> Vec<bool> {
    let mut hidden = vec![false; st.atoms.len()];
    for r in 0..st.residues.len() {
        if st.display.ribbon_shown[r] && st.residues.kind[r] == ResidueKind::Protein {
            for a in st.residues.atoms(r) {
                hidden[a] = is_protein_backbone_atom(st.atoms.name[a].as_str());
            }
        }
    }
    hidden
}

/// A bond is drawn when both atoms are shown. An atom hidden under the cartoon
/// (the CA, or N of proline) counts as shown whenever its partner is: it is the
/// anchor of the side chain, and without the bond a side chain whose spec
/// left out the CA (`show :<4 & sideonly`) would float next to the ribbon.
fn bond_drawn(st: &Structure, hidden: &[bool], a: usize, b: usize) -> bool {
    let d = &st.display;
    let shown = |x: usize, other: usize| d.atom_shown[x] || (hidden[x] && d.atom_shown[other]);
    shown(a, b)
        && shown(b, a)
        && !(hidden[a] && hidden[b])
        && !(d.atom_style[a] == AtomStyle::Sphere && d.atom_style[b] == AtomStyle::Sphere)
}

pub fn build_atoms(
    st: &Structure,
    selected: Option<&[bool]>,
) -> (Vec<SphereInstance>, Vec<CylinderInstance>) {
    let d = &st.display;
    let sel = |a: usize| selected.is_some_and(|m| m[a]);
    let hidden = ribbon_hidden(st);
    let mut bonded = vec![false; st.atoms.len()];
    let mut cylinders = Vec::new();
    for &[a, b] in &st.bonds {
        let (a, b) = (a as usize, b as usize);
        if !bond_drawn(st, &hidden, a, b) {
            continue;
        }
        bonded[a] = true;
        bonded[b] = true;
        let mut flags = 0;
        if sel(a) {
            flags |= FLAG_SELECTED;
        }
        if sel(b) {
            flags |= FLAG_SELECTED_1;
        }
        cylinders.push(CylinderInstance {
            p0: st.atoms.coord[a].to_array(),
            radius: STICK_RADIUS,
            p1: st.atoms.coord[b].to_array(),
            flags,
            color0: d.atom_color[a],
            color1: d.atom_color[b],
            atom0: a as u32,
            atom1: b as u32,
        });
    }
    let mut spheres: Vec<SphereInstance> = (0..st.atoms.len())
        .filter(|&a| d.atom_shown[a] && !hidden[a])
        .map(|a| SphereInstance {
            center: st.atoms.coord[a].to_array(),
            radius: atom_radius(st, a, bonded[a]),
            color: d.atom_color[a],
            atom: a as u32,
            flags: if sel(a) { FLAG_SELECTED } else { 0 },
        })
        .collect();
    add_ladder(st, selected, &mut spheres, &mut cylinders);
    (spheres, cylinders)
}

/// Ladder rungs and stubs of the nucleotides that show them (see
/// `flexview_core::nucleic`): a base is drawn only while its ribbon is shown
/// and its base atoms (tested by C2) are not, so it never doubles up with sticks.
fn add_ladder(
    st: &Structure,
    selected: Option<&[bool]>,
    spheres: &mut Vec<SphereInstance>,
    cylinders: &mut Vec<CylinderInstance>,
) {
    let d = &st.display;
    let take: Vec<bool> = (0..st.residues.len())
        .map(|r| {
            d.ladder_shown.get(r).copied().unwrap_or(false)
                && d.ribbon_shown[r]
                && st.residues.kind[r] == ResidueKind::Nucleic
                && !st
                    .residues
                    .atoms(r)
                    .any(|a| d.atom_shown[a] && st.atoms.name[a] == "C2")
        })
        .collect();
    if !take.contains(&true) {
        return;
    }
    for rung in nucleic::ladder(st, &take) {
        let r = rung.residue as usize;
        let color = nucleic::base_color(st.residues.name[r].as_str());
        let atom = st.residues.principal[r];
        let sel = selected.is_some_and(|m| st.residues.atoms(r).any(|a| m[a]));
        cylinders.push(CylinderInstance {
            p0: rung.from.to_array(),
            radius: nucleic::RUNG_RADIUS,
            p1: rung.to.to_array(),
            flags: if sel {
                FLAG_SELECTED | FLAG_SELECTED_1
            } else {
                0
            },
            color0: color,
            color1: color,
            atom0: atom,
            atom1: atom,
        });
        if rung.round_end {
            spheres.push(SphereInstance {
                center: rung.to.to_array(),
                radius: nucleic::RUNG_RADIUS,
                color,
                atom,
                flags: if sel { FLAG_SELECTED } else { 0 },
            });
        }
    }
}

/// Per residue: packed RGBA color and flags (selected if any atom of the
/// residue is selected).
pub fn residue_colors(st: &Structure, selected: Option<&[bool]>) -> Vec<[u32; 2]> {
    (0..st.residues.len())
        .map(|r| {
            let color = u32::from_le_bytes(st.display.ribbon_color[r]);
            let sel = selected.is_some_and(|m| st.residues.atoms(r).any(|a| m[a]));
            [color, if sel { FLAG_SELECTED } else { 0 }]
        })
        .collect()
}

/// Cheap fingerprint of everything the ribbon *geometry* depends on, so a
/// color-only change can skip the mesh rebuild.
pub fn ribbon_fingerprint(st: &Structure) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    st.residues.len().hash(&mut h);
    st.atoms.len().hash(&mut h);
    st.display.ribbon_shown.hash(&mut h);
    st.residues.ss.hash(&mut h);
    st.residues.ss_id.hash(&mut h);
    st.display.ribbon_style.hash_into(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn structure() -> Structure {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/3fx2.pdb");
        flexview_io::read_path(std::path::Path::new(path))
            .unwrap()
            .structure
    }

    #[test]
    fn instances_follow_display() {
        let mut st = structure();
        st.display.atom_shown.iter_mut().for_each(|s| *s = true);
        st.display.ribbon_shown.iter_mut().for_each(|s| *s = false);
        let (spheres, cylinders) = build_atoms(&st, None);
        assert_eq!(spheres.len(), st.atoms.len());
        assert!(cylinders.len() > st.atoms.len() / 2);
        assert!(spheres.iter().all(|s| s.flags == 0));

        st.display
            .atom_style
            .iter_mut()
            .for_each(|s| *s = AtomStyle::Sphere);
        let (spheres, cylinders) = build_atoms(&st, None);
        assert!(cylinders.is_empty());
        assert!(spheres.iter().all(|s| s.radius > 1.0));

        let mut mask = vec![false; st.atoms.len()];
        mask[0] = true;
        let (spheres, _) = build_atoms(&st, Some(&mask));
        assert_eq!(spheres[0].flags, FLAG_SELECTED);
        let colors = residue_colors(&st, Some(&mask));
        assert_eq!(colors[0][1], FLAG_SELECTED);
        assert_eq!(colors[1][1], 0);
    }

    #[test]
    fn side_chain_stays_anchored_when_the_ca_is_not_shown() {
        let mut st = structure();
        st.display.atom_shown.iter_mut().for_each(|s| *s = false);
        st.display.ribbon_shown.iter_mut().for_each(|s| *s = false);
        let r = (0..st.residues.len())
            .find(|&r| {
                st.residues
                    .atoms(r)
                    .any(|a| st.atoms.name[a].as_str() == "CB")
            })
            .unwrap();
        st.display.ribbon_shown[r] = true;
        let find = |name: &str| {
            st.residues
                .atoms(r)
                .find(|&a| st.atoms.name[a].as_str() == name)
                .unwrap()
        };
        let (ca, cb) = (find("CA"), find("CB"));
        // Only the side chain is shown, not the CA it hangs from.
        for a in st.residues.atoms(r) {
            st.display.atom_shown[a] = !is_protein_backbone_atom(st.atoms.name[a].as_str());
        }
        assert!(!st.display.atom_shown[ca]);
        let (_, cylinders) = build_atoms(&st, None);
        assert!(
            cylinders
                .iter()
                .any(|c| (c.atom0, c.atom1) == (ca as u32, cb as u32)
                    || (c.atom0, c.atom1) == (cb as u32, ca as u32))
        );
    }

    #[test]
    fn side_chains_reach_into_the_cartoon() {
        let mut st = structure();
        st.display.atom_shown.iter_mut().for_each(|s| *s = true);
        st.display.ribbon_shown.iter_mut().for_each(|s| *s = false);
        let (spheres_open, _) = build_atoms(&st, None);
        // A residue with a side chain, under a shown cartoon.
        let r = (0..st.residues.len())
            .find(|&r| {
                st.residues
                    .atoms(r)
                    .any(|a| st.atoms.name[a].as_str() == "CB")
            })
            .unwrap();
        st.display.ribbon_shown[r] = true;
        let atom = |name: &str| {
            st.residues
                .atoms(r)
                .find(|&a| st.atoms.name[a].as_str() == name)
                .unwrap() as u32
        };
        let (ca, cb, n) = (atom("CA"), atom("CB"), atom("N"));
        let (spheres, cylinders) = build_atoms(&st, None);
        // Backbone atoms of the residue are hidden by the ribbon...
        assert!(spheres.len() < spheres_open.len());
        assert!(!spheres.iter().any(|s| s.atom == ca || s.atom == n));
        assert!(spheres.iter().any(|s| s.atom == cb));
        // ...but CA-CB is still drawn, so the side chain is anchored, and
        // bonds between two hidden backbone atoms are not.
        let has = |a: u32, b: u32| {
            cylinders
                .iter()
                .any(|c| (c.atom0, c.atom1) == (a, b) || (c.atom0, c.atom1) == (b, a))
        };
        assert!(has(ca, cb));
        assert!(!has(n, ca));
    }

    #[test]
    fn fingerprint_ignores_colors() {
        let mut st = structure();
        let f = ribbon_fingerprint(&st);
        st.display.ribbon_color[3] = [1, 2, 3, 255];
        assert_eq!(f, ribbon_fingerprint(&st));
        st.display.ribbon_shown[3] = !st.display.ribbon_shown[3];
        assert_ne!(f, ribbon_fingerprint(&st));
    }
}
