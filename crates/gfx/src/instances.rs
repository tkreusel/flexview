//! Per-model GPU instance data for atoms (sphere impostors) and bonds
//! (cylinder impostors), plus per-residue ribbon colors. Built on the CPU
//! from `Structure::display` and the selection; pure data, no GPU calls.

use bytemuck::{Pod, Zeroable};
use flexview_core::{AtomStyle, Rgba, Structure};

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

fn bond_drawn(st: &Structure, a: usize, b: usize) -> bool {
    let d = &st.display;
    d.atom_shown[a]
        && d.atom_shown[b]
        && !(d.atom_style[a] == AtomStyle::Sphere && d.atom_style[b] == AtomStyle::Sphere)
}

pub fn build_atoms(
    st: &Structure,
    selected: Option<&[bool]>,
) -> (Vec<SphereInstance>, Vec<CylinderInstance>) {
    let d = &st.display;
    let sel = |a: usize| selected.is_some_and(|m| m[a]);
    let mut bonded = vec![false; st.atoms.len()];
    let mut cylinders = Vec::new();
    for &[a, b] in &st.bonds {
        let (a, b) = (a as usize, b as usize);
        if !bond_drawn(st, a, b) {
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
    let spheres = (0..st.atoms.len())
        .filter(|&a| d.atom_shown[a])
        .map(|a| SphereInstance {
            center: st.atoms.coord[a].to_array(),
            radius: atom_radius(st, a, bonded[a]),
            color: d.atom_color[a],
            atom: a as u32,
            flags: if sel(a) { FLAG_SELECTED } else { 0 },
        })
        .collect();
    (spheres, cylinders)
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
    fn fingerprint_ignores_colors() {
        let mut st = structure();
        let f = ribbon_fingerprint(&st);
        st.display.ribbon_color[3] = [1, 2, 3, 255];
        assert_eq!(f, ribbon_fingerprint(&st));
        st.display.ribbon_shown[3] = !st.display.ribbon_shown[3];
        assert_ne!(f, ribbon_fingerprint(&st));
    }
}
