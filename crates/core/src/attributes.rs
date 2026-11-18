//! Named numeric attributes of residues and models, and the color key.
//!
//! Residue attributes are built in (`bfactor`, `number`, `ss_type`,
//! `kdHydrophobicity`, …) or loaded (`Structure::residue_attrs`: `defattr`,
//! CSV/NPZ files, contact frequencies). Model attributes are scores
//! (`Model::scores`: score tables, AlphaFold confidence files) and a few
//! built-ins (`residues`, `plddt`, `rmsd`). `color byattribute`, atom
//! specs (`::name>x`, `##name>x`) and the model table read them here.

use crate::color::{Palette, Rgba};
use crate::residue::SecStruct;
use crate::scene::Model;
use crate::structure::{NONE, Structure};

/// Built-in residue attributes (ChimeraX names where one exists).
pub const RESIDUE_BUILTINS: &[&str] = &[
    "bfactor",
    "occupancy",
    "number",
    "ss_type",
    "ss_id",
    "kdHydrophobicity",
];

/// Built-in model attributes.
pub const MODEL_BUILTINS: &[&str] = &["residues", "atoms", "plddt", "rmsd"];

/// Exact name first, then case-insensitive.
fn find<'a, V>(map: &'a std::collections::BTreeMap<String, V>, name: &str) -> Option<&'a V> {
    map.get(name).or_else(|| {
        map.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    })
}

/// Whether `name` is a residue attribute of this structure (built-in or
/// loaded).
pub fn has_residue_attr(st: &Structure, name: &str) -> bool {
    name.eq_ignore_ascii_case("kd_hydrophobicity")
        || RESIDUE_BUILTINS
            .iter()
            .any(|b| b.eq_ignore_ascii_case(name))
        || find(&st.residue_attrs, name).is_some()
}

/// Value of a residue attribute; `None` when the residue has none (or the
/// attribute is unknown). Loaded attributes shadow built-ins of the same
/// name.
pub fn residue_value(st: &Structure, name: &str, r: usize) -> Option<f32> {
    if let Some(v) = find(&st.residue_attrs, name) {
        return v.get(r).copied().filter(|x| !x.is_nan());
    }
    let mean = |values: &[f32]| {
        let atoms = st.residues.atoms(r);
        let n = atoms.len();
        (n > 0).then(|| values[atoms].iter().sum::<f32>() / n as f32)
    };
    match name.to_ascii_lowercase().as_str() {
        "bfactor" => mean(&st.atoms.bfactor),
        "occupancy" => mean(&st.atoms.occupancy),
        "number" => Some(st.residues.number[r] as f32),
        "ss_type" => Some(match st.residues.ss[r] {
            SecStruct::Coil => 0.0,
            SecStruct::Helix => 1.0,
            SecStruct::Strand => 2.0,
        }),
        "ss_id" => Some(st.residues.ss_id[r] as f32),
        "kdhydrophobicity" | "kd_hydrophobicity" => {
            crate::coulombic::kd_hydrophobicity(st.residues.name[r].as_str())
        }
        _ => None,
    }
}

/// Loaded residue attribute names of a structure (built-ins not included).
pub fn residue_attr_names(st: &Structure) -> Vec<String> {
    st.residue_attrs.keys().cloned().collect()
}

/// Value of a model attribute: a score, or `residues`, `atoms`, `plddt`
/// (mean CA B-factor), `rmsd` (last superposition).
pub fn model_value(m: &Model, name: &str) -> Option<f32> {
    if let Some(v) = find(&m.scores, name) {
        return Some(*v).filter(|x| !x.is_nan());
    }
    match name.to_ascii_lowercase().as_str() {
        "residues" | "num_residues" => m
            .volume
            .is_none()
            .then(|| crate::metrics::metrics(m).residues as f32),
        "atoms" | "num_atoms" => Some(m.structure.atoms.len() as f32),
        "plddt" => crate::metrics::metrics(m).plddt,
        "rmsd" => m.rmsd.map(|r| r.1),
        _ => None,
    }
}

/// Value per residue of a model attribute is the model's value; per
/// residue attribute, the residue's. Residue attributes win.
pub fn residue_or_model_value(m: &Model, name: &str, r: usize) -> Option<f32> {
    if has_residue_attr(&m.structure, name) {
        residue_value(&m.structure, name, r)
    } else {
        model_value(m, name)
    }
}

/// Representative value of a residue for coloring: its principal atom's
/// residue (all residues have one value).
pub fn principal_or_first(st: &Structure, r: usize) -> usize {
    let p = st.residues.principal[r];
    if p == NONE {
        st.residues.atoms(r).start
    } else {
        p as usize
    }
}

/// Corner of the view the color key sits in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum KeyPosition {
    #[default]
    BottomRight,
    BottomLeft,
    TopRight,
    TopLeft,
}

impl KeyPosition {
    pub fn parse(s: &str) -> Option<KeyPosition> {
        Some(match s.to_ascii_lowercase().as_str() {
            "bottomright" | "br" => KeyPosition::BottomRight,
            "bottomleft" | "bl" => KeyPosition::BottomLeft,
            "topright" | "tr" => KeyPosition::TopRight,
            "topleft" | "tl" => KeyPosition::TopLeft,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            KeyPosition::BottomRight => "bottomRight",
            KeyPosition::BottomLeft => "bottomLeft",
            KeyPosition::TopRight => "topRight",
            KeyPosition::TopLeft => "topLeft",
        }
    }
}

/// The palette of the last `color bfactor|byattribute|byhydrophobicity`,
/// drawn as a horizontal bar with value ticks and a title.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorKey {
    pub title: String,
    /// Value → color stops, increasing values.
    pub stops: Vec<(f32, Rgba)>,
    pub shown: bool,
    pub position: KeyPosition,
}

/// Where the key's parts go in an image of `w × h` (pixels or points,
/// origin top left).
#[derive(Clone, Debug, PartialEq)]
pub struct KeyLayout {
    /// Gradient bar: x0, y0, x1, y1.
    pub bar: [f32; 4],
    /// Title baseline-left position (above the bar).
    pub title: [f32; 2],
    /// Tick labels: x, top y, text, horizontal anchor (0 left edge at x,
    /// 0.5 centered, 1 right edge at x: the end labels stay over the bar).
    pub ticks: Vec<(f32, f32, String, f32)>,
    /// Text size.
    pub font: f32,
}

impl ColorKey {
    /// Range of the stops.
    pub fn range(&self) -> (f32, f32) {
        match (self.stops.first(), self.stops.last()) {
            (Some(a), Some(b)) => (a.0, b.0),
            _ => (0.0, 1.0),
        }
    }

    /// Color at fraction `t` (0..1) along the bar.
    pub fn color_at(&self, t: f32) -> Rgba {
        let (lo, hi) = self.range();
        Palette::map(&self.stops, lo + t.clamp(0.0, 1.0) * (hi - lo))
    }

    /// Layout in an image of `w × h`; sizes scale with the image height
    /// (a 900-high view is the reference).
    pub fn layout(&self, w: f32, h: f32) -> KeyLayout {
        let s = (h / 900.0).clamp(0.6, 8.0);
        let margin = 22.0 * s;
        let bar_w = (w * 0.24).clamp(140.0 * s, 360.0 * s).min(w - 2.0 * margin);
        let bar_h = 14.0 * s;
        let font = 15.0 * s;
        let block_h = font * 1.4 + bar_h + font * 1.5;
        let x0 = match self.position {
            KeyPosition::BottomRight | KeyPosition::TopRight => w - margin - bar_w,
            _ => margin,
        };
        let top = match self.position {
            KeyPosition::BottomRight | KeyPosition::BottomLeft => h - margin - block_h,
            _ => margin,
        };
        let bar_y = top + font * 1.4;
        let (lo, hi) = self.range();
        let mut values = vec![lo, hi];
        if self.stops.len() >= 3 || (hi - lo).abs() > 0.0 {
            values.insert(1, (lo + hi) / 2.0);
        }
        let last = values.len() - 1;
        let ticks = values
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let t = if hi > lo { (v - lo) / (hi - lo) } else { 0.0 };
                let anchor = match i {
                    0 => 0.0,
                    i if i == last => 1.0,
                    _ => 0.5,
                };
                (
                    x0 + t * bar_w,
                    bar_y + bar_h + 3.0 * s,
                    fmt_value(v),
                    anchor,
                )
            })
            .collect();
        KeyLayout {
            bar: [x0, bar_y, x0 + bar_w, bar_y + bar_h],
            title: [x0, bar_y - 0.4 * font],
            ticks,
            font,
        }
    }
}

/// Short text for a value: up to 3 significant digits, no trailing zeros.
pub fn fmt_value(v: f32) -> String {
    if v == 0.0 || !v.is_finite() {
        return "0".into();
    }
    let mag = v.abs().log10().floor() as i32;
    let decimals = (2 - mag).clamp(0, 6) as usize;
    let s = format!("{v:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::rgb;

    #[test]
    fn key_layout_and_values() {
        let key = ColorKey {
            title: "pLDDT".into(),
            stops: vec![(0.0, rgb(255, 0, 0)), (100.0, rgb(0, 0, 255))],
            shown: true,
            position: KeyPosition::BottomRight,
        };
        let l = key.layout(1200.0, 900.0);
        assert!(
            l.bar[2] <= 1200.0 - 20.0 && l.bar[3] <= 900.0 - 20.0,
            "{l:?}"
        );
        assert_eq!(l.ticks.len(), 3);
        assert_eq!(l.ticks[1].2, "50");
        assert_eq!(key.color_at(0.0), rgb(255, 0, 0));
        assert_eq!(key.color_at(1.0), rgb(0, 0, 255));
        let big = key.layout(3600.0, 2700.0);
        assert!((big.font / l.font - 3.0).abs() < 1e-3);
        assert_eq!(fmt_value(0.8512), "0.851");
        assert_eq!(fmt_value(1234.6), "1235");
        assert_eq!(fmt_value(-2.5), "-2.5");
    }
}
