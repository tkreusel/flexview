//! Chemical elements: symbols, radii and default colors.
//!
//! Covalent radii are from Cordero et al. 2008 (low-spin values for Mn/Fe/Co),
//! van der Waals radii from Bondi 1964 where available, colors follow the
//! common Jmol/CPK scheme.

/// Atomic number; 0 means unknown.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, PartialOrd, Ord)]
pub struct Element(pub u8);

#[derive(Debug)]
pub struct ElementData {
    pub number: u8,
    pub symbol: &'static str,
    pub covalent_radius: f32,
    pub vdw_radius: f32,
    pub color: [u8; 3],
    /// Metals are not bonded by distance (coordination is not a covalent bond).
    pub metal: bool,
}

const fn e(
    number: u8,
    symbol: &'static str,
    covalent_radius: f32,
    vdw_radius: f32,
    color: [u8; 3],
    metal: bool,
) -> ElementData {
    ElementData {
        number,
        symbol,
        covalent_radius,
        vdw_radius,
        color,
        metal,
    }
}

const UNKNOWN: ElementData = e(0, "X", 0.75, 1.8, [255, 20, 147], false);

static TABLE: &[ElementData] = &[
    UNKNOWN,
    e(1, "H", 0.31, 1.10, [255, 255, 255], false),
    e(2, "He", 0.28, 1.40, [217, 255, 255], false),
    e(3, "Li", 1.28, 1.82, [204, 128, 255], true),
    e(4, "Be", 0.96, 1.53, [194, 255, 0], true),
    e(5, "B", 0.84, 1.92, [255, 181, 181], false),
    e(6, "C", 0.76, 1.70, [144, 144, 144], false),
    e(7, "N", 0.71, 1.55, [48, 80, 248], false),
    e(8, "O", 0.66, 1.52, [255, 13, 13], false),
    e(9, "F", 0.57, 1.47, [144, 224, 80], false),
    e(10, "Ne", 0.58, 1.54, [179, 227, 245], false),
    e(11, "Na", 1.66, 2.27, [171, 92, 242], true),
    e(12, "Mg", 1.41, 1.73, [138, 255, 0], true),
    e(13, "Al", 1.21, 1.84, [191, 166, 166], true),
    e(14, "Si", 1.11, 2.10, [240, 200, 160], false),
    e(15, "P", 1.07, 1.80, [255, 128, 0], false),
    e(16, "S", 1.05, 1.80, [255, 255, 48], false),
    e(17, "Cl", 1.02, 1.75, [31, 240, 31], false),
    e(18, "Ar", 1.06, 1.88, [128, 209, 227], false),
    e(19, "K", 2.03, 2.75, [143, 64, 212], true),
    e(20, "Ca", 1.76, 2.31, [61, 255, 0], true),
    e(21, "Sc", 1.70, 2.11, [230, 230, 230], true),
    e(22, "Ti", 1.60, 2.00, [191, 194, 199], true),
    e(23, "V", 1.53, 2.00, [166, 166, 171], true),
    e(24, "Cr", 1.39, 2.00, [138, 153, 199], true),
    e(25, "Mn", 1.39, 2.00, [156, 122, 199], true),
    e(26, "Fe", 1.32, 2.00, [224, 102, 51], true),
    e(27, "Co", 1.26, 2.00, [240, 144, 160], true),
    e(28, "Ni", 1.24, 1.63, [80, 208, 80], true),
    e(29, "Cu", 1.32, 1.40, [200, 128, 51], true),
    e(30, "Zn", 1.22, 1.39, [125, 128, 176], true),
    e(31, "Ga", 1.22, 1.87, [194, 143, 143], true),
    e(32, "Ge", 1.20, 2.11, [102, 143, 143], false),
    e(33, "As", 1.19, 1.85, [189, 128, 227], false),
    e(34, "Se", 1.20, 1.90, [255, 161, 0], false),
    e(35, "Br", 1.20, 1.85, [166, 41, 41], false),
    e(36, "Kr", 1.16, 2.02, [92, 184, 209], false),
];

/// Heavier elements that show up in PDB entries, looked up by number.
static EXTRA: &[ElementData] = &[
    e(37, "Rb", 2.20, 3.03, [112, 46, 176], true),
    e(38, "Sr", 1.95, 2.49, [0, 255, 0], true),
    e(42, "Mo", 1.54, 2.00, [84, 181, 181], true),
    e(47, "Ag", 1.45, 1.72, [192, 192, 192], true),
    e(48, "Cd", 1.44, 1.58, [255, 217, 143], true),
    e(53, "I", 1.39, 1.98, [148, 0, 148], false),
    e(54, "Xe", 1.40, 2.16, [66, 158, 176], false),
    e(55, "Cs", 2.44, 3.43, [87, 23, 143], true),
    e(56, "Ba", 2.15, 2.68, [0, 201, 0], true),
    e(74, "W", 1.62, 2.00, [33, 148, 214], true),
    e(78, "Pt", 1.36, 1.75, [208, 208, 224], true),
    e(79, "Au", 1.36, 1.66, [255, 209, 35], true),
    e(80, "Hg", 1.32, 1.55, [184, 184, 208], true),
    e(82, "Pb", 1.46, 2.02, [87, 89, 97], true),
    e(92, "U", 1.96, 1.86, [0, 143, 255], true),
];

impl Element {
    pub const UNKNOWN: Element = Element(0);
    pub const H: Element = Element(1);
    pub const C: Element = Element(6);
    pub const N: Element = Element(7);
    pub const O: Element = Element(8);
    pub const S: Element = Element(16);

    /// Case-insensitive symbol lookup ("FE", "Fe", "fe"). Unknown symbols map
    /// to [`Element::UNKNOWN`]. Deuterium is treated as hydrogen.
    pub fn from_symbol(symbol: &str) -> Element {
        let s = symbol.trim();
        if s.eq_ignore_ascii_case("D") {
            return Element::H;
        }
        TABLE
            .iter()
            .chain(EXTRA.iter())
            .find(|d| d.number != 0 && d.symbol.eq_ignore_ascii_case(s))
            .map_or(Element::UNKNOWN, |d| Element(d.number))
    }

    pub fn data(self) -> &'static ElementData {
        let n = self.0 as usize;
        if n < TABLE.len() {
            &TABLE[n]
        } else {
            EXTRA
                .iter()
                .find(|d| d.number == self.0)
                .unwrap_or(&UNKNOWN)
        }
    }

    pub fn symbol(self) -> &'static str {
        self.data().symbol
    }

    pub fn is_hydrogen(self) -> bool {
        self == Element::H
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_indexed_by_atomic_number() {
        for (i, d) in TABLE.iter().enumerate() {
            assert_eq!(d.number as usize, i, "{}", d.symbol);
        }
        for d in EXTRA {
            assert!(d.number as usize >= TABLE.len());
        }
    }

    #[test]
    fn symbols() {
        assert_eq!(Element::from_symbol("FE"), Element(26));
        assert_eq!(Element::from_symbol(" c"), Element::C);
        assert_eq!(Element::from_symbol("Hg").symbol(), "Hg");
        assert_eq!(Element::from_symbol("D"), Element::H);
        assert_eq!(Element::from_symbol("Qq"), Element::UNKNOWN);
        assert!(Element(30).data().metal);
    }
}
