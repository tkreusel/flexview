//! Colors, named colors and palettes (colormaps).
//!
//! Palette names and semantics follow ChimeraX: a palette either has explicit
//! data values (e.g. `alphafold` is defined at 0, 50, 70, 90, 100 and is used
//! as-is) or only colors, which are spread evenly over the data range being
//! colored.

/// 8-bit sRGB color with alpha.
pub type Rgba = [u8; 4];

pub const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
    [r, g, b, 255]
}

/// CSS color names (subset). Values are the CSS definitions, which ChimeraX
/// also uses.
static NAMED: &[(&str, Rgba)] = &[
    ("black", rgb(0, 0, 0)),
    ("white", rgb(255, 255, 255)),
    ("red", rgb(255, 0, 0)),
    ("green", rgb(0, 128, 0)),
    ("lime", rgb(0, 255, 0)),
    ("blue", rgb(0, 0, 255)),
    ("yellow", rgb(255, 255, 0)),
    ("cyan", rgb(0, 255, 255)),
    ("magenta", rgb(255, 0, 255)),
    ("orange", rgb(255, 165, 0)),
    ("purple", rgb(128, 0, 128)),
    ("pink", rgb(255, 192, 203)),
    ("hotpink", rgb(255, 105, 180)),
    ("deeppink", rgb(255, 20, 147)),
    ("gray", rgb(128, 128, 128)),
    ("grey", rgb(128, 128, 128)),
    ("lightgray", rgb(211, 211, 211)),
    ("lightgrey", rgb(211, 211, 211)),
    ("darkgray", rgb(169, 169, 169)),
    ("dimgray", rgb(105, 105, 105)),
    ("silver", rgb(192, 192, 192)),
    ("tan", rgb(210, 180, 140)),
    ("wheat", rgb(245, 222, 179)),
    ("salmon", rgb(250, 128, 114)),
    ("coral", rgb(255, 127, 80)),
    ("tomato", rgb(255, 99, 71)),
    ("firebrick", rgb(178, 34, 34)),
    ("crimson", rgb(220, 20, 60)),
    ("maroon", rgb(128, 0, 0)),
    ("brown", rgb(165, 42, 42)),
    ("gold", rgb(255, 215, 0)),
    ("khaki", rgb(240, 230, 140)),
    ("olive", rgb(128, 128, 0)),
    ("chartreuse", rgb(127, 255, 0)),
    ("lightgreen", rgb(144, 238, 144)),
    ("forestgreen", rgb(34, 139, 34)),
    ("seagreen", rgb(46, 139, 87)),
    ("teal", rgb(0, 128, 128)),
    ("turquoise", rgb(64, 224, 208)),
    ("skyblue", rgb(135, 206, 235)),
    ("lightblue", rgb(173, 216, 230)),
    ("cornflowerblue", rgb(100, 149, 237)),
    ("dodgerblue", rgb(30, 144, 255)),
    ("steelblue", rgb(70, 130, 180)),
    ("royalblue", rgb(65, 105, 225)),
    ("navy", rgb(0, 0, 128)),
    ("slategray", rgb(112, 128, 144)),
    ("plum", rgb(221, 160, 221)),
    ("orchid", rgb(218, 112, 214)),
    ("violet", rgb(238, 130, 238)),
    ("mediumpurple", rgb(147, 112, 219)),
    ("lavender", rgb(230, 230, 250)),
];

/// Parse a color name (case-insensitive, spaces ignored) or hex `#rgb` /
/// `#rrggbb` / `#rrggbbaa`.
pub fn parse_color(s: &str) -> Option<Rgba> {
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex);
    }
    let key: String = s
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase();
    NAMED.iter().find(|(n, _)| *n == key).map(|(_, c)| *c)
}

fn parse_hex(hex: &str) -> Option<Rgba> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    match hex.len() {
        3 => {
            let v: Vec<u8> = hex
                .chars()
                .map(|c| c.to_digit(16).map(|d| d as u8 * 17))
                .collect::<Option<_>>()?;
            Some([v[0], v[1], v[2], 255])
        }
        6 => Some([byte(0)?, byte(2)?, byte(4)?, 255]),
        8 => Some([byte(0)?, byte(2)?, byte(4)?, byte(6)?]),
        _ => None,
    }
}

pub fn lerp(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let mut out = [0u8; 4];
    for i in 0..4 {
        out[i] = (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8;
    }
    out
}

/// Default colors given to successive models (ChimeraX-like sequence).
pub static MODEL_COLORS: &[Rgba] = &[
    rgb(210, 180, 140), // tan
    rgb(135, 206, 235), // sky blue
    rgb(221, 160, 221), // plum
    rgb(144, 238, 144), // light green
    rgb(250, 128, 114), // salmon
    rgb(211, 211, 211), // light gray
    rgb(255, 20, 147),  // deep pink
    rgb(255, 215, 0),   // gold
    rgb(30, 144, 255),  // dodger blue
    rgb(147, 112, 219), // medium purple
];

pub fn model_color(index: usize) -> Rgba {
    MODEL_COLORS[index % MODEL_COLORS.len()]
}

/// Distinct chain colors, picked by hashing the chain ID so that chain "A" has
/// the same color in every model (useful when comparing designs).
static CHAIN_COLORS: &[Rgba] = &[
    rgb(194, 164, 207),
    rgb(166, 219, 160),
    rgb(146, 197, 222),
    rgb(244, 165, 130),
    rgb(253, 219, 199),
    rgb(209, 229, 240),
    rgb(255, 255, 179),
    rgb(190, 186, 218),
    rgb(251, 128, 114),
    rgb(128, 177, 211),
    rgb(253, 180, 98),
    rgb(179, 222, 105),
];

pub fn chain_color(chain_id: &str) -> Rgba {
    let h = chain_id.bytes().fold(0usize, |h, b| {
        h.wrapping_mul(31).wrapping_add((b - b' ') as usize)
    });
    // Single-letter IDs map in alphabet order: A, B, C ... get consecutive colors.
    let idx = if chain_id.len() == 1 {
        h.wrapping_sub((b'A' - b' ') as usize)
    } else {
        h
    };
    CHAIN_COLORS[idx % CHAIN_COLORS.len()]
}

/// A colormap: colors at data values, linearly interpolated between them.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    /// `Some` when the palette carries its own data values (not rescaled).
    pub values: Option<Vec<f32>>,
    pub colors: Vec<Rgba>,
}

impl Palette {
    /// Resolve to concrete (value, color) stops for a data range.
    pub fn stops(&self, range: (f32, f32)) -> Vec<(f32, Rgba)> {
        match &self.values {
            Some(v) => v.iter().copied().zip(self.colors.iter().copied()).collect(),
            None => {
                let n = self.colors.len();
                let (lo, hi) = range;
                self.colors
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        let t = if n > 1 {
                            i as f32 / (n - 1) as f32
                        } else {
                            0.0
                        };
                        (lo + (hi - lo) * t, *c)
                    })
                    .collect()
            }
        }
    }

    /// Map a value with precomputed stops (from [`Palette::stops`]).
    pub fn map(stops: &[(f32, Rgba)], value: f32) -> Rgba {
        let Some(first) = stops.first() else {
            return rgb(128, 128, 128);
        };
        if value.is_nan() || value <= first.0 {
            return first.1;
        }
        for w in stops.windows(2) {
            let (v0, c0) = w[0];
            let (v1, c1) = w[1];
            if value <= v1 {
                let t = if v1 > v0 {
                    (value - v0) / (v1 - v0)
                } else {
                    1.0
                };
                return lerp(c0, c1, t);
            }
        }
        stops[stops.len() - 1].1
    }

    pub fn builtin(name: &str) -> Option<Palette> {
        let c = |names: &[&str]| {
            names
                .iter()
                .map(|n| parse_color(n).unwrap())
                .collect::<Vec<_>>()
        };
        let even = |colors: Vec<Rgba>| Palette {
            values: None,
            colors,
        };
        let fixed = |values: &[f32], colors: Vec<Rgba>| Palette {
            values: Some(values.to_vec()),
            colors,
        };
        let af = || c(&["red", "orange", "yellow", "cornflowerblue", "blue"]);
        Some(match name.to_lowercase().as_str() {
            "rainbow" => even(c(&["blue", "cyan", "lime", "yellow", "red"])),
            "grayscale" | "gray" => even(c(&["black", "white"])),
            "red-white-blue" | "redblue" => even(c(&["red", "white", "blue"])),
            // ChimeraX: dark cyan (hydrophilic), white, dark goldenrod.
            "lipophilicity" => even(vec![
                rgb(0, 139, 139),
                rgb(255, 255, 255),
                rgb(184, 134, 11),
            ]),
            "blue-white-red" | "bluered" => even(c(&["blue", "white", "red"])),
            "cyan-white-maroon" | "cyanmaroon" => even(vec![
                rgb(15, 199, 207),
                rgb(255, 255, 255),
                rgb(158, 32, 94),
            ]),
            "alphafold" => fixed(&[0.0, 50.0, 70.0, 90.0, 100.0], af()),
            "esmfold" => fixed(&[0.0, 0.5, 0.7, 0.9, 1.0], af()),
            "pae" => fixed(
                &[0.0, 5.0, 10.0, 15.0, 20.0, 25.0, 30.0],
                c(&[
                    "blue",
                    "cornflowerblue",
                    "yellow",
                    "orange",
                    "gray",
                    "lightgray",
                    "white",
                ]),
            ),
            _ => return None,
        })
    }

    /// Parse a palette argument: a builtin name, `color:color:...` (evenly
    /// spaced) or `value,color:value,color:...` (explicit values).
    pub fn parse(s: &str) -> Option<Palette> {
        if let Some(p) = Palette::builtin(s) {
            return Some(p);
        }
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() < 2 {
            return None;
        }
        if parts.iter().all(|p| p.contains(',')) {
            let mut values = Vec::new();
            let mut colors = Vec::new();
            for p in parts {
                let (v, c) = p.split_once(',')?;
                values.push(v.trim().parse().ok()?);
                colors.push(parse_color(c.trim())?);
            }
            if values.windows(2).any(|w| w[1] < w[0]) {
                return None;
            }
            Some(Palette {
                values: Some(values),
                colors,
            })
        } else {
            let colors = parts
                .iter()
                .map(|p| parse_color(p.trim()))
                .collect::<Option<_>>()?;
            Some(Palette {
                values: None,
                colors,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert_eq!(parse_color("Cornflower Blue"), Some(rgb(100, 149, 237)));
        assert_eq!(parse_color("#f00"), Some(rgb(255, 0, 0)));
        assert_eq!(parse_color("#00ff0080"), Some([0, 255, 0, 128]));
        assert_eq!(parse_color("#12"), None);
        assert_eq!(parse_color("nosuchcolor"), None);
    }

    #[test]
    fn alphafold_palette_uses_its_own_values() {
        let p = Palette::builtin("alphafold").unwrap();
        let stops = p.stops((0.0, 1.0)); // range ignored
        assert_eq!(
            Palette::map(&stops, 95.0),
            lerp(rgb(100, 149, 237), rgb(0, 0, 255), 0.5)
        );
        assert_eq!(Palette::map(&stops, 150.0), rgb(0, 0, 255));
        assert_eq!(Palette::map(&stops, -3.0), rgb(255, 0, 0));
    }

    #[test]
    fn even_palette_rescales() {
        let p = Palette::builtin("bluered").unwrap();
        let stops = p.stops((10.0, 30.0));
        assert_eq!(Palette::map(&stops, 20.0), rgb(255, 255, 255));
        assert_eq!(Palette::map(&stops, 30.0), rgb(255, 0, 0));
    }

    #[test]
    fn parse_custom() {
        let p = Palette::parse("0,red:100,blue").unwrap();
        assert_eq!(p.values, Some(vec![0.0, 100.0]));
        let p = Palette::parse("red:white:blue").unwrap();
        assert_eq!(p.values, None);
        assert_eq!(p.colors.len(), 3);
        assert!(Palette::parse("100,red:0,blue").is_none());
        assert!(Palette::parse("red").is_none());
    }

    #[test]
    fn chain_colors_are_stable() {
        assert_eq!(chain_color("A"), CHAIN_COLORS[0]);
        assert_eq!(chain_color("B"), CHAIN_COLORS[1]);
        assert_eq!(chain_color("AA"), chain_color("AA"));
    }
}
