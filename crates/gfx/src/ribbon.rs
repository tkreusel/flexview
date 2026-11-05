//! Ribbon (cartoon) meshes, built on the CPU from principal atoms.
//!
//! Each run of connected polymer residues becomes one Catmull-Rom spline
//! through the principal atoms (CA / C4'). The cross-section frame comes
//! from the carbonyl C=O direction, which lies in the sheet plane for
//! strands and along the axis for helices, so strands come out flat and
//! helices as the familiar twisted ribbon. Sizes and cross-sections come
//! from the structure's [`RibbonStyle`] (`cartoon style`); by default
//! (half sizes in Å) they follow ChimeraX for helices, while strands and
//! coils are a little thicker and arrowheads a little smaller (ChimeraX:
//! strand 1.0 × 0.2, coil 0.2, arrow 2.0):
//!
//! | class   | shape            | half width × half thickness |
//! |---------|------------------|-----------------------------|
//! | helix   | ellipse          | 1.0 × 0.2                   |
//! | strand  | rectangle, arrow | 1.0 × 0.25, arrow 1.7 → 0.25|
//! | coil    | circle           | 0.25                        |
//!
//! In tube mode, helices of 4 or more residues are round tubes along the
//! helix axis, and the neighboring coil runs on to the first and last
//! alpha carbon, which lie on the tube surface.
//!
//! Every residue gets its own rings, so each vertex belongs to exactly one
//! residue. The renderer looks colors up per residue, which lets a color
//! change skip rebuilding the mesh.

use bytemuck::{Pod, Zeroable};
use flexview_core::glam::Vec3;
use flexview_core::structure::NONE;
use flexview_core::{HelixMode, ResidueKind, RibbonStyle, SecStruct, SsStyle, Structure, XSection};

/// Barbell cross-sections: bar thickness relative to the round ends.
const BAR_SCALE: f32 = 0.5;

/// Longest principal-atom distance that still counts as connected
/// (longer means missing residues, which break the ribbon).
const MAX_GAP_PROTEIN: f32 = 4.5;
const MAX_GAP_NUCLEIC: f32 = 8.0;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct RibbonVertex {
    pub pos: [f32; 3],
    /// Unit normal as snorm8 (xyz, w unused).
    pub normal: [i8; 4],
    /// Residue index in the structure (per-residue color/flags lookup).
    pub residue: u32,
}

#[derive(Default, Debug)]
pub struct RibbonMesh {
    pub vertices: Vec<RibbonVertex>,
    pub indices: Vec<u32>,
}

/// Mesh resolution. Chosen from the total residue count of the scene so
/// that 100 designs of 1000 residues stay within a few million vertices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lod {
    /// Spline segments per residue.
    pub divisions: u32,
    /// Vertices around round cross-sections.
    pub sides: u32,
}

impl Lod {
    /// Detail for a model whose residues span `px_per_residue` pixels on
    /// screen: a spline segment every ~3 pixels, round sections with more
    /// sides when the 2 Å wide helix ribbon is large on screen.
    pub fn for_screen(px_per_residue: f32) -> Lod {
        let ribbon_px = px_per_residue * 2.0 / 3.8;
        Lod {
            divisions: (px_per_residue / 3.0).round().clamp(2.0, 12.0) as u32,
            sides: if ribbon_px >= 16.0 {
                12
            } else if ribbon_px >= 6.0 {
                8
            } else {
                6
            },
        }
    }

    /// The lower detail of the two in each respect.
    pub fn min(self, other: Lod) -> Lod {
        Lod {
            divisions: self.divisions.min(other.divisions),
            sides: self.sides.min(other.sides),
        }
    }

    /// Different enough from `current` to be worth rebuilding the mesh
    /// (hysteresis, so zooming a little does not rebuild).
    pub fn differs_from(self, current: Lod) -> bool {
        let (a, b) = (self.divisions as f32, current.divisions as f32);
        let divisions = a > b * 1.4 || a < b / 1.4;
        // Sides 6 / 8 / 12: one step alone is not worth a rebuild.
        let sides = self.sides.abs_diff(current.sides) > 4;
        divisions || sides
    }

    /// About 300k spline segments in total: 12 per residue up to 25k
    /// residues, 2 per residue (and hexagonal tubes) at 100 tiled designs
    /// of 1000 residues, where a residue covers only a pixel or two.
    pub fn for_total_residues(total: usize) -> Lod {
        Lod {
            divisions: (300_000 / total.max(1)).clamp(2, 12) as u32,
            sides: match total {
                0..=20_000 => 12,
                20_001..=60_000 => 8,
                _ => 6,
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Round,
    Square,
    Barbell,
}

pub fn build(st: &Structure, lod: Lod) -> RibbonMesh {
    let mut mesh = RibbonMesh::default();
    let mut run: Vec<usize> = Vec::new();
    for c in 0..st.chains.len() {
        for r in st.chains.residues(c) {
            if !has_ribbon(st, r) {
                flush(st, &mut run, lod, &mut mesh);
                continue;
            }
            if let Some(&prev) = run.last() {
                if !connected(st, prev, r) {
                    flush(st, &mut run, lod, &mut mesh);
                }
            }
            run.push(r);
        }
        flush(st, &mut run, lod, &mut mesh);
    }
    mesh
}

fn has_ribbon(st: &Structure, r: usize) -> bool {
    st.display.ribbon_shown[r]
        && st.residues.kind[r].is_polymer()
        && st.residues.principal[r] != NONE
}

fn connected(st: &Structure, a: usize, b: usize) -> bool {
    let kind = st.residues.kind[b];
    if st.residues.kind[a] != kind {
        return false;
    }
    let max = if kind == ResidueKind::Nucleic {
        MAX_GAP_NUCLEIC
    } else {
        MAX_GAP_PROTEIN
    };
    let pa = st.atoms.coord[st.residues.principal[a] as usize];
    let pb = st.atoms.coord[st.residues.principal[b] as usize];
    pa.distance(pb) <= max
}

fn flush(st: &Structure, run: &mut Vec<usize>, lod: Lod, mesh: &mut RibbonMesh) {
    if run.len() >= 2 {
        Segment::new(st, run).emit(lod, mesh);
    }
    run.clear();
}

fn find_atom(st: &Structure, r: usize, name: &str) -> Option<Vec3> {
    st.residues
        .atoms(r)
        .find(|&a| st.atoms.name[a] == name)
        .map(|a| st.atoms.coord[a])
}

/// Any unit vector perpendicular to `v`.
fn perpendicular(v: Vec3) -> Vec3 {
    let other = if v.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    v.cross(other).normalize_or(Vec3::Z)
}

struct Segment {
    residues: Vec<usize>,
    class: Vec<Class>,
    points: Vec<Vec3>,
    guides: Vec<Vec3>,
    /// Secondary-structure element id per residue (`Residues::ss_id`):
    /// neighboring residues belong to the same helix or strand only if
    /// class and element match.
    elem: Vec<u32>,
    /// Point on the local helix axis for residues in helices of 4 or more
    /// residues: between two such residues the path turns around the axis
    /// (see [`Segment::eval`]).
    axis: Vec<Option<Vec3>>,
    /// Residue is drawn as part of a helix tube (tube mode, axis known).
    tube: Vec<bool>,
    style: RibbonStyle,
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Coil,
    Helix,
    Strand,
    Nucleic,
}

impl Segment {
    fn new(st: &Structure, residues: &[usize]) -> Segment {
        let n = residues.len();
        let class: Vec<Class> = residues
            .iter()
            .map(|&r| match (st.residues.kind[r], st.residues.ss[r]) {
                (ResidueKind::Nucleic, _) => Class::Nucleic,
                (_, SecStruct::Helix) => Class::Helix,
                (_, SecStruct::Strand) => Class::Strand,
                _ => Class::Coil,
            })
            .collect();
        let elem: Vec<u32> = residues.iter().map(|&r| st.residues.ss_id[r]).collect();
        let same = |a: usize, b: usize| class[a] == class[b] && elem[a] == elem[b];
        let raw: Vec<Vec3> = residues
            .iter()
            .map(|&r| st.atoms.coord[st.residues.principal[r] as usize])
            .collect();

        // Straighten the pleat out of strands, as ChimeraX does.
        let interior = |i: usize| {
            i > 0 && i + 1 < n && class[i] == Class::Strand && same(i - 1, i) && same(i, i + 1)
        };
        let mut points = raw.clone();
        for i in (0..n).filter(|&i| interior(i)) {
            points[i] = raw[i - 1] * 0.25 + raw[i] * 0.5 + raw[i + 1] * 0.25;
        }
        // Strand ends have only one strand neighbor; the pleat alternates,
        // so undo the neighbor's correction mirrored. Without this the
        // arrowhead (and the strand start) bends off the strand axis.
        for i in (0..n).filter(|&i| class[i] == Class::Strand && !interior(i)) {
            let neighbor = [i.wrapping_sub(1), i + 1]
                .into_iter()
                .find(|&k| k < n && interior(k));
            if let Some(k) = neighbor {
                points[i] = raw[i] - (points[k] - raw[k]);
            }
        }

        let mut guides = Vec::with_capacity(n);
        let mut prev: Option<Vec3> = None;
        for i in 0..n {
            let tangent =
                (points[(i + 1).min(n - 1)] - points[i.saturating_sub(1)]).normalize_or(Vec3::X);
            let r = residues[i];
            let from_atoms = match class[i] {
                Class::Nucleic => find_atom(st, r, "C1'").map(|c1| c1 - raw[i]),
                _ => match (find_atom(st, r, "C"), find_atom(st, r, "O")) {
                    (Some(c), Some(o)) => Some(o - c),
                    _ => None,
                },
            };
            let curvature = if i > 0 && i + 1 < n {
                Some((points[i - 1] + points[i + 1]) * 0.5 - points[i])
            } else {
                None
            };
            let mut g = [from_atoms, curvature, prev]
                .into_iter()
                .flatten()
                .map(|g| g - tangent * g.dot(tangent))
                .find(|g| g.length_squared() > 1e-6)
                .map_or_else(|| perpendicular(tangent), Vec3::normalize);
            if prev.is_some_and(|p| p.dot(g) < 0.0) {
                g = -g;
            }
            prev = Some(g);
            guides.push(g);
        }
        // The last residue's C=O is unreliable: at the C-terminus it is a
        // freely rotating carboxylate, which can turn the final strand arrow
        // edge-on. Continue the orientation of the residue before it.
        if n >= 2 {
            guides[n - 1] = guides[n - 2];
        }
        // Strands: average each orientation with its neighbors so the sheet
        // twists smoothly instead of wobbling with every carbonyl.
        let raw_guides = guides.clone();
        for i in 1..n.saturating_sub(1) {
            if class[i] == Class::Strand {
                let side = |k: usize| {
                    if same(k, i) {
                        raw_guides[k]
                    } else {
                        Vec3::ZERO
                    }
                };
                let g = side(i - 1) + raw_guides[i] * 2.0 + side(i + 1);
                if let Some(g) = g.try_normalize() {
                    guides[i] = g;
                }
            }
        }

        let axis = helix_axis(&class, &elem, &points);
        let style = st.display.ribbon_style;
        let tube = axis
            .iter()
            .map(|a| a.is_some() && style.helix_mode == HelixMode::Tube)
            .collect();
        Segment {
            residues: residues.to_vec(),
            class,
            elem,
            points,
            guides,
            axis,
            tube,
            style,
        }
    }

    fn n(&self) -> usize {
        self.points.len()
    }

    fn ctrl(&self, i: isize) -> Vec3 {
        let n = self.n() as isize;
        if i < 0 {
            self.points[0] * 2.0 - self.points[1]
        } else if i >= n {
            self.points[(n - 1) as usize] * 2.0 - self.points[(n - 2) as usize]
        } else {
            self.points[i as usize]
        }
    }

    /// Position and tangent of the path at parameter `t` (residue index
    /// units, 0..n-1), plus the segment index and fraction.
    ///
    /// Inside helices the path turns around the helix axis (cylindrical
    /// interpolation), so it looks round when seen down the axis. A
    /// Catmull-Rom spline through the CAs, 100° apart, cuts each turn short
    /// and gives a polygon with a corner at every residue. Elsewhere it is
    /// Catmull-Rom.
    ///
    /// Beyond the first and last residue (half a residue on each side, so
    /// end residues get as much ribbon as the others and terminal strand
    /// arrows are complete) the path continues straight along the end
    /// tangent.
    fn eval(&self, t: f32) -> (Vec3, Vec3, usize, f32) {
        let last = (self.n() - 1) as f32;
        let end_segment = if t < 0.0 { 0 } else { self.n() - 2 };
        let helical_end = self.axis[end_segment].is_some() && self.axis[end_segment + 1].is_some();
        // Helices keep turning about their axis; everything else goes straight.
        if (t < 0.0 || t > last) && !helical_end {
            let edge = t.clamp(0.0, last);
            let (p, tan, j, u) = self.eval_inner(edge);
            return (p + tan * (t - edge), tan, j, u);
        }
        self.eval_inner(t)
    }

    fn eval_inner(&self, t: f32) -> (Vec3, Vec3, usize, f32) {
        let j = (t.floor() as isize).clamp(0, self.n() as isize - 2);
        let u = t - j as f32;
        let ju = j as usize;
        if let (Some(a0), Some(a1)) = (self.axis[ju], self.axis[ju + 1]) {
            let at = |u: f32| self.helical(ju, a0, a1, u);
            let h = 1e-3;
            let tan = (at(u + h) - at(u - h)) / (2.0 * h);
            return (at(u), tan, ju, u.clamp(0.0, 1.0));
        }
        let (pos, tan) = catmull_rom(
            [
                self.ctrl(j - 1),
                self.ctrl(j),
                self.ctrl(j + 1),
                self.ctrl(j + 2),
            ],
            u,
        );
        (pos, tan, j as usize, u)
    }

    /// First and last residue of the helix or strand containing `i`.
    fn element(&self, i: usize) -> (usize, usize) {
        let (mut s, mut e) = (i, i);
        while s > 0 && self.same(s - 1, i) {
            s -= 1;
        }
        while e + 1 < self.n() && self.same(e + 1, i) {
            e += 1;
        }
        (s, e)
    }

    /// Like [`Self::eval`] for residue `i` of a helix tube: a spline
    /// through the helix axis points, straight beyond its ends.
    fn eval_tube(&self, i: usize, t: f32) -> (Vec3, Vec3, usize, f32) {
        let (s, e) = self.element(i);
        let axis: Vec<Vec3> = (s..=e)
            .map(|k| self.axis[k].unwrap_or(self.points[k]))
            .collect();
        let m = axis.len() as isize;
        let ctrl = |k: isize| {
            if k < 0 {
                axis[0] * 2.0 - axis[1]
            } else if k >= m {
                axis[m as usize - 1] * 2.0 - axis[m as usize - 2]
            } else {
                axis[k as usize]
            }
        };
        let local = t - s as f32;
        let edge = local.clamp(0.0, (m - 1) as f32);
        let j = (edge.floor() as isize).clamp(0, m - 2);
        let u = edge - j as f32;
        let (pos, tan) = catmull_rom([ctrl(j - 1), ctrl(j), ctrl(j + 1), ctrl(j + 2)], u);
        (pos + tan * (local - edge), tan, s + j as usize, u)
    }

    /// Point at fraction `u` between residues `j` and `j + 1` of a helix,
    /// rotating the radial vector about the axis from one CA to the next.
    fn helical(&self, j: usize, a0: Vec3, a1: Vec3, u: f32) -> Vec3 {
        let w = (a1 - a0).normalize_or(Vec3::Z);
        let r0 = self.points[j] - a0;
        let r1 = self.points[j + 1] - a1;
        // Radial parts (perpendicular to the axis) and axial leftovers.
        let p0 = r0 - w * r0.dot(w);
        let p1 = r1 - w * r1.dot(w);
        let angle = p0.cross(p1).dot(w).atan2(p0.dot(p1));
        let (sin, cos) = (angle * u).sin_cos();
        let dir = (p0 * cos + w.cross(p0) * sin).normalize_or(p0);
        let len = p0.length() + (p1.length() - p0.length()) * u;
        let axial = w * (r0.dot(w) + (r1.dot(w) - r0.dot(w)) * u);
        a0.lerp(a1, u) + dir * len + axial
    }

    /// Residues `a` and `b` are in the same helix or strand (or both coil).
    fn same(&self, a: usize, b: usize) -> bool {
        self.class[a] == self.class[b] && self.elem[a] == self.elem[b]
    }

    /// The tube is cut (and capped) between neighbors `a` and `b`: where the
    /// cross-section shape changes, and between two different strands, so
    /// each strand ends in its own arrow.
    fn breaks(&self, a: usize, b: usize) -> bool {
        self.shape(a) != self.shape(b)
            || (self.shape(a) != Shape::Round && !self.same(a, b))
            || ((self.tube[a] || self.tube[b]) && !self.same(a, b))
    }

    fn ss_style(&self, i: usize) -> &SsStyle {
        match self.class[i] {
            Class::Coil => &self.style.coil,
            Class::Helix => &self.style.helix,
            Class::Strand => &self.style.strand,
            Class::Nucleic => &self.style.nucleic,
        }
    }

    fn shape(&self, i: usize) -> Shape {
        if self.tube[i] {
            return Shape::Round;
        }
        match (self.ss_style(i).xsection, self.class[i]) {
            (XSection::Oval, _) => Shape::Round,
            (XSection::Rectangle, _) => Shape::Square,
            (XSection::Barbell, Class::Helix | Class::Strand) => Shape::Barbell,
            (XSection::Barbell, _) => Shape::Round,
        }
    }

    /// Half width and half thickness at parameter `t` within residue `i`.
    fn size(&self, i: usize, t: f32) -> (f32, f32) {
        let half = |s: &SsStyle| (s.width * 0.5, s.thickness * 0.5);
        let coil = self.style.coil.thickness * 0.5;
        if self.tube[i] {
            let r = self.style.tube_radius.unwrap_or(HELIX_RADIUS);
            return (r, r);
        }
        // Arrowhead over the last residue: tapers from the base to the tip.
        let arrow = |s: &SsStyle| {
            let (w, h) = half(s);
            let f = (t - (i as f32 - 0.5)).clamp(0.0, 1.0);
            let base = w * s.arrow_scale;
            (base + (coil - base) * f, h)
        };
        match self.class[i] {
            Class::Coil => (coil, coil),
            Class::Nucleic => {
                let r = self.style.nucleic.thickness * 0.5;
                (r, r)
            }
            Class::Strand => {
                let s = &self.style.strand;
                if s.arrow && self.element(i).1 == i {
                    arrow(s)
                } else {
                    half(s)
                }
            }
            Class::Helix => {
                let s = &self.style.helix;
                let (first, last) = self.element(i);
                if s.arrow && last == i && first < last {
                    return arrow(s);
                }
                let d = (t - (first as f32 - 0.5)).min(last as f32 + 0.5 - t);
                let f = smoothstep(d.clamp(0.0, 1.0));
                let (w, h) = half(s);
                (coil + (w - coil) * f, coil + (h - coil) * f)
            }
        }
    }

    fn emit(&self, lod: Lod, mesh: &mut RibbonMesh) {
        let n = self.n();
        let div = lod.divisions.max(1);
        let mut prev_normal = self.guides[0];
        for i in 0..n {
            let shape = self.shape(i);
            // Next to a helix tube the coil runs on to the alpha carbon on
            // the tube surface.
            let t0 = i as f32
                - if !self.tube[i] && i > 0 && self.tube[i - 1] {
                    1.0
                } else {
                    0.5
                };
            let t1 = i as f32
                + if !self.tube[i] && i + 1 < n && self.tube[i + 1] {
                    1.0
                } else {
                    0.5
                };
            let residue = self.residues[i] as u32;
            let mut prev_ring: Option<u32> = None;
            let mut frame = (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
            for k in 0..=div {
                let t = t0 + (t1 - t0) * k as f32 / div as f32;
                let (pos, tan, j, u) = if self.tube[i] {
                    self.eval_tube(i, t)
                } else {
                    self.eval(t)
                };
                let tan = tan.normalize_or(prev_normal.cross(Vec3::X).normalize_or(Vec3::X));
                let g = self.guides[j].lerp(self.guides[j + 1], u);
                let mut nrm = g - tan * g.dot(tan);
                if nrm.length_squared() < 1e-8 {
                    nrm = prev_normal - tan * prev_normal.dot(tan);
                }
                let nrm = nrm.normalize_or(perpendicular(tan));
                prev_normal = nrm;
                let bin = tan.cross(nrm);
                let (a, b) = self.size(i, t);
                let ring = mesh.vertices.len() as u32;
                push_ring(mesh, shape, lod.sides, pos, nrm, bin, a, b, residue);
                if let Some(p) = prev_ring {
                    connect(mesh, shape, lod.sides, p, ring);
                }
                prev_ring = Some(ring);
                if k == 0 {
                    let starts_piece = i == 0 || self.breaks(i - 1, i);
                    if starts_piece {
                        push_cap(mesh, shape, lod.sides, pos, nrm, bin, -tan, a, b, residue);
                    }
                }
                frame = (pos, nrm, bin, tan);
            }
            let ends_piece = i + 1 == n || self.breaks(i, i + 1);
            if ends_piece {
                let (pos, nrm, bin, tan) = frame;
                let (a, b) = self.size(i, t1);
                push_cap(mesh, shape, lod.sides, pos, nrm, bin, tan, a, b, residue);
            }
        }
    }
}

/// Typical distance of CA atoms from the axis of an α-helix (Å).
const HELIX_RADIUS: f32 = 2.3;

/// Local axis points for helices of at least 4 residues. For an interior
/// residue the axis lies along the bisector of the directions to its two
/// neighbors; end residues extrapolate, and the result is smoothed.
fn helix_axis(class: &[Class], elem: &[u32], points: &[Vec3]) -> Vec<Option<Vec3>> {
    let n = points.len();
    let mut axis = vec![None; n];
    let mut s = 0;
    while s < n {
        if class[s] != Class::Helix {
            s += 1;
            continue;
        }
        let mut e = s;
        while e + 1 < n && class[e + 1] == Class::Helix && elem[e + 1] == elem[s] {
            e += 1;
        }
        if e - s + 1 >= 4 {
            let mut a: Vec<Vec3> = (s..=e)
                .map(|i| {
                    let i = i.clamp(s + 1, e - 1);
                    let b = (points[i - 1] - points[i]) + (points[i + 1] - points[i]);
                    points[i] + b.normalize_or(Vec3::ZERO) * HELIX_RADIUS
                })
                .collect();
            // Ends: continue the axis of the neighbors instead of reusing them.
            let m = a.len();
            a[0] = a[1] * 2.0 - a[2];
            a[m - 1] = a[m - 2] * 2.0 - a[m - 3];
            let raw = a.clone();
            for k in 1..m - 1 {
                a[k] = (raw[k - 1] + raw[k] * 2.0 + raw[k + 1]) * 0.25;
            }
            for (k, p) in a.into_iter().enumerate() {
                axis[s + k] = Some(p);
            }
        }
        s = e + 1;
    }
    axis
}

/// Catmull-Rom point and derivative between `p[1]` and `p[2]`.
fn catmull_rom(p: [Vec3; 4], u: f32) -> (Vec3, Vec3) {
    let [p0, p1, p2, p3] = p;
    let a = p1 * 2.0;
    let b = p2 - p0;
    let c = p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3;
    let d = -p0 + p1 * 3.0 - p2 * 3.0 + p3;
    let pos = (a + b * u + c * (u * u) + d * (u * u * u)) * 0.5;
    let tan = (b + c * (2.0 * u) + d * (3.0 * u * u)) * 0.5;
    (pos, tan)
}

fn smoothstep(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}

pub(crate) fn pack_normal(n: Vec3) -> [i8; 4] {
    let q = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
    [q(n.x), q(n.y), q(n.z), 0]
}

fn vertex(pos: Vec3, normal: Vec3, residue: u32) -> RibbonVertex {
    RibbonVertex {
        pos: pos.to_array(),
        normal: pack_normal(normal),
        residue,
    }
}

/// Points per round end of a barbell cross-section.
fn barbell_arc(sides: u32) -> u32 {
    (sides / 2 + 1).max(4)
}

/// Barbell geometry for half sizes `a` × `b`: center of the right round
/// end, bar half thickness, and where the bar meets the right end.
fn barbell(a: f32, b: f32) -> (f32, f32, f32, f32) {
    let cx = (a - b).max(0.0);
    let h = b * BAR_SCALE;
    let alpha = BAR_SCALE.asin();
    let jx = (cx - b * alpha.cos()).max(0.0);
    (cx, h, alpha, jx)
}

/// Points of a circle (counterclockwise) for caps.
fn circle(cx: f32, r: f32, sides: u32) -> Vec<(f32, f32)> {
    (0..sides)
        .map(|k| {
            let (s, c) = (std::f32::consts::TAU * k as f32 / sides as f32).sin_cos();
            (cx + r * c, r * s)
        })
        .collect()
}

/// Outline points and normals of a cross-section, counterclockwise about
/// the tangent (from `nrm` toward `bin`).
fn outline(shape: Shape, sides: u32, a: f32, b: f32) -> Vec<((f32, f32), (f32, f32))> {
    match shape {
        Shape::Round => (0..sides)
            .map(|k| {
                let th = std::f32::consts::TAU * k as f32 / sides as f32;
                let (s, c) = th.sin_cos();
                ((a * c, b * s), (b * c, a * s))
            })
            .collect(),
        Shape::Barbell => {
            use std::f32::consts::{PI, TAU};
            let (cx, h, alpha, jx) = barbell(a, b);
            let m = barbell_arc(sides);
            let arc = |center: f32, from: f32, to: f32| {
                (0..m).map(move |k| {
                    let th = from + (to - from) * k as f32 / (m - 1) as f32;
                    let (s, c) = th.sin_cos();
                    ((center + b * c, b * s), (c, s))
                })
            };
            let mut v: Vec<_> = arc(cx, alpha - PI, PI - alpha).collect();
            v.extend([((jx, h), (0.0, 1.0)), ((-jx, h), (0.0, 1.0))]);
            v.extend(arc(-cx, alpha, TAU - alpha));
            v.extend([((-jx, -h), (0.0, -1.0)), ((jx, -h), (0.0, -1.0))]);
            v
        }
        Shape::Square => {
            let corners = [(a, b), (-a, b), (-a, -b), (a, -b)];
            let normals = [(0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (1.0, 0.0)];
            (0..4)
                .flat_map(|f| {
                    let n = normals[f];
                    [(corners[f], n), (corners[(f + 1) % 4], n)]
                })
                .collect()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_ring(
    mesh: &mut RibbonMesh,
    shape: Shape,
    sides: u32,
    pos: Vec3,
    nrm: Vec3,
    bin: Vec3,
    a: f32,
    b: f32,
    residue: u32,
) {
    for ((x, y), (nx, ny)) in outline(shape, sides, a, b) {
        let normal = (nrm * nx + bin * ny).normalize_or(nrm);
        mesh.vertices
            .push(vertex(pos + nrm * x + bin * y, normal, residue));
    }
}

/// Triangles between two consecutive rings starting at vertex `a` and `b`.
fn connect(mesh: &mut RibbonMesh, shape: Shape, sides: u32, a: u32, b: u32) {
    let quad = |mesh: &mut RibbonMesh, k: u32, k1: u32| {
        mesh.indices
            .extend_from_slice(&[a + k, a + k1, b + k1, a + k, b + k1, b + k]);
    };
    match shape {
        Shape::Round => {
            for k in 0..sides {
                quad(mesh, k, (k + 1) % sides);
            }
        }
        Shape::Square => {
            for f in 0..4 {
                quad(mesh, 2 * f, 2 * f + 1);
            }
        }
        Shape::Barbell => {
            // Arc, bar, arc, bar: consecutive points within each part.
            let m = barbell_arc(sides);
            for start in [0, m, m + 2, 2 * m + 2] {
                let len = if start == 0 || start == m + 2 { m } else { 2 };
                for k in start..start + len - 1 {
                    quad(mesh, k, k + 1);
                }
            }
        }
    }
}

/// Flat end cap facing `facing` (±tangent).
#[allow(clippy::too_many_arguments)]
fn push_cap(
    mesh: &mut RibbonMesh,
    shape: Shape,
    sides: u32,
    pos: Vec3,
    nrm: Vec3,
    bin: Vec3,
    facing: Vec3,
    a: f32,
    b: f32,
    residue: u32,
) {
    // Convex pieces (counterclockwise), each a triangle fan.
    let pieces: Vec<Vec<(f32, f32)>> = match shape {
        Shape::Round => vec![
            outline(shape, sides, a, b)
                .into_iter()
                .map(|(p, _)| p)
                .collect(),
        ],
        Shape::Square => vec![vec![(a, b), (-a, b), (-a, -b), (a, -b)]],
        Shape::Barbell => {
            let (cx, h, _, _) = barbell(a, b);
            vec![
                circle(cx, b, sides),
                circle(-cx, b, sides),
                vec![(cx, h), (-cx, h), (-cx, -h), (cx, -h)],
            ]
        }
    };
    // The outline runs counterclockwise about the tangent.
    let forward = facing.dot(nrm.cross(bin)) > 0.0;
    for pts in pieces {
        let (sx, sy) = pts.iter().fold((0.0, 0.0), |(x, y), p| (x + p.0, y + p.1));
        let (cx, cy) = (sx / pts.len() as f32, sy / pts.len() as f32);
        let center = mesh.vertices.len() as u32;
        mesh.vertices
            .push(vertex(pos + nrm * cx + bin * cy, facing, residue));
        for (x, y) in &pts {
            mesh.vertices
                .push(vertex(pos + nrm * x + bin * y, facing, residue));
        }
        let m = pts.len() as u32;
        for k in 0..m {
            let (p, q) = (center + 1 + k, center + 1 + (k + 1) % m);
            if forward {
                mesh.indices.extend_from_slice(&[center, p, q]);
            } else {
                mesh.indices.extend_from_slice(&[center, q, p]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexview_core::{AtomRecord, Element, StructureBuilder};

    const COIL: (f32, f32) = (0.25, 0.25);
    const HELIX: (f32, f32) = (1.0, 0.2);
    const STRAND: (f32, f32) = (1.0, 0.25);
    const ARROW_BASE: f32 = 1.7;
    const ARROW_TIP: f32 = 0.25;

    /// A chain of ALA backbones (N, CA, C, O) from CA positions and C=O
    /// directions, with secondary structure `ss` for residues `ss_range`.
    fn chain(cas: &[Vec3], co: &[Vec3], ss: Option<(SecStruct, i32, i32)>) -> Structure {
        let mut b = StructureBuilder::new("t");
        for (i, (&ca, &o_dir)) in cas.iter().zip(co).enumerate() {
            let c = ca + Vec3::new(0.5, 0.5, 0.8);
            for (name, el, p) in [
                ("N", Element::N, ca - Vec3::new(0.5, 0.5, 0.5)),
                ("CA", Element::C, ca),
                ("C", Element::C, c),
                ("O", Element::O, c + o_dir * 1.2),
            ] {
                b.add_atom(AtomRecord {
                    chain_id: "A",
                    residue_name: "ALA",
                    residue_number: i as i32 + 1,
                    insertion: b' ',
                    atom_name: name,
                    element: el,
                    coord: p,
                    bfactor: 0.0,
                    occupancy: 1.0,
                    hetero: false,
                });
            }
        }
        if let Some((ss, first, last)) = ss {
            b.add_ss_range(ss, "A", first, last);
        }
        b.finish()
    }

    /// An ideal-ish α-helix: CA on a 2.3 Å radius helix, 1.5 Å rise, 100° per residue.
    fn helix(n: i32, ss: Option<SecStruct>) -> Structure {
        let cas: Vec<Vec3> = (0..n)
            .map(|i| {
                let th = (i as f32 * 100f32).to_radians();
                Vec3::new(2.3 * th.cos(), 2.3 * th.sin(), 1.5 * i as f32)
            })
            .collect();
        let co = vec![Vec3::Z; n as usize];
        chain(&cas, &co, ss.map(|ss| (ss, 1, n)))
    }

    /// A pleated strand along +x: CAs zigzag ±0.9 Å in y, C=O alternate in ±z.
    /// Residues `first..=n` are strand; the chain ends with the strand.
    fn strand(n: i32, first: i32) -> Structure {
        let cas: Vec<Vec3> = (0..n)
            .map(|i| Vec3::new(3.3 * i as f32, if i % 2 == 0 { 0.9 } else { -0.9 }, 0.0))
            .collect();
        let co: Vec<Vec3> = (0..n)
            .map(|i| if i % 2 == 0 { Vec3::Z } else { -Vec3::Z })
            .collect();
        chain(&cas, &co, Some((SecStruct::Strand, first, n)))
    }

    fn check(mesh: &RibbonMesh) {
        assert!(!mesh.indices.is_empty());
        assert_eq!(mesh.indices.len() % 3, 0);
        let nv = mesh.vertices.len() as u32;
        assert!(mesh.indices.iter().all(|&i| i < nv));
        assert!(
            mesh.vertices
                .iter()
                .all(|v| v.pos.iter().all(|c| c.is_finite()))
        );
    }

    #[test]
    fn coil_and_helix_meshes_are_valid() {
        let lod = Lod {
            divisions: 4,
            sides: 8,
        };
        for ss in [None, Some(SecStruct::Helix), Some(SecStruct::Strand)] {
            let st = helix(10, ss);
            let mesh = build(&st, lod);
            check(&mesh);
            // Every residue contributes vertices.
            for r in 0..10u32 {
                assert!(mesh.vertices.iter().any(|v| v.residue == r));
            }
        }
    }

    #[test]
    fn hidden_residues_and_gaps_break_the_ribbon() {
        let lod = Lod {
            divisions: 2,
            sides: 4,
        };
        let mut st = helix(10, None);
        let full = build(&st, lod).vertices.len();
        st.display.ribbon_shown[4] = false;
        let broken = build(&st, lod);
        check(&broken);
        assert!(broken.vertices.iter().all(|v| v.residue != 4));
        assert!(broken.vertices.len() < full);
        st.display.ribbon_shown.iter_mut().for_each(|s| *s = false);
        assert!(build(&st, lod).vertices.is_empty());
    }

    #[test]
    fn helix_is_wider_than_coil() {
        let lod = Lod::for_total_residues(10);
        // Half extent of the cross-section through residue 5's CA.
        let extent = |st: &Structure| {
            let m = build(st, lod);
            let run: Vec<usize> = (0..st.residues.len()).collect();
            let (center, tan, _, _) = Segment::new(st, &run).eval(5.0);
            let tan = tan.normalize();
            m.vertices
                .iter()
                .filter(|v| v.residue == 5)
                .map(|v| Vec3::from(v.pos) - center)
                .filter(|d| d.dot(tan).abs() < 0.05)
                .map(Vec3::length)
                .fold(0.0f32, f32::max)
        };
        let coil = extent(&helix(10, None));
        let hel = extent(&helix(10, Some(SecStruct::Helix)));
        assert!((coil - COIL.0).abs() < 0.05, "{coil}");
        assert!((hel - HELIX.0).abs() < 0.05, "{hel}");
    }

    #[test]
    fn helix_path_is_round_along_the_axis() {
        // The test helix has its axis on z with every CA 2.3 Å from it. The
        // ribbon path between CAs must stay on that cylinder (seen down the
        // axis: a circle, not a polygon with a corner at each CA).
        let st = helix(12, Some(SecStruct::Helix));
        let run: Vec<usize> = (0..12).collect();
        let seg = Segment::new(&st, &run);
        for k in 0..=110 {
            let t = 0.5 + k as f32 * 0.1;
            let (p, _, _, _) = seg.eval(t);
            let r = (p.x * p.x + p.y * p.y).sqrt();
            assert!((r - 2.3).abs() < 0.08, "t {t}: radius {r}");
        }
    }

    #[test]
    fn terminal_strand_has_a_whole_straight_arrow() {
        // Chain ends with a strand: its arrowhead must taper all the way to
        // the tip (not stop halfway at the last CA) and follow the strand
        // axis without the pleat zigzag.
        let n = 8;
        let st = strand(n, 3);
        let mesh = build(&st, Lod::for_total_residues(8));
        check(&mesh);
        // The final cap is the last 5 vertices: center + 4 corners.
        let v = &mesh.vertices;
        let center = Vec3::from(v[v.len() - 5].pos);
        let tip_half_size = v[v.len() - 4..]
            .iter()
            .map(|c| Vec3::from(c.pos).distance(center))
            .fold(0.0f32, f32::max);
        let tip = Vec3::new(ARROW_TIP, STRAND.1, 0.0).length();
        assert!(
            (tip_half_size - tip).abs() < 0.05,
            "{tip_half_size} vs {tip}"
        );
        // The arrow extends half a residue beyond the last CA.
        let last_ca = st.atoms.coord[st.residues.principal[n as usize - 1] as usize];
        assert!(center.x > last_ca.x + 1.0, "{} vs {}", center.x, last_ca.x);

        let run: Vec<usize> = (0..n as usize).collect();
        let seg = Segment::new(&st, &run);
        for t in [n as f32 - 2.0, n as f32 - 1.5, n as f32 - 1.0] {
            let (p, _, _, _) = seg.eval(t);
            assert!(p.y.abs() < 0.15, "t {t}: pleat {}", p.y);
        }
    }

    #[test]
    fn terminal_carboxylate_does_not_turn_the_arrow() {
        // Sheet plane is x-z (C=O alternate in ±z). The last residue's C=O
        // points along y, as a rotated C-terminal carboxylate can; the
        // arrowhead must stay flat in the sheet plane, i.e. wide in z.
        let n = 8usize;
        let cas: Vec<Vec3> = (0..n)
            .map(|i| Vec3::new(3.3 * i as f32, if i % 2 == 0 { 0.9 } else { -0.9 }, 0.0))
            .collect();
        let mut co: Vec<Vec3> = (0..n)
            .map(|i| if i % 2 == 0 { Vec3::Z } else { -Vec3::Z })
            .collect();
        co[n - 1] = Vec3::Y;
        let st = chain(&cas, &co, Some((SecStruct::Strand, 3, n as i32)));
        let mesh = build(&st, Lod::for_total_residues(8));
        let last = (n - 1) as u32;
        let (mut dy, mut dz) = (0.0f32, 0.0f32);
        for v in mesh.vertices.iter().filter(|v| v.residue == last) {
            dy = dy.max(v.pos[1].abs());
            dz = dz.max(v.pos[2].abs());
        }
        assert!(
            dz > ARROW_BASE - 0.1,
            "arrow not wide in the sheet plane: {dz}"
        );
        assert!(dy < 0.5, "arrow turned out of the sheet plane: {dy}");
    }

    #[test]
    fn adjacent_strands_get_separate_arrows() {
        // Residues 1-8 strand, split into two elements (as 9rsa /A:105-113
        // and 114-119 from different sheets): the first ends in an arrow,
        // the second starts at full width.
        let mut st = strand(10, 1);
        st.residues.ss_id = vec![1, 1, 1, 1, 2, 2, 2, 2, 2, 2];
        let run: Vec<usize> = (0..10).collect();
        let seg = Segment::new(&st, &run);
        assert!((seg.size(3, 3.5).0 - ARROW_TIP).abs() < 1e-4);
        assert!((seg.size(3, 2.6).0 - ARROW_BASE).abs() < 0.2);
        assert_eq!(seg.size(4, 3.5).0, STRAND.0);
        assert!(seg.breaks(3, 4) && !seg.breaks(4, 5));
        check(&build(&st, Lod::for_total_residues(10)));
    }

    #[test]
    fn cartoon_styles_build_valid_meshes() {
        let lod = Lod {
            divisions: 4,
            sides: 8,
        };
        let mut st = helix(12, Some(SecStruct::Helix));
        // Coil residues on both ends so tubes have neighbors.
        st.residues.ss[0] = SecStruct::Coil;
        st.residues.ss[11] = SecStruct::Coil;
        let plain = build(&st, lod).vertices.len();
        for xs in [XSection::Rectangle, XSection::Barbell] {
            st.display.ribbon_style.helix.xsection = xs;
            let m = build(&st, lod);
            check(&m);
            assert_ne!(m.vertices.len(), plain);
        }
        st.display.ribbon_style.helix.xsection = XSection::Oval;
        st.display.ribbon_style.helix.arrow = true;
        let run: Vec<usize> = (0..12).collect();
        let seg = Segment::new(&st, &run);
        assert!((seg.size(10, 9.5).0 - 1.7).abs() < 1e-4, "helix arrow base");
        assert!(
            (seg.size(10, 10.5).0 - COIL.0).abs() < 1e-4,
            "helix arrow tip"
        );

        // Tube: every helix vertex 2.3 Å (the radius) from the z axis.
        st.display.ribbon_style.helix.arrow = false;
        st.display.ribbon_style.helix_mode = HelixMode::Tube;
        let m = build(&st, lod);
        check(&m);
        for v in m.vertices.iter().filter(|v| (3..=8).contains(&v.residue)) {
            let r = (v.pos[0] * v.pos[0] + v.pos[1] * v.pos[1]).sqrt();
            assert!(r < 2.3 + 0.35, "tube vertex {r} from the axis");
        }
        st.display.ribbon_style.tube_radius = Some(1.0);
        let m = build(&st, lod);
        let far = m
            .vertices
            .iter()
            .filter(|v| (3..=8).contains(&v.residue))
            .map(|v| (v.pos[0] * v.pos[0] + v.pos[1] * v.pos[1]).sqrt())
            .fold(0.0f32, f32::max);
        assert!(far < 1.4, "{far}");
    }

    #[test]
    fn real_structure() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/1a0m.pdb");
        let st = flexview_io::read_path(std::path::Path::new(path))
            .unwrap()
            .structure;
        let mesh = build(&st, Lod::for_total_residues(st.residues.len()));
        check(&mesh);
    }

    #[test]
    fn screen_lod() {
        let tiny = Lod::for_screen(1.0);
        let big = Lod::for_screen(80.0);
        assert_eq!((tiny.divisions, tiny.sides), (2, 6));
        assert_eq!((big.divisions, big.sides), (12, 12));
        assert!(!Lod::for_screen(30.0).differs_from(Lod::for_screen(33.0)));
        assert!(big.differs_from(tiny));
    }

    #[test]
    fn lod_budget() {
        let small = Lod::for_total_residues(300);
        let big = Lod::for_total_residues(100_000);
        assert_eq!(small.divisions, 12);
        assert!(big.divisions <= 3 && big.sides == 6);
    }
}
