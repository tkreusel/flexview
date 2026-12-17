//! Atomic structure data model.
//!
//! Layout is struct-of-arrays: every per-atom property is its own `Vec`, all
//! indexed by atom index (`u32`). Residues and chains are index ranges:
//!
//! * atoms of residue `r` are `residues.atom_start[r]..residues.atom_start[r + 1]`
//! * residues of chain `c` are `chains.residue_start[c]..chains.residue_start[c + 1]`
//!
//! so atoms are always contiguous per residue and residues per chain. A chain
//! here is a *contiguous segment* with one chain ID; if a file returns to chain
//! "A" later (e.g. waters after another chain) that becomes a second chain
//! entry with ID "A". Atom specifiers match by ID, so `/A` still finds both.
//!
//! Coordinates are in the structure's own frame; the model's placement in the
//! scene is `Model::position` (see `scene.rs`).

use std::ops::Range;

use glam::{Affine3A, Vec3};

use crate::color::{Rgba, chain_color};
use crate::connectivity::compute_bonds;
use crate::element::Element;
use crate::name::Name;
use crate::residue::{ResidueKind, SecStruct, amino_acid_letter, is_water, nucleotide_letter};

/// Sentinel for "no index" in `u32` index arrays.
pub const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum AtomStyle {
    #[default]
    Stick,
    Ball,
    Sphere,
}

#[derive(Clone, Debug, Default)]
pub struct Atoms {
    pub name: Vec<Name>,
    pub element: Vec<Element>,
    pub coord: Vec<Vec3>,
    pub bfactor: Vec<f32>,
    pub occupancy: Vec<f32>,
    pub residue: Vec<u32>,
    /// HETATM record (PDB) / group_PDB HETATM (mmCIF).
    pub hetero: Vec<bool>,
}

impl Atoms {
    pub fn len(&self) -> usize {
        self.name.len()
    }

    pub fn is_empty(&self) -> bool {
        self.name.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Residues {
    pub name: Vec<Name>,
    pub number: Vec<i32>,
    /// Insertion code, `b' '` when absent.
    pub insertion: Vec<u8>,
    pub chain: Vec<u32>,
    /// Prefix offsets into atoms; length is `len() + 1`.
    pub atom_start: Vec<u32>,
    pub kind: Vec<ResidueKind>,
    pub ss: Vec<SecStruct>,
    /// Secondary-structure element: 0 for coil, otherwise an id shared by
    /// the residues of one helix or strand. Adjacent strands with different
    /// ids get separate arrows.
    pub ss_id: Vec<u32>,
    /// Atom used for ribbons, traces and alignment: CA (protein), C4' or P
    /// (nucleic). [`NONE`] for other residues.
    pub principal: Vec<u32>,
}

impl Residues {
    pub fn len(&self) -> usize {
        self.name.len()
    }

    pub fn is_empty(&self) -> bool {
        self.name.is_empty()
    }

    pub fn atoms(&self, r: usize) -> Range<usize> {
        self.atom_start[r] as usize..self.atom_start[r + 1] as usize
    }

    /// One-letter code for sequence alignment (`X` for unknown polymer residues).
    pub fn letter(&self, r: usize) -> u8 {
        let n = self.name[r].as_str();
        match self.kind[r] {
            ResidueKind::Protein => amino_acid_letter(n).unwrap_or(b'X'),
            ResidueKind::Nucleic => nucleotide_letter(n).unwrap_or(b'N'),
            _ => b'?',
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Chains {
    pub id: Vec<Name>,
    /// Prefix offsets into residues; length is `len() + 1`.
    pub residue_start: Vec<u32>,
}

impl Chains {
    pub fn len(&self) -> usize {
        self.id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.id.is_empty()
    }

    pub fn residues(&self, c: usize) -> Range<usize> {
        self.residue_start[c] as usize..self.residue_start[c + 1] as usize
    }
}

/// How the structure is drawn. Renderers read this; commands write it.
#[derive(Clone, Debug, Default)]
pub struct Display {
    pub atom_color: Vec<Rgba>,
    pub atom_shown: Vec<bool>,
    pub atom_style: Vec<AtomStyle>,
    /// Per residue.
    pub ribbon_shown: Vec<bool>,
    /// Per residue.
    pub ribbon_color: Vec<Rgba>,
    /// Per residue: nucleotides whose bases are drawn as ladder rungs and
    /// stubs along the cartoon (`nucleotides ladder`).
    pub ladder_shown: Vec<bool>,
    /// Text labels (ChimeraX `label`), at most one per atom or residue.
    pub labels: Vec<Label>,
    /// Cartoon shape (ChimeraX `cartoon style`), per structure.
    pub ribbon_style: RibbonStyle,
}

/// Cross-section of a cartoon piece (`cartoon style xsection`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum XSection {
    Oval,
    Rectangle,
    /// Round edges joined by a thinner bar (ChimeraX "barbell"/"piping").
    Barbell,
}

/// Shape of one kind of secondary structure in cartoons.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SsStyle {
    /// Full width (Å).
    pub width: f32,
    /// Full thickness (Å).
    pub thickness: f32,
    pub xsection: XSection,
    /// Arrowhead at the C-terminal end.
    pub arrow: bool,
    /// Arrow base width relative to `width`.
    pub arrow_scale: f32,
}

/// How helices are drawn (`cartoon style modeHelix`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HelixMode {
    /// A ribbon through the alpha carbons.
    Default,
    /// A round tube along the helix axis, alpha carbons on its surface.
    Tube,
}

/// Cartoon shape parameters of a structure. Defaults: helices as
/// ChimeraX; strands, coil and arrowheads a little thicker/smaller.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RibbonStyle {
    pub helix: SsStyle,
    pub strand: SsStyle,
    /// Coil backbones: `thickness` is the tube diameter. Nucleic acids are a
    /// flat band by default, with the bases as a ladder.
    pub coil: SsStyle,
    pub nucleic: SsStyle,
    pub helix_mode: HelixMode,
    /// Tube radius in `HelixMode::Tube`; `None` puts the alpha carbons on
    /// the tube surface (2.3 Å).
    pub tube_radius: Option<f32>,
}

impl Default for RibbonStyle {
    fn default() -> Self {
        let ss = |width, thickness, xsection, arrow, arrow_scale| SsStyle {
            width,
            thickness,
            xsection,
            arrow,
            arrow_scale,
        };
        RibbonStyle {
            helix: ss(2.0, 0.4, XSection::Oval, false, 1.7),
            strand: ss(2.0, 0.5, XSection::Rectangle, true, 1.7),
            coil: ss(0.5, 0.5, XSection::Oval, false, 1.0),
            nucleic: ss(1.8, 0.5, XSection::Rectangle, false, 1.0),
            helix_mode: HelixMode::Default,
            tube_radius: None,
        }
    }
}

impl RibbonStyle {
    /// Hash of every field (for mesh caches).
    pub fn hash_into(&self, h: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        for s in [&self.helix, &self.strand, &self.coil, &self.nucleic] {
            s.width.to_bits().hash(h);
            s.thickness.to_bits().hash(h);
            s.xsection.hash(h);
            s.arrow.hash(h);
            s.arrow_scale.to_bits().hash(h);
        }
        self.helix_mode.hash(h);
        self.tube_radius.map(f32::to_bits).hash(h);
    }
}

/// What a label is attached to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LabelTarget {
    Atom(u32),
    Residue(u32),
}

/// A text label drawn on top of the scene, facing the viewer.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub target: LabelTarget,
    pub text: String,
    /// `None`: black or white, whichever contrasts with the background.
    pub color: Option<Rgba>,
    /// Text height in pixels at 100% UI scale.
    pub size: f32,
}

impl Structure {
    /// Default label text: `ALA 23` for residues, the atom name for atoms
    /// (ChimeraX defaults).
    pub fn default_label_text(&self, target: LabelTarget) -> String {
        match target {
            LabelTarget::Atom(a) => self.atoms.name[a as usize].as_str().to_string(),
            LabelTarget::Residue(r) => {
                let r = r as usize;
                let ins = self.residues.insertion[r];
                let mut text = format!(
                    "{} {}",
                    self.residues.name[r].as_str(),
                    self.residues.number[r]
                );
                if ins != b' ' {
                    text.push(ins as char);
                }
                text
            }
        }
    }

    /// Whether a label's target is displayed (labels of hidden atoms and
    /// residues are not drawn, as in ChimeraX).
    pub fn label_visible(&self, target: LabelTarget) -> bool {
        let d = &self.display;
        match target {
            LabelTarget::Atom(a) => d.atom_shown[a as usize],
            LabelTarget::Residue(r) => {
                let r = r as usize;
                d.ribbon_shown[r] || self.residues.atoms(r).any(|a| d.atom_shown[a])
            }
        }
    }

    /// Where a label sits, in the structure's own frame: the atom, or the
    /// residue's principal atom (CA), else the residue's first atom.
    pub fn label_anchor(&self, target: LabelTarget) -> Vec3 {
        match target {
            LabelTarget::Atom(a) => self.atoms.coord[a as usize],
            LabelTarget::Residue(r) => {
                let r = r as usize;
                let p = self.residues.principal[r];
                let a = if p == NONE {
                    self.residues.atom_start[r] as usize
                } else {
                    p as usize
                };
                self.atoms.coord[a]
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sphere {
    pub center: Vec3,
    pub radius: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Structure {
    pub name: String,
    pub atoms: Atoms,
    pub residues: Residues,
    pub chains: Chains,
    /// Atom index pairs, `a < b`, sorted.
    pub bonds: Vec<[u32; 2]>,
    /// Per bond: 1 single, 2 double (from residue templates; distance and
    /// CONECT bonds are single).
    pub bond_order: Vec<u8>,
    pub display: Display,
    /// True if the file provided secondary structure (HELIX/SHEET records or
    /// struct_conf/struct_sheet_range). Otherwise it must be computed (DSSP).
    pub ss_from_file: bool,
    /// Per residue: mmCIF `label_asym_id` (empty for other formats).
    pub mmcif_chain: Vec<Name>,
    /// Biological assemblies from the file.
    pub assemblies: Vec<crate::symmetry::Assembly>,
    pub crystal: Option<crate::symmetry::Crystal>,
    /// Per-residue numeric attributes by name (`defattr`, CSV/NPZ files,
    /// `contacts ... frequency true`); NaN where a residue has no value.
    /// Every vector has length `residues.len()`.
    pub residue_attrs: std::collections::BTreeMap<String, Vec<f32>>,
}

impl Structure {
    /// Atoms of the chains named (mmCIF `label_asym_id`s when the file
    /// had them, else author chain IDs).
    pub fn chain_mask(&self, chains: &[String]) -> Vec<bool> {
        let mut mask = vec![false; self.atoms.len()];
        for r in 0..self.residues.len() {
            let id = match self.mmcif_chain.get(r) {
                Some(c) => *c,
                None => self.chains.id[self.residues.chain[r] as usize],
            };
            if chains.iter().any(|c| id == c.as_str()) {
                mask[self.residues.atoms(r)]
                    .iter_mut()
                    .for_each(|m| *m = true);
            }
        }
        mask
    }

    /// A copy with only the atoms in `mask` (with their display state,
    /// secondary structure and bonds; no recomputation).
    #[allow(clippy::needless_range_loop)] // r indexes many parallel arrays
    pub fn subset(&self, mask: &[bool]) -> Structure {
        let mut s = Structure {
            name: self.name.clone(),
            ss_from_file: self.ss_from_file,
            assemblies: self.assemblies.clone(),
            crystal: self.crystal.clone(),
            ..Default::default()
        };
        let d = &self.display;
        s.display.ribbon_style = d.ribbon_style;
        let mut new_index = vec![NONE; self.atoms.len()];
        let mut new_residue = vec![NONE; self.residues.len()];
        let mut last_chain = NONE;
        for r in 0..self.residues.len() {
            let atoms: Vec<usize> = self.residues.atoms(r).filter(|&a| mask[a]).collect();
            if atoms.is_empty() {
                continue;
            }
            let chain = self.residues.chain[r];
            if chain != last_chain {
                s.chains.id.push(self.chains.id[chain as usize]);
                s.chains.residue_start.push(s.residues.len() as u32);
                last_chain = chain;
            }
            new_residue[r] = s.residues.len() as u32;
            let (src, dst) = (&self.residues, &mut s.residues);
            dst.name.push(src.name[r]);
            dst.number.push(src.number[r]);
            dst.insertion.push(src.insertion[r]);
            dst.chain.push((s.chains.len() - 1) as u32);
            dst.atom_start.push(s.atoms.len() as u32);
            dst.kind.push(src.kind[r]);
            dst.ss.push(src.ss[r]);
            dst.ss_id.push(src.ss_id[r]);
            if let Some(c) = self.mmcif_chain.get(r) {
                s.mmcif_chain.push(*c);
            }
            s.display.ribbon_shown.push(d.ribbon_shown[r]);
            s.display.ribbon_color.push(d.ribbon_color[r]);
            s.display
                .ladder_shown
                .push(d.ladder_shown.get(r).copied().unwrap_or(false));
            for a in atoms {
                new_index[a] = s.atoms.len() as u32;
                let (src, dst) = (&self.atoms, &mut s.atoms);
                dst.name.push(src.name[a]);
                dst.element.push(src.element[a]);
                dst.coord.push(src.coord[a]);
                dst.bfactor.push(src.bfactor[a]);
                dst.occupancy.push(src.occupancy[a]);
                dst.residue.push(new_residue[r]);
                dst.hetero.push(src.hetero[a]);
                s.display.atom_color.push(d.atom_color[a]);
                s.display.atom_shown.push(d.atom_shown[a]);
                s.display.atom_style.push(d.atom_style[a]);
            }
            let p = self.residues.principal[r];
            s.residues.principal.push(if p == NONE {
                NONE
            } else {
                new_index[p as usize]
            });
        }
        for (name, values) in &self.residue_attrs {
            let mut v = vec![f32::NAN; s.residues.len()];
            for (r, &nr) in new_residue.iter().enumerate() {
                if nr != NONE {
                    v[nr as usize] = values[r];
                }
            }
            s.residue_attrs.insert(name.clone(), v);
        }
        s.residues.atom_start.push(s.atoms.len() as u32);
        s.chains.residue_start.push(s.residues.len() as u32);
        for (bond, &order) in self.bonds.iter().zip(&self.bond_order) {
            let (a, b) = (new_index[bond[0] as usize], new_index[bond[1] as usize]);
            if a != NONE && b != NONE {
                s.bonds.push([a, b]);
                s.bond_order.push(order);
            }
        }
        s.display.labels = d
            .labels
            .iter()
            .filter_map(|l| {
                let target = match l.target {
                    LabelTarget::Atom(a) => LabelTarget::Atom(new_index[a as usize]),
                    LabelTarget::Residue(r) => LabelTarget::Residue(new_residue[r as usize]),
                };
                match target {
                    LabelTarget::Atom(NONE) | LabelTarget::Residue(NONE) => None,
                    _ => Some(Label {
                        target,
                        ..l.clone()
                    }),
                }
            })
            .collect();
        s
    }

    pub fn chain_of_atom(&self, a: usize) -> usize {
        self.residues.chain[self.atoms.residue[a] as usize] as usize
    }

    pub fn has_polymer(&self) -> bool {
        self.residues.kind.iter().any(|k| k.is_polymer())
    }

    /// Bounding sphere of the atoms selected by `mask` (all atoms if
    /// `None`), transformed by `position`: centered on the bounding box,
    /// with the radius reaching the farthest atom.
    pub fn bounds(&self, position: &Affine3A, mask: Option<&[bool]>) -> Option<Sphere> {
        let picked = || {
            self.atoms
                .coord
                .iter()
                .enumerate()
                .filter(|(i, _)| mask.is_none_or(|m| m[*i]))
                .map(|(_, c)| *c)
        };
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        let mut any = false;
        for c in picked() {
            lo = lo.min(c);
            hi = hi.max(c);
            any = true;
        }
        if !any {
            return None;
        }
        let center = (lo + hi) * 0.5;
        let r2 = picked()
            .map(|c| c.distance_squared(center))
            .fold(0.0f32, f32::max);
        // Rigid placement: transform only the center.
        Some(Sphere {
            center: position.transform_point3(center),
            radius: r2.sqrt().max(1.0),
        })
    }

    /// Average B-factor of each residue's atoms.
    pub fn residue_bfactors(&self) -> Vec<f32> {
        (0..self.residues.len())
            .map(|r| {
                let range = self.residues.atoms(r);
                let n = range.len().max(1) as f32;
                self.atoms.bfactor[range].iter().sum::<f32>() / n
            })
            .collect()
    }

    /// ChimeraX-like initial look: ribbons for polymers, ligands as sticks,
    /// ions as balls, waters hidden; carbons and ribbons in `model_color`
    /// (or by chain when there are several polymer chains), other elements
    /// by element color.
    pub fn apply_default_display(&mut self, model_color: Rgba) {
        let n_atoms = self.atoms.len();
        let n_res = self.residues.len();
        let polymer = self.has_polymer();
        let polymer_chains = (0..self.chains.len())
            .filter(|&c| {
                self.chains
                    .residues(c)
                    .any(|r| self.residues.kind[r].is_polymer())
            })
            .map(|c| self.chains.id[c])
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        let by_chain = polymer_chains > 1;

        let d = &mut self.display;
        d.atom_color = vec![model_color; n_atoms];
        d.atom_shown = vec![false; n_atoms];
        d.atom_style = vec![AtomStyle::Stick; n_atoms];
        d.ribbon_shown = vec![false; n_res];
        d.ribbon_color = vec![model_color; n_res];
        d.ladder_shown = vec![false; n_res];

        for r in 0..n_res {
            let kind = self.residues.kind[r];
            let base = if by_chain {
                chain_color(self.chains.id[self.residues.chain[r] as usize].as_str())
            } else {
                model_color
            };
            d.ribbon_color[r] = base;
            let has_ribbon = kind.is_polymer() && self.residues.principal[r] != NONE;
            d.ribbon_shown[r] = has_ribbon;
            d.ladder_shown[r] = has_ribbon && kind == ResidueKind::Nucleic;
            let atoms = self.residues.atoms(r);
            // Ligands next to a polymer get their own carbon color, so they
            // stand out from the chain they sit in.
            let carbon = if polymer && kind == ResidueKind::Other {
                LIGAND_CARBON
            } else {
                base
            };
            for a in atoms {
                let el = self.atoms.element[a];
                d.atom_color[a] = if el == Element::C {
                    carbon
                } else {
                    element_color(el)
                };
                d.atom_shown[a] = match kind {
                    _ if !polymer => true,
                    ResidueKind::Water => false,
                    ResidueKind::Protein | ResidueKind::Nucleic => !has_ribbon,
                    ResidueKind::Other => true,
                };
                // Ions are balls; ligands ball-and-stick (as ChimeraX).
                if kind == ResidueKind::Other {
                    d.atom_style[a] = AtomStyle::Ball;
                }
            }
        }
        // Hide hydrogens on carbon (nonpolar), as ChimeraX does by default.
        for &[a, b] in &self.bonds {
            let (a, b) = (a as usize, b as usize);
            if self.atoms.element[a].is_hydrogen() && self.atoms.element[b] == Element::C {
                self.display.atom_shown[a] = false;
            }
            if self.atoms.element[b].is_hydrogen() && self.atoms.element[a] == Element::C {
                self.display.atom_shown[b] = false;
            }
        }
    }
}

/// Carbon color of ligands in a structure with a polymer.
pub const LIGAND_CARBON: Rgba = [132, 214, 140, 255];

pub fn element_color(el: Element) -> Rgba {
    let [r, g, b] = el.data().color;
    [r, g, b, 255]
}

/// One atom as read from a file, in file order.
#[derive(Clone, Copy, Debug)]
pub struct AtomRecord<'a> {
    pub chain_id: &'a str,
    pub residue_name: &'a str,
    pub residue_number: i32,
    pub insertion: u8,
    pub atom_name: &'a str,
    pub element: Element,
    pub coord: Vec3,
    pub bfactor: f32,
    pub occupancy: f32,
    pub hetero: bool,
}

/// Builds a [`Structure`] from atoms in file order. Parsers use this so that
/// the residue/chain grouping invariants live in one place.
pub struct StructureBuilder {
    s: Structure,
    ss_ranges: Vec<(SecStruct, Name, i32, i32)>,
    explicit_bonds: Vec<[u32; 2]>,
}

impl StructureBuilder {
    pub fn new(name: impl Into<String>) -> Self {
        StructureBuilder {
            s: Structure {
                name: name.into(),
                ..Default::default()
            },
            ss_ranges: Vec::new(),
            explicit_bonds: Vec::new(),
        }
    }

    /// A bond given by the file (PDB CONECT), by atom index in order of
    /// [`StructureBuilder::add_atom`] calls.
    pub fn add_bond(&mut self, a: u32, b: u32) {
        self.explicit_bonds.push([a, b]);
    }

    pub fn atom_count(&self) -> usize {
        self.s.atoms.len()
    }

    pub fn residue_count(&self) -> usize {
        self.s.residues.len()
    }

    /// mmCIF `label_asym_id` of each residue (in order of creation).
    pub fn set_mmcif_chains(&mut self, chains: Vec<Name>) {
        self.s.mmcif_chain = chains;
    }

    pub fn add_atom(&mut self, rec: AtomRecord<'_>) {
        let s = &mut self.s;
        let chain_id = Name::new(rec.chain_id);
        let res_name = Name::new(rec.residue_name);

        let new_chain = s.chains.id.last() != Some(&chain_id);
        if new_chain {
            s.chains.id.push(chain_id);
            s.chains.residue_start.push(s.residues.len() as u32);
        }
        let last = s.residues.len().wrapping_sub(1);
        let new_residue = new_chain
            || s.residues.number[last] != rec.residue_number
            || s.residues.insertion[last] != rec.insertion
            || s.residues.name[last] != res_name;
        if new_residue {
            let r = &mut s.residues;
            r.name.push(res_name);
            r.number.push(rec.residue_number);
            r.insertion.push(rec.insertion);
            r.chain.push((s.chains.len() - 1) as u32);
            r.atom_start.push(s.atoms.len() as u32);
        }
        let a = &mut s.atoms;
        a.name.push(Name::new(rec.atom_name));
        a.element.push(rec.element);
        a.coord.push(rec.coord);
        a.bfactor.push(rec.bfactor);
        a.occupancy.push(rec.occupancy);
        a.residue.push((s.residues.len() - 1) as u32);
        a.hetero.push(rec.hetero);
    }

    /// Secondary structure from the file, applied by chain ID and residue
    /// number range (inclusive) in [`StructureBuilder::finish`].
    pub fn add_ss_range(&mut self, ss: SecStruct, chain_id: &str, first: i32, last: i32) {
        self.ss_ranges.push((ss, Name::new(chain_id), first, last));
    }

    pub fn finish(mut self) -> Structure {
        let s = &mut self.s;
        s.residues.atom_start.push(s.atoms.len() as u32);
        s.chains.residue_start.push(s.residues.len() as u32);

        let n_res = s.residues.len();
        s.residues.kind = Vec::with_capacity(n_res);
        s.residues.principal = Vec::with_capacity(n_res);
        for r in 0..n_res {
            let (kind, principal) = classify(s, r);
            s.residues.kind.push(kind);
            s.residues.principal.push(principal);
        }

        s.residues.ss = vec![SecStruct::Coil; n_res];
        s.residues.ss_id = vec![0; n_res];
        s.ss_from_file = !self.ss_ranges.is_empty();
        if !self.ss_ranges.is_empty() {
            let mut by_key: std::collections::HashMap<(Name, i32), Vec<usize>> =
                std::collections::HashMap::new();
            for r in 0..n_res {
                if s.residues.kind[r] == ResidueKind::Protein {
                    let chain = s.chains.id[s.residues.chain[r] as usize];
                    by_key
                        .entry((chain, s.residues.number[r]))
                        .or_default()
                        .push(r);
                }
            }
            // Each HELIX / SHEET strand record is its own element.
            for (k, (ss, chain, first, last)) in self.ss_ranges.iter().enumerate() {
                for n in *first..=*last {
                    for &r in by_key.get(&(*chain, n)).map_or(&[][..], |v| v) {
                        s.residues.ss[r] = *ss;
                        s.residues.ss_id[r] = k as u32 + 1;
                    }
                }
            }
        } else {
            // No secondary structure in the file (typical for design
            // models): compute it, as ChimeraX does.
            crate::dssp::assign(s, &crate::dssp::DsspParams::default());
        }

        (s.bonds, s.bond_order) = compute_bonds(s, &self.explicit_bonds);
        s.apply_default_display(crate::color::model_color(0));
        self.s
    }
}

fn classify(s: &Structure, r: usize) -> (ResidueKind, u32) {
    let name = s.residues.name[r].as_str();
    let atoms = s.residues.atoms(r);
    let find = |n: &str| {
        atoms
            .clone()
            .find(|&a| s.atoms.name[a] == n)
            .map(|a| a as u32)
    };
    if is_water(name) {
        return (ResidueKind::Water, NONE);
    }
    if let Some(ca) = find("CA") {
        if amino_acid_letter(name).is_some() || (find("N").is_some() && find("C").is_some()) {
            return (ResidueKind::Protein, ca);
        }
    }
    if nucleotide_letter(name).is_some() {
        if let Some(p) = find("C4'").or_else(|| find("P")) {
            return (ResidueKind::Nucleic, p);
        }
    }
    (ResidueKind::Other, NONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec<'a>(chain: &'a str, res: &'a str, num: i32, atom: &'a str, x: f32) -> AtomRecord<'a> {
        AtomRecord {
            chain_id: chain,
            residue_name: res,
            residue_number: num,
            insertion: b' ',
            atom_name: atom,
            element: Element::from_symbol(&atom[..1]),
            coord: Vec3::new(x, 0.0, 0.0),
            bfactor: num as f32,
            occupancy: 1.0,
            hetero: false,
        }
    }

    #[test]
    fn subset_keeps_chains_bonds_and_display() {
        let mut b = StructureBuilder::new("t");
        for (i, atom) in ["N", "CA", "C"].iter().enumerate() {
            b.add_atom(rec("A", "GLY", 1, atom, i as f32 * 1.4));
        }
        for (i, atom) in ["N", "CA", "C"].iter().enumerate() {
            b.add_atom(rec("B", "ALA", 1, atom, 10.0 + i as f32 * 1.4));
        }
        let mut s = b.finish();
        s.display.atom_color[4] = [1, 2, 3, 255];
        s.display.labels.push(Label {
            target: LabelTarget::Residue(1),
            text: "x".into(),
            color: None,
            size: 18.0,
        });
        let b_only = s.subset(&s.chain_mask(&["B".to_string()]));
        assert_eq!(
            (
                b_only.atoms.len(),
                b_only.residues.len(),
                b_only.chains.len()
            ),
            (3, 1, 1)
        );
        assert_eq!(b_only.chains.id[0], "B");
        assert_eq!(b_only.residues.principal[0], 1);
        assert_eq!(b_only.bonds, vec![[0, 1], [1, 2]]);
        assert_eq!(b_only.display.atom_color[1], [1, 2, 3, 255]);
        assert_eq!(b_only.display.labels[0].target, LabelTarget::Residue(0));
        assert_eq!(b_only.atoms.coord[0].x, 10.0);
        let all = s.subset(&vec![true; s.atoms.len()]);
        assert_eq!(all.bonds, s.bonds);
        assert_eq!(all.residues.atom_start, s.residues.atom_start);
        assert_eq!(all.chains.residue_start, s.chains.residue_start);
    }

    #[test]
    fn builder_groups_residues_and_chains() {
        let mut b = StructureBuilder::new("t");
        for (i, atom) in ["N", "CA", "C"].iter().enumerate() {
            b.add_atom(rec("A", "GLY", 1, atom, i as f32 * 1.4));
        }
        for (i, atom) in ["N", "CA", "C"].iter().enumerate() {
            b.add_atom(rec("A", "ALA", 2, atom, 5.0 + i as f32 * 1.4));
        }
        b.add_atom(rec("B", "HOH", 1, "O", 20.0));
        b.add_atom(rec("A", "HOH", 3, "O", 30.0));
        let s = b.finish();
        assert_eq!(s.atoms.len(), 8);
        assert_eq!(s.residues.len(), 4);
        assert_eq!(s.chains.len(), 3); // A, B, A again
        assert_eq!(s.chains.residues(0), 0..2);
        assert_eq!(s.residues.atoms(1), 3..6);
        assert_eq!(s.residues.kind[0], ResidueKind::Protein);
        assert_eq!(s.residues.principal[1], 4);
        assert_eq!(s.residues.kind[2], ResidueKind::Water);
        assert_eq!(s.residues.letter(1), b'A');
        assert!(s.display.ribbon_shown[0]);
        assert!(!s.display.atom_shown[7]);
        // Labels: hidden water residue 3 is not visible; residue 0 is.
        assert!(s.label_visible(LabelTarget::Residue(0)));
        assert!(!s.label_visible(LabelTarget::Residue(2)));
        assert_eq!(s.default_label_text(LabelTarget::Residue(1)), "ALA 2");
    }
}
