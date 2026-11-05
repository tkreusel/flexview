//! Biological assemblies and crystal symmetry (ChimeraX `sym`, `unitcell`).
//!
//! Assemblies come from mmCIF `pdbx_struct_assembly*` tables (chains named
//! by `label_asym_id`) or PDB `REMARK 350` (author chain IDs). Each part
//! applies a list of operators to a set of chains. Crystal symmetry comes
//! from the operators in the file (PDB `REMARK 290 SMTRY`, mmCIF
//! `_space_group_symop`), or else from a table of the space groups common
//! for macromolecules plus the unit cell.

use glam::{Affine3A, Mat3, Vec3};

/// One biological assembly.
#[derive(Clone, Debug, PartialEq)]
pub struct Assembly {
    pub id: String,
    pub details: String,
    pub parts: Vec<AssemblyPart>,
}

/// Operators applied to some chains.
#[derive(Clone, Debug, PartialEq)]
pub struct AssemblyPart {
    /// mmCIF `label_asym_id`s, or author chain IDs for PDB files.
    pub chains: Vec<String>,
    /// In the structure's own coordinates.
    pub operators: Vec<Affine3A>,
}

impl Assembly {
    pub fn copies(&self) -> usize {
        self.parts.iter().map(|p| p.operators.len()).sum()
    }
}

/// Assemblies from mmCIF-style rows: (id, details), (assembly id, operator
/// expression, chain list), (operator id, 3×4 matrix rows).
pub fn assemblies_from_tables(
    assemblies: &[(String, String)],
    generators: &[(String, String, String)],
    operators: &[(String, [[f32; 4]; 3])],
) -> Result<Vec<Assembly>, String> {
    let ops: std::collections::HashMap<&str, Affine3A> = operators
        .iter()
        .map(|(id, m)| (id.as_str(), from_rows(m)))
        .collect();
    let mut out = Vec::new();
    for (id, details) in assemblies {
        let mut parts = Vec::new();
        for (_, expr, chains) in generators.iter().filter(|g| &g.0 == id) {
            let mut product = vec![Affine3A::IDENTITY];
            // (1,2)(3-5): every combination, the last factor applied first.
            for factor in parse_operator_expression(expr)?.into_iter().rev() {
                let mats = factor
                    .iter()
                    .map(|f| {
                        ops.get(f.as_str())
                            .copied()
                            .ok_or_else(|| format!("assembly {id}: no operator \"{f}\""))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                product = mats
                    .iter()
                    .flat_map(|m| product.iter().map(move |p| *m * *p))
                    .collect();
            }
            parts.push(AssemblyPart {
                chains: chains
                    .split(',')
                    .map(|c| c.trim().to_string())
                    .filter(|c| !c.is_empty())
                    .collect(),
                operators: product,
            });
        }
        out.push(Assembly {
            id: id.clone(),
            details: details.clone(),
            parts,
        });
    }
    Ok(out)
}

/// `1,2,5-7` → one factor; `(1-60)(61)` → two factors.
pub fn parse_operator_expression(expr: &str) -> Result<Vec<Vec<String>>, String> {
    let mut product = Vec::new();
    for factor in expr.split(['(', ')']).filter(|f| !f.trim().is_empty()) {
        let mut elems = Vec::new();
        for term in factor.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            match term.split_once('-') {
                Some((a, b)) => {
                    let (a, b): (u32, u32) = a
                        .trim()
                        .parse()
                        .ok()
                        .zip(b.trim().parse().ok())
                        .ok_or_else(|| format!("bad operator range \"{term}\""))?;
                    elems.extend((a..=b).map(|i| i.to_string()));
                }
                None => elems.push(term.to_string()),
            }
        }
        product.push(elems);
    }
    if product.is_empty() {
        return Err(format!("empty operator expression \"{expr}\""));
    }
    Ok(product)
}

/// A 3×4 matrix given by rows.
pub fn from_rows(m: &[[f32; 4]; 3]) -> Affine3A {
    let rot = Mat3::from_cols(
        Vec3::new(m[0][0], m[1][0], m[2][0]),
        Vec3::new(m[0][1], m[1][1], m[2][1]),
        Vec3::new(m[0][2], m[1][2], m[2][2]),
    );
    Affine3A::from_mat3_translation(rot, Vec3::new(m[0][3], m[1][3], m[2][3]))
}

/// Crystal symmetry of a structure.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Crystal {
    /// a, b, c (Å), alpha, beta, gamma (degrees).
    pub cell: Option<[f32; 6]>,
    pub space_group: String,
    /// Cartesian operators from the file (may be empty).
    pub operators: Vec<Affine3A>,
}

impl Crystal {
    /// Cell axis vectors (PDB convention: a along x, b in the xy plane).
    pub fn axes(&self) -> Option<Mat3> {
        let [a, b, c, al, be, ga] = self.cell?;
        if !(a > 0.0 && b > 0.0 && c > 0.0) {
            return None;
        }
        let (al, be, ga) = (al.to_radians(), be.to_radians(), ga.to_radians());
        let cy = (al.cos() - be.cos() * ga.cos()) / ga.sin();
        let cz = (1.0 - be.cos().powi(2) - cy * cy).max(0.0).sqrt();
        Some(Mat3::from_cols(
            Vec3::new(a, 0.0, 0.0),
            Vec3::new(b * ga.cos(), b * ga.sin(), 0.0),
            Vec3::new(c * be.cos(), c * cy, c * cz),
        ))
    }

    /// Symmetry operators in Cartesian coordinates: the file's, else the
    /// space group table's.
    pub fn cartesian_operators(&self) -> Result<Vec<Affine3A>, String> {
        if !self.operators.is_empty() {
            return Ok(self.operators.clone());
        }
        let Some(axes) = self.axes() else {
            return Err("no unit cell in the file".into());
        };
        let Some(ops) = space_group_operators(&self.space_group) else {
            return Err(format!(
                "no symmetry operators in the file and space group \"{}\" is not in \
                 flexview's table",
                self.space_group
            ));
        };
        let m = Affine3A::from_mat3(axes);
        let inv = m.inverse();
        Ok(ops.into_iter().map(|f| m * f * inv).collect())
    }

    /// Operators moved by whole cells so that `center` (the molecule's
    /// center) maps into the cell containing it, repeated over `cells`
    /// cells (ChimeraX `unitcell` packing).
    pub fn unit_cell(&self, center: Vec3, cells: [u32; 3]) -> Result<Vec<Affine3A>, String> {
        let ops = self.cartesian_operators()?;
        let Some(axes) = self.axes() else {
            return Ok(ops);
        };
        let inv = axes.inverse();
        let home = (inv * center).floor();
        let mut out = Vec::new();
        for i in 0..cells[0] {
            for j in 0..cells[1] {
                for k in 0..cells[2] {
                    let cell = Vec3::new(i as f32, j as f32, k as f32);
                    for op in &ops {
                        let f = inv * op.transform_point3(center);
                        let shift = home - f.floor() + cell;
                        out.push(Affine3A::from_translation(axes * shift) * *op);
                    }
                }
            }
        }
        Ok(out)
    }
}

/// Operators of a point group about `center`: `C<n>` (rotations about
/// `axis`) or `D<n>` (plus 2-folds perpendicular to it).
pub fn point_group(name: &str, center: Vec3, axis: Vec3) -> Option<Vec<Affine3A>> {
    let upper = name.to_ascii_uppercase();
    let (kind, n) = upper.split_at(1);
    let n: u32 = n.parse().ok().filter(|&n| (1..=1000).contains(&n))?;
    let axis = axis.try_normalize()?;
    let about = |axis: Vec3, angle: f32| {
        Affine3A::from_translation(center)
            * Affine3A::from_axis_angle(axis, angle)
            * Affine3A::from_translation(-center)
    };
    let mut ops: Vec<Affine3A> = (0..n)
        .map(|k| about(axis, std::f32::consts::TAU * k as f32 / n as f32))
        .collect();
    match kind {
        "C" => {}
        "D" => {
            let other = if axis.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
            let perp = (other - axis * other.dot(axis)).normalize();
            let flip = about(perp, std::f32::consts::PI);
            let flipped: Vec<Affine3A> = ops.iter().map(|o| flip * *o).collect();
            ops.extend(flipped);
        }
        _ => return None,
    }
    Some(ops)
}

/// One coordinate of an operator like `-x+1/2`: coefficients and constant.
fn parse_xyz_component(s: &str) -> Option<([f32; 3], f32)> {
    let mut coef = [0.0; 3];
    let mut constant = 0.0;
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let s = s.to_ascii_lowercase();
    let mut term = String::new();
    let mut flush = |term: &str| -> Option<()> {
        if term.is_empty() {
            return Some(());
        }
        let (sign, body) = match term.as_bytes()[0] {
            b'-' => (-1.0, &term[1..]),
            b'+' => (1.0, &term[1..]),
            _ => (1.0, term),
        };
        match body {
            "x" => coef[0] += sign,
            "y" => coef[1] += sign,
            "z" => coef[2] += sign,
            _ => {
                let v = match body.split_once('/') {
                    Some((a, b)) => a.parse::<f32>().ok()? / b.parse::<f32>().ok()?,
                    None => body.parse::<f32>().ok()?,
                };
                constant += sign * v;
            }
        }
        Some(())
    };
    for c in s.chars() {
        if (c == '+' || c == '-') && !term.is_empty() {
            flush(&term)?;
            term.clear();
        }
        term.push(c);
    }
    flush(&term)?;
    Some((coef, constant))
}

/// `-y,x-y,z+1/3` → fractional operator.
pub fn parse_xyz(op: &str) -> Option<Affine3A> {
    let parts: Vec<&str> = op.trim().trim_matches('\'').split(',').collect();
    if parts.len() != 3 {
        return None;
    }
    let mut rows = [[0.0f32; 4]; 3];
    for (row, part) in rows.iter_mut().zip(parts) {
        let (c, t) = parse_xyz_component(part)?;
        *row = [c[0], c[1], c[2], t];
    }
    Some(from_rows(&rows))
}

/// Fractional operators of a space group by its Hermann–Mauguin name
/// (spaces and case ignored; `P 21` = `P 1 21 1`, `R 3` = `H 3`).
pub fn space_group_operators(name: &str) -> Option<Vec<Affine3A>> {
    let key: String = name
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();
    let key = match key.as_str() {
        "P2" => "P121",
        "P21" => "P1211",
        "C2" => "C121",
        "R3" => "H3",
        "R32" => "H32",
        k => k,
    };
    let (base, centering) = SPACE_GROUPS
        .iter()
        .find(|(n, _, _)| *n == key)
        .map(|g| (g.1, g.2))?;
    let translations: &[[f32; 3]] = match centering {
        'C' => &[[0.0, 0.0, 0.0], [0.5, 0.5, 0.0]],
        'I' => &[[0.0, 0.0, 0.0], [0.5, 0.5, 0.5]],
        'F' => &[
            [0.0, 0.0, 0.0],
            [0.0, 0.5, 0.5],
            [0.5, 0.0, 0.5],
            [0.5, 0.5, 0.0],
        ],
        'H' => &[
            [0.0, 0.0, 0.0],
            [2.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0],
            [1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0],
        ],
        _ => &[[0.0, 0.0, 0.0]],
    };
    let ops: Vec<Affine3A> = base.split(';').map(parse_xyz).collect::<Option<_>>()?;
    Some(
        translations
            .iter()
            .flat_map(|t| {
                ops.iter()
                    .map(move |o| Affine3A::from_translation(Vec3::from(*t)) * *o)
            })
            .collect(),
    )
}

/// The space groups most common for macromolecular crystals: name,
/// primitive operators, lattice centering (P, C, I, F, H).
const SPACE_GROUPS: &[(&str, &str, char)] = &[
    ("P1", "x,y,z", 'P'),
    ("P121", "x,y,z;-x,y,-z", 'P'),
    ("P1211", "x,y,z;-x,y+1/2,-z", 'P'),
    ("C121", "x,y,z;-x,y,-z", 'C'),
    ("P222", "x,y,z;-x,-y,z;-x,y,-z;x,-y,-z", 'P'),
    ("P2221", "x,y,z;-x,-y,z+1/2;-x,y,-z+1/2;x,-y,-z", 'P'),
    (
        "P21212",
        "x,y,z;-x,-y,z;-x+1/2,y+1/2,-z;x+1/2,-y+1/2,-z",
        'P',
    ),
    (
        "P212121",
        "x,y,z;-x+1/2,-y,z+1/2;-x,y+1/2,-z+1/2;x+1/2,-y+1/2,-z",
        'P',
    ),
    ("C222", "x,y,z;-x,-y,z;-x,y,-z;x,-y,-z", 'C'),
    ("C2221", "x,y,z;-x,-y,z+1/2;-x,y,-z+1/2;x,-y,-z", 'C'),
    ("I222", "x,y,z;-x,-y,z;-x,y,-z;x,-y,-z", 'I'),
    ("F222", "x,y,z;-x,-y,z;-x,y,-z;x,-y,-z", 'F'),
    ("P4", "x,y,z;-x,-y,z;-y,x,z;y,-x,z", 'P'),
    ("P41", "x,y,z;-x,-y,z+1/2;-y,x,z+1/4;y,-x,z+3/4", 'P'),
    ("P42", "x,y,z;-x,-y,z;-y,x,z+1/2;y,-x,z+1/2", 'P'),
    ("P43", "x,y,z;-x,-y,z+1/2;-y,x,z+3/4;y,-x,z+1/4", 'P'),
    ("I4", "x,y,z;-x,-y,z;-y,x,z;y,-x,z", 'I'),
    (
        "P422",
        "x,y,z;-x,-y,z;-y,x,z;y,-x,z;-x,y,-z;x,-y,-z;y,x,-z;-y,-x,-z",
        'P',
    ),
    (
        "P4212",
        "x,y,z;-x,-y,z;-y+1/2,x+1/2,z;y+1/2,-x+1/2,z;-x+1/2,y+1/2,-z;x+1/2,-y+1/2,-z;y,x,-z;-y,-x,-z",
        'P',
    ),
    (
        "P41212",
        "x,y,z;-x,-y,z+1/2;-y+1/2,x+1/2,z+1/4;y+1/2,-x+1/2,z+3/4;-x+1/2,y+1/2,-z+1/4;\
         x+1/2,-y+1/2,-z+3/4;y,x,-z;-y,-x,-z+1/2",
        'P',
    ),
    (
        "P43212",
        "x,y,z;-x,-y,z+1/2;-y+1/2,x+1/2,z+3/4;y+1/2,-x+1/2,z+1/4;-x+1/2,y+1/2,-z+3/4;\
         x+1/2,-y+1/2,-z+1/4;y,x,-z;-y,-x,-z+1/2",
        'P',
    ),
    (
        "I422",
        "x,y,z;-x,-y,z;-y,x,z;y,-x,z;-x,y,-z;x,-y,-z;y,x,-z;-y,-x,-z",
        'I',
    ),
    ("P3", "x,y,z;-y,x-y,z;-x+y,-x,z", 'P'),
    ("P31", "x,y,z;-y,x-y,z+1/3;-x+y,-x,z+2/3", 'P'),
    ("P32", "x,y,z;-y,x-y,z+2/3;-x+y,-x,z+1/3", 'P'),
    ("H3", "x,y,z;-y,x-y,z;-x+y,-x,z", 'H'),
    (
        "P321",
        "x,y,z;-y,x-y,z;-x+y,-x,z;y,x,-z;x-y,-y,-z;-x,-x+y,-z",
        'P',
    ),
    (
        "P3121",
        "x,y,z;-y,x-y,z+1/3;-x+y,-x,z+2/3;y,x,-z;x-y,-y,-z+2/3;-x,-x+y,-z+1/3",
        'P',
    ),
    (
        "P3221",
        "x,y,z;-y,x-y,z+2/3;-x+y,-x,z+1/3;y,x,-z;x-y,-y,-z+1/3;-x,-x+y,-z+2/3",
        'P',
    ),
    (
        "P312",
        "x,y,z;-y,x-y,z;-x+y,-x,z;-y,-x,-z;-x+y,y,-z;x,x-y,-z",
        'P',
    ),
    (
        "P3112",
        "x,y,z;-y,x-y,z+1/3;-x+y,-x,z+2/3;-y,-x,-z+2/3;-x+y,y,-z+1/3;x,x-y,-z",
        'P',
    ),
    (
        "P3212",
        "x,y,z;-y,x-y,z+2/3;-x+y,-x,z+1/3;-y,-x,-z+1/3;-x+y,y,-z+2/3;x,x-y,-z",
        'P',
    ),
    (
        "H32",
        "x,y,z;-y,x-y,z;-x+y,-x,z;y,x,-z;x-y,-y,-z;-x,-x+y,-z",
        'H',
    ),
    (
        "P6",
        "x,y,z;-y,x-y,z;-x+y,-x,z;-x,-y,z;y,-x+y,z;x-y,x,z",
        'P',
    ),
    (
        "P61",
        "x,y,z;-y,x-y,z+1/3;-x+y,-x,z+2/3;-x,-y,z+1/2;y,-x+y,z+5/6;x-y,x,z+1/6",
        'P',
    ),
    (
        "P65",
        "x,y,z;-y,x-y,z+2/3;-x+y,-x,z+1/3;-x,-y,z+1/2;y,-x+y,z+1/6;x-y,x,z+5/6",
        'P',
    ),
    (
        "P63",
        "x,y,z;-y,x-y,z;-x+y,-x,z;-x,-y,z+1/2;y,-x+y,z+1/2;x-y,x,z+1/2",
        'P',
    ),
    (
        "P622",
        "x,y,z;-y,x-y,z;-x+y,-x,z;-x,-y,z;y,-x+y,z;x-y,x,z;\
         y,x,-z;x-y,-y,-z;-x,-x+y,-z;-y,-x,-z;-x+y,y,-z;x,x-y,-z",
        'P',
    ),
    (
        "P6122",
        "x,y,z;-y,x-y,z+1/3;-x+y,-x,z+2/3;-x,-y,z+1/2;y,-x+y,z+5/6;x-y,x,z+1/6;\
         y,x,-z+1/3;x-y,-y,-z;-x,-x+y,-z+2/3;-y,-x,-z+5/6;-x+y,y,-z+1/2;x,x-y,-z+1/6",
        'P',
    ),
    (
        "P6522",
        "x,y,z;-y,x-y,z+2/3;-x+y,-x,z+1/3;-x,-y,z+1/2;y,-x+y,z+1/6;x-y,x,z+5/6;\
         y,x,-z+2/3;x-y,-y,-z;-x,-x+y,-z+1/3;-y,-x,-z+1/6;-x+y,y,-z+1/2;x,x-y,-z+5/6",
        'P',
    ),
    (
        "P6322",
        "x,y,z;-y,x-y,z;-x+y,-x,z;-x,-y,z+1/2;y,-x+y,z+1/2;x-y,x,z+1/2;\
         y,x,-z;x-y,-y,-z;-x,-x+y,-z;-y,-x,-z+1/2;-x+y,y,-z+1/2;x,x-y,-z+1/2",
        'P',
    ),
    (
        "P23",
        "x,y,z;-x,-y,z;-x,y,-z;x,-y,-z;z,x,y;z,-x,-y;-z,-x,y;-z,x,-y;\
         y,z,x;-y,z,-x;y,-z,-x;-y,-z,x",
        'P',
    ),
    (
        "P213",
        "x,y,z;-x+1/2,-y,z+1/2;-x,y+1/2,-z+1/2;x+1/2,-y+1/2,-z;z,x,y;z+1/2,-x+1/2,-y;\
         -z+1/2,-x,y+1/2;-z,x+1/2,-y+1/2;y,z,x;-y,z+1/2,-x+1/2;y+1/2,-z+1/2,-x;-y+1/2,-z,x+1/2",
        'P',
    ),
    (
        "I23",
        "x,y,z;-x,-y,z;-x,y,-z;x,-y,-z;z,x,y;z,-x,-y;-z,-x,y;-z,x,-y;\
         y,z,x;-y,z,-x;y,-z,-x;-y,-z,x",
        'I',
    ),
    (
        "F23",
        "x,y,z;-x,-y,z;-x,y,-z;x,-y,-z;z,x,y;z,-x,-y;-z,-x,y;-z,x,-y;\
         y,z,x;-y,z,-x;y,-z,-x;-y,-z,x",
        'F',
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Same operator up to whole lattice translations.
    fn same_mod_lattice(a: &Affine3A, b: &Affine3A) -> bool {
        let d = a.translation - b.translation;
        a.matrix3.abs_diff_eq(b.matrix3, 1e-5) && (d - d.round()).abs().max_element() < 1e-4
    }

    #[test]
    fn space_groups_are_groups() {
        for (name, _, _) in SPACE_GROUPS {
            let ops = space_group_operators(name).unwrap();
            assert!(same_mod_lattice(&ops[0], &Affine3A::IDENTITY), "{name}");
            for a in &ops {
                // Rotations of crystallographic groups have det ±1 and are
                // whole-number matrices in fractional coordinates.
                assert!((a.matrix3.determinant().abs() - 1.0).abs() < 1e-5, "{name}");
                for b in &ops {
                    let p = *a * *b;
                    assert!(
                        ops.iter().any(|o| same_mod_lattice(o, &p)),
                        "{name} not closed"
                    );
                }
            }
            // No duplicates.
            for (i, a) in ops.iter().enumerate() {
                assert!(
                    !ops[i + 1..].iter().any(|b| same_mod_lattice(a, b)),
                    "{name} repeats an operator"
                );
            }
        }
        assert_eq!(space_group_operators("P 21 21 21").unwrap().len(), 4);
        assert_eq!(space_group_operators("C 1 2 1").unwrap().len(), 4);
        assert_eq!(space_group_operators("P 21").unwrap().len(), 2);
        assert_eq!(space_group_operators("R 3").unwrap().len(), 9);
        assert!(space_group_operators("P -1").is_none());
    }

    #[test]
    fn xyz_operators() {
        let op = parse_xyz("-x+1/2, y-x, z+0.25").unwrap();
        let p = op.transform_point3(Vec3::new(1.0, 2.0, 3.0));
        assert!(p.abs_diff_eq(Vec3::new(-0.5, 1.0, 3.25), 1e-6), "{p}");
        assert!(parse_xyz("x,y").is_none());
        assert!(parse_xyz("x,y,w").is_none());
    }

    #[test]
    fn operator_expressions_and_assemblies() {
        let e = parse_operator_expression("(1-3)(4,5)").unwrap();
        assert_eq!(e, vec![vec!["1", "2", "3"], vec!["4", "5"]]);
        assert!(parse_operator_expression("").is_err());
        let shift = |x: f32| {
            [
                [1.0, 0.0, 0.0, x],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ]
        };
        let ops = vec![
            ("1".to_string(), shift(0.0)),
            ("2".to_string(), shift(10.0)),
        ];
        let a = assemblies_from_tables(
            &[("1".into(), "dimer".into())],
            &[("1".into(), "1,2".into(), "A,B".into())],
            &ops,
        )
        .unwrap();
        assert_eq!(a[0].copies(), 2);
        assert_eq!(a[0].parts[0].chains, vec!["A", "B"]);
        assert_eq!(a[0].parts[0].operators[1].translation.x, 10.0);
        let a = assemblies_from_tables(
            &[("1".into(), "".into())],
            &[("1".into(), "(1,2)(2)".into(), "A".into())],
            &ops,
        )
        .unwrap();
        let xs: Vec<f32> = a[0].parts[0]
            .operators
            .iter()
            .map(|o| o.translation.x)
            .collect();
        assert_eq!(xs, vec![10.0, 20.0]);
        assert!(
            assemblies_from_tables(
                &[("1".into(), "".into())],
                &[("1".into(), "7".into(), "A".into())],
                &ops
            )
            .is_err()
        );
    }

    #[test]
    fn point_groups_and_unit_cells() {
        let c3 = point_group("c3", Vec3::new(5.0, 0.0, 0.0), Vec3::Z).unwrap();
        assert_eq!(c3.len(), 3);
        // The center stays put; a point turns 120°.
        assert!(
            c3[1]
                .transform_point3(Vec3::new(5.0, 0.0, 0.0))
                .abs_diff_eq(Vec3::new(5.0, 0.0, 0.0), 1e-5)
        );
        assert_eq!(point_group("D2", Vec3::ZERO, Vec3::Z).unwrap().len(), 4);
        assert!(point_group("T", Vec3::ZERO, Vec3::Z).is_none());

        let xtal = Crystal {
            cell: Some([10.0, 20.0, 30.0, 90.0, 90.0, 90.0]),
            space_group: "P 21 21 21".into(),
            operators: vec![],
        };
        let center = Vec3::new(2.0, 3.0, 4.0);
        let ops = xtal.unit_cell(center, [1, 1, 1]).unwrap();
        assert_eq!(ops.len(), 4);
        for op in &ops {
            let c = op.transform_point3(center);
            assert!(
                c.cmpge(Vec3::ZERO).all() && c.cmplt(Vec3::new(10.0, 20.0, 30.0)).all(),
                "{c}"
            );
        }
        assert_eq!(xtal.unit_cell(center, [2, 1, 1]).unwrap().len(), 8);
        let unknown = Crystal {
            space_group: "P -1".into(),
            ..xtal
        };
        assert!(unknown.cartesian_operators().is_err());
    }
}
