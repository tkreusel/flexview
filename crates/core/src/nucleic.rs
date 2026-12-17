//! Nucleic acid ladders: how a cartoon of DNA/RNA shows its bases.
//!
//! Like ChimeraX's `nucleotides ladder`, each base pair becomes one rung
//! between the two backbone ribbons (two halves, each in its base's color,
//! meeting where the pair's hydrogen bonds are) and each unpaired base a
//! stub reaching from the ribbon towards the base. Pure geometry from atom
//! coordinates: no GPU, no display state beyond which residues take part.

use glam::Vec3;

use crate::element::Element;
use crate::grid::Grid;
use crate::residue::{ResidueKind, nucleotide_letter};
use crate::structure::{NONE, Structure};

/// Rung radius (ChimeraX: 0.45 Å).
pub const RUNG_RADIUS: f32 = 0.45;

/// Heavy atom pairs of two bases closer than this count as hydrogen bonds.
const HBOND_MAX: f32 = 3.5;
/// Hydrogen bonds needed to call two bases a pair.
const HBONDS_MIN: usize = 2;
/// C1'–C1' distance range of a base pair (stacked bases are much closer).
const C1_RANGE: std::ops::RangeInclusive<f32> = 8.0..=12.0;
/// Share of a pair's rung that belongs to the purine (the larger base), as
/// in ChimeraX.
const PURINE_SHARE: f32 = 0.55;

/// One piece of a ladder, in structure coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rung {
    pub from: Vec3,
    pub to: Vec3,
    /// Residue whose base color and picking this half takes.
    pub residue: u32,
    /// A free end that gets a round cap (stubs of unpaired bases).
    pub round_end: bool,
}

/// Standard base colors (ChimeraX's desaturated NDB colors); gray for
/// anything else.
pub fn base_color(name: &str) -> [u8; 4] {
    match nucleotide_letter(name) {
        Some(b'A') => [255, 64, 64, 255],
        Some(b'C') => [255, 255, 64, 255],
        Some(b'G') => [64, 255, 64, 255],
        Some(b'T') => [64, 64, 255, 255],
        Some(b'U') => [64, 255, 255, 255],
        _ => [128, 128, 128, 255],
    }
}

fn is_purine(name: &str) -> Option<bool> {
    match nucleotide_letter(name)? {
        b'A' | b'G' => Some(true),
        b'C' | b'T' | b'U' => Some(false),
        _ => None,
    }
}

/// The atom of the base a stub reaches to: N1 of purines, N3 of pyrimidines
/// (the Watson–Crick edge), else the heavy atom farthest from the ribbon.
fn stub_end(st: &Structure, r: usize, from: Vec3) -> Option<Vec3> {
    let named = is_purine(st.residues.name[r].as_str()).map(|p| if p { "N1" } else { "N3" });
    if let Some(n) = named {
        if let Some(a) = st.residues.atoms(r).find(|&a| st.atoms.name[a] == n) {
            return Some(st.atoms.coord[a]);
        }
    }
    st.residues
        .atoms(r)
        .filter(|&a| !st.atoms.element[a].is_hydrogen())
        .map(|a| st.atoms.coord[a])
        .max_by(|a, b| {
            a.distance_squared(from)
                .total_cmp(&b.distance_squared(from))
        })
}

/// Polar base atoms (N and O that are not part of the sugar-phosphate
/// backbone) of residue `r`.
fn base_polar(st: &Structure, r: usize) -> impl Iterator<Item = Vec3> + '_ {
    st.residues.atoms(r).filter_map(move |a| {
        let name = st.atoms.name[a].as_str();
        let polar = matches!(st.atoms.element[a], Element::N | Element::O);
        let backbone =
            name.contains('\'') || name.starts_with("OP") || matches!(name, "O1P" | "O2P" | "O3P");
        (polar && !backbone).then(|| st.atoms.coord[a])
    })
}

fn c1(st: &Structure, r: usize) -> Option<Vec3> {
    st.residues
        .atoms(r)
        .find(|&a| st.atoms.name[a] == "C1'")
        .map(|a| st.atoms.coord[a])
}

/// Base pairs among the nucleotides in `take`: residue index pairs, each
/// residue in at most one pair. A pair has at least two hydrogen-bond
/// distances between base atoms and C1' atoms 8–12 Å apart.
pub fn base_pairs(st: &Structure, take: &[bool]) -> Vec<(usize, usize)> {
    let members: Vec<(usize, Vec3)> = (0..st.residues.len())
        .filter(|&r| take[r] && st.residues.kind[r] == ResidueKind::Nucleic)
        .filter_map(|r| Some((r, c1(st, r)?)))
        .collect();
    let points: Vec<Vec3> = members.iter().map(|m| m.1).collect();
    let grid = Grid::new(&points, *C1_RANGE.end());
    let mut found: Vec<(usize, f32, usize, usize)> = Vec::new();
    for (i, &(r, p)) in members.iter().enumerate() {
        grid.for_near(p, |j| {
            if j <= i {
                return;
            }
            let (s, q) = members[j];
            let d = p.distance(q);
            if !C1_RANGE.contains(&d) {
                return;
            }
            let bs: Vec<Vec3> = base_polar(st, s).collect();
            let hb = base_polar(st, r)
                .map(|a| bs.iter().filter(|b| a.distance(**b) <= HBOND_MAX).count())
                .sum::<usize>();
            if hb >= HBONDS_MIN {
                found.push((hb, d, r, s));
            }
        });
    }
    // Most hydrogen bonds first, then the closer pair.
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.total_cmp(&b.1)));
    let mut used = vec![false; st.residues.len()];
    let mut pairs = Vec::new();
    for (_, _, r, s) in found {
        if !used[r] && !used[s] {
            used[r] = true;
            used[s] = true;
            pairs.push((r, s));
        }
    }
    pairs
}

/// The ladder of the nucleotides in `take`: both halves of each pair's rung
/// and a stub for each unpaired base. A pair needs both residues in `take`.
pub fn ladder(st: &Structure, take: &[bool]) -> Vec<Rung> {
    let mut out = Vec::new();
    let mut paired = vec![false; st.residues.len()];
    let origin = |r: usize| {
        let p = st.residues.principal[r];
        (p != NONE).then(|| st.atoms.coord[p as usize])
    };
    for (r, s) in base_pairs(st, take) {
        let (Some(pr), Some(ps)) = (origin(r), origin(s)) else {
            continue;
        };
        let share = match (
            is_purine(st.residues.name[r].as_str()),
            is_purine(st.residues.name[s].as_str()),
        ) {
            (Some(true), Some(false)) => PURINE_SHARE,
            (Some(false), Some(true)) => 1.0 - PURINE_SHARE,
            _ => 0.5,
        };
        let mid = pr.lerp(ps, share);
        out.push(Rung {
            from: pr,
            to: mid,
            residue: r as u32,
            round_end: false,
        });
        out.push(Rung {
            from: ps,
            to: mid,
            residue: s as u32,
            round_end: false,
        });
        paired[r] = true;
        paired[s] = true;
    }
    for r in 0..st.residues.len() {
        if !take[r] || paired[r] || st.residues.kind[r] != ResidueKind::Nucleic {
            continue;
        }
        let Some(from) = origin(r) else { continue };
        if let Some(to) = stub_end(st, r, from) {
            out.push(Rung {
                from,
                to,
                residue: r as u32,
                round_end: true,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structure::{AtomRecord, StructureBuilder};

    fn add(b: &mut StructureBuilder, chain: &str, res: &str, num: i32, atoms: &[(&str, [f32; 3])]) {
        for (name, p) in atoms {
            b.add_atom(AtomRecord {
                chain_id: chain,
                residue_name: res,
                residue_number: num,
                insertion: b' ',
                atom_name: name,
                element: Element::from_symbol(&name[..1]),
                coord: Vec3::from_array(*p),
                bfactor: 0.0,
                occupancy: 1.0,
                hetero: false,
            });
        }
    }

    /// A G·C pair (three hydrogen bonds) and a lone A far away.
    fn pair_and_loner() -> Structure {
        let mut b = StructureBuilder::new("t");
        add(
            &mut b,
            "A",
            "G",
            1,
            &[
                ("C4'", [-1.0, 2.0, 0.0]),
                ("C1'", [0.0, 0.0, 0.0]),
                ("N1", [4.5, 0.5, 0.0]),
                ("N2", [4.6, -2.0, 0.0]),
                ("O6", [4.0, 2.5, 0.0]),
            ],
        );
        add(
            &mut b,
            "B",
            "C",
            1,
            &[
                ("C4'", [11.5, 2.0, 0.0]),
                ("C1'", [10.5, 0.0, 0.0]),
                ("N3", [6.4, 0.5, 0.0]),
                ("N4", [6.0, 2.5, 0.0]),
                ("O2", [6.5, -2.0, 0.0]),
            ],
        );
        add(
            &mut b,
            "C",
            "A",
            1,
            &[
                ("C4'", [40.0, 2.0, 0.0]),
                ("C1'", [41.0, 0.0, 0.0]),
                ("N1", [45.0, 0.0, 0.0]),
            ],
        );
        b.finish()
    }

    #[test]
    fn pairs_and_stubs() {
        let st = pair_and_loner();
        let all = vec![true; st.residues.len()];
        assert_eq!(base_pairs(&st, &all), vec![(0, 1)]);
        let rungs = ladder(&st, &all);
        // Two halves of the pair's rung meeting in the middle, one stub.
        assert_eq!(rungs.len(), 3);
        assert_eq!(rungs[0].to, rungs[1].to);
        assert!(rungs[2].round_end && rungs[2].residue == 2);
        // Without the C residue the G gets a stub of its own.
        let g_only = [true, false, true];
        assert!(base_pairs(&st, &g_only).is_empty());
        assert_eq!(
            ladder(&st, &g_only).iter().filter(|r| r.round_end).count(),
            2
        );
    }
}
