//! mmCIF reader.
//!
//! A small CIF tokenizer feeds a table builder that keeps every category of
//! the first data block as string slices into the input (no copies). The
//! structure is built from `_atom_site`; secondary structure from
//! `_struct_conf` (helices) and `_struct_sheet_range` (strands);
//! biological assemblies from `_pdbx_struct_assembly*`/`_pdbx_struct_oper_list`
//! and crystal symmetry from `_cell` and `_space_group_symop` (or the space
//! group name).
//!
//! Author (`auth_*`) chain IDs, residue numbers and names are used when
//! present, as ChimeraX and the PDB-format files do. Each
//! `pdbx_PDB_model_num` becomes its own structure; for alternate locations
//! the first alt ID seen is kept.

use std::collections::HashMap;

use flexview_core::glam::{Affine3A, Vec3};
use flexview_core::name::Name;
use flexview_core::symmetry::{self, Assembly, Crystal};
use flexview_core::{AtomRecord, Element, SecStruct, StructureBuilder};

use crate::{IoError, Parsed};

#[derive(Debug, PartialEq)]
enum Tok<'a> {
    Data,
    Loop,
    Tag(&'a str),
    Value(&'a str),
}

struct Tokenizer<'a> {
    s: &'a str,
    pos: usize,
    line: usize,
}

impl<'a> Tokenizer<'a> {
    fn at_line_start(&self) -> bool {
        self.pos == 0 || self.s.as_bytes()[self.pos - 1] == b'\n'
    }

    fn next(&mut self) -> Result<Option<Tok<'a>>, IoError> {
        let b = self.s.as_bytes();
        loop {
            while self.pos < b.len() && b[self.pos].is_ascii_whitespace() {
                if b[self.pos] == b'\n' {
                    self.line += 1;
                }
                self.pos += 1;
            }
            if self.pos >= b.len() {
                return Ok(None);
            }
            if b[self.pos] == b'#' {
                while self.pos < b.len() && b[self.pos] != b'\n' {
                    self.pos += 1;
                }
                continue;
            }
            break;
        }
        let start = self.pos;
        let c = b[start];
        if c == b';' && self.at_line_start() {
            // Text field: runs until a line starting with ';'.
            let body_start = start + 1;
            let mut i = body_start;
            loop {
                match self.s[i..].find('\n') {
                    None => {
                        return Err(IoError::Parse {
                            line: self.line,
                            msg: "unterminated ; text field".into(),
                        });
                    }
                    Some(nl) => {
                        i += nl + 1;
                        self.line += 1;
                        if b.get(i) == Some(&b';') {
                            self.pos = i + 1;
                            let text = self.s[body_start..i - 1].trim_end_matches('\r');
                            return Ok(Some(Tok::Value(text)));
                        }
                    }
                }
            }
        }
        if c == b'\'' || c == b'"' {
            // Quoted value: closing quote must be followed by whitespace/EOF.
            let mut i = start + 1;
            while i < b.len() {
                if b[i] == c && (i + 1 == b.len() || b[i + 1].is_ascii_whitespace()) {
                    self.pos = i + 1;
                    return Ok(Some(Tok::Value(&self.s[start + 1..i])));
                }
                if b[i] == b'\n' {
                    break;
                }
                i += 1;
            }
            return Err(IoError::Parse {
                line: self.line,
                msg: "unterminated quoted value".into(),
            });
        }
        while self.pos < b.len() && !b[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
        let word = &self.s[start..self.pos];
        Ok(Some(if c == b'_' {
            Tok::Tag(word)
        } else if word.len() >= 5 && word[..5].eq_ignore_ascii_case("data_") {
            Tok::Data
        } else if word.eq_ignore_ascii_case("loop_") {
            Tok::Loop
        } else {
            Tok::Value(word)
        }))
    }
}

/// One CIF category: item names (lowercase, without the category prefix) and
/// row-major values.
#[derive(Default, Debug)]
pub struct Table<'a> {
    pub items: Vec<String>,
    pub values: Vec<&'a str>,
}

impl<'a> Table<'a> {
    pub fn rows(&self) -> usize {
        if self.items.is_empty() {
            0
        } else {
            self.values.len() / self.items.len()
        }
    }

    pub fn column(&self, item: &str) -> Option<usize> {
        self.items.iter().position(|i| i == item)
    }

    pub fn get(&self, row: usize, col: usize) -> &'a str {
        self.values[row * self.items.len() + col]
    }
}

fn split_tag(tag: &str) -> (String, String) {
    let t = tag.trim_start_matches('_').to_ascii_lowercase();
    match t.split_once('.') {
        Some((c, i)) => (c.to_string(), i.to_string()),
        None => (t, String::new()),
    }
}

/// Parse the first data block into categories.
pub fn parse_tables(text: &str) -> Result<HashMap<String, Table<'_>>, IoError> {
    let mut tz = Tokenizer {
        s: text,
        pos: 0,
        line: 1,
    };
    let mut tables: HashMap<String, Table> = HashMap::new();
    let mut seen_data = false;
    let mut pending: Option<Tok> = None;

    loop {
        let tok = match pending.take() {
            Some(t) => Some(t),
            None => tz.next()?,
        };
        let Some(tok) = tok else { break };
        match tok {
            Tok::Data => {
                if seen_data {
                    break;
                }
                seen_data = true;
            }
            Tok::Loop => {
                let mut category = String::new();
                let mut items = Vec::new();
                let first_value = loop {
                    match tz.next()? {
                        Some(Tok::Tag(t)) => {
                            let (c, i) = split_tag(t);
                            category = c;
                            items.push(i);
                        }
                        other => break other,
                    }
                };
                let mut values = Vec::new();
                let mut next = first_value;
                while let Some(Tok::Value(v)) = next {
                    values.push(v);
                    next = tz.next()?;
                }
                pending = next;
                if !items.is_empty() && values.len() % items.len() != 0 {
                    return Err(IoError::Parse {
                        line: tz.line,
                        msg: format!("loop _{category} has a partial row"),
                    });
                }
                tables.insert(category, Table { items, values });
            }
            Tok::Tag(t) => {
                let (c, i) = split_tag(t);
                let v = match tz.next()? {
                    Some(Tok::Value(v)) => v,
                    _ => {
                        return Err(IoError::Parse {
                            line: tz.line,
                            msg: format!("no value for {t}"),
                        });
                    }
                };
                let table = tables.entry(c).or_default();
                table.items.push(i);
                table.values.push(v);
            }
            Tok::Value(_) => {
                return Err(IoError::Parse {
                    line: tz.line,
                    msg: "value without a tag".into(),
                });
            }
        }
    }
    Ok(tables)
}

fn missing(v: &str) -> bool {
    v == "?" || v == "."
}

pub fn parse(text: &str, name: &str) -> Result<Parsed, IoError> {
    let tables = parse_tables(text)?;
    let atom_site = tables
        .get("atom_site")
        .filter(|t| t.rows() > 0)
        .ok_or(IoError::NoAtoms)?;
    let col = |names: &[&str]| names.iter().find_map(|n| atom_site.column(n));
    let need = |names: &[&str]| {
        col(names).ok_or_else(|| IoError::Parse {
            line: 0,
            msg: format!("_atom_site lacks {}", names.join(" / ")),
        })
    };

    let c_x = need(&["cartn_x"])?;
    let c_y = need(&["cartn_y"])?;
    let c_z = need(&["cartn_z"])?;
    let c_atom = need(&["auth_atom_id", "label_atom_id"])?;
    let c_res = need(&["auth_comp_id", "label_comp_id"])?;
    let c_chain = need(&["auth_asym_id", "label_asym_id"])?;
    let c_seq = need(&["auth_seq_id", "label_seq_id"])?;
    let c_elem = col(&["type_symbol"]);
    let c_group = col(&["group_pdb"]);
    let c_alt = col(&["label_alt_id"]);
    let c_ins = col(&["pdbx_pdb_ins_code"]);
    let c_occ = col(&["occupancy"]);
    let c_b = col(&["b_iso_or_equiv"]);
    let c_model = col(&["pdbx_pdb_model_num"]);
    let c_label_asym = col(&["label_asym_id"]);

    let mut builders = vec![StructureBuilder::new(name)];
    // Per builder: label_asym_id of each residue.
    let mut label_chains: Vec<Vec<Name>> = vec![Vec::new()];
    let mut warnings = Vec::new();
    let mut current_model: Option<&str> = None;
    let mut alt_keep: Option<&str> = None;

    for row in 0..atom_site.rows() {
        let get = |c: usize| atom_site.get(row, c);
        if let Some(c) = c_model {
            let m = get(c);
            match current_model {
                None => current_model = Some(m),
                Some(cur) if cur != m => {
                    current_model = Some(m);
                    builders.push(StructureBuilder::new(name));
                    label_chains.push(Vec::new());
                    alt_keep = None;
                }
                _ => {}
            }
        }
        let b = builders.last_mut().expect("a model");
        if let Some(c) = c_alt {
            let alt = get(c);
            if !missing(alt) {
                match alt_keep {
                    None => alt_keep = Some(alt),
                    Some(k) if k != alt => continue,
                    _ => {}
                }
            }
        }
        let f = |c: usize, what: &str| -> Result<f32, IoError> {
            get(c).parse().map_err(|_| IoError::Parse {
                line: 0,
                msg: format!("bad {what} \"{}\" in _atom_site row {}", get(c), row + 1),
            })
        };
        let seq = get(c_seq);
        let residue_number = if missing(seq) {
            0
        } else {
            seq.parse().map_err(|_| IoError::Parse {
                line: 0,
                msg: format!("bad residue number \"{seq}\" in _atom_site row {}", row + 1),
            })?
        };
        let atom_name = get(c_atom);
        let element = match c_elem.map(get) {
            Some(e) if !missing(e) => Element::from_symbol(e),
            _ => atom_name
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .get(0..1)
                .map_or(Element::UNKNOWN, Element::from_symbol),
        };
        let chain = get(c_chain);
        b.add_atom(AtomRecord {
            chain_id: if missing(chain) { "" } else { chain },
            residue_name: get(c_res),
            residue_number,
            insertion: c_ins
                .map(get)
                .filter(|v| !missing(v))
                .and_then(|v| v.bytes().next())
                .unwrap_or(b' '),
            atom_name,
            element,
            coord: Vec3::new(f(c_x, "Cartn_x")?, f(c_y, "Cartn_y")?, f(c_z, "Cartn_z")?),
            bfactor: c_b.and_then(|c| get(c).parse().ok()).unwrap_or(0.0),
            occupancy: c_occ.and_then(|c| get(c).parse().ok()).unwrap_or(1.0),
            hetero: c_group.is_some_and(|c| get(c) == "HETATM"),
        });
        if let Some(c) = c_label_asym {
            let labels = label_chains.last_mut().expect("a model");
            if b.residue_count() > labels.len() {
                labels.push(Name::new(get(c)));
            }
        }
    }

    for (b, labels) in builders.iter_mut().zip(label_chains) {
        add_ss(&tables, "struct_conf", SecStruct::Helix, b);
        add_ss(&tables, "struct_sheet_range", SecStruct::Strand, b);
        if c_label_asym.is_some() && labels.len() == b.residue_count() {
            b.set_mmcif_chains(labels);
        }
    }
    let assemblies = match assemblies(&tables) {
        Ok(a) => a,
        Err(e) => {
            warnings.push(format!("assemblies not read: {e}"));
            Vec::new()
        }
    };
    let crystal = crystal(&tables);
    let mut parsed = Parsed::from_builders(builders, warnings)?;
    for st in std::iter::once(&mut parsed.structure).chain(parsed.other_models.iter_mut()) {
        st.assemblies = assemblies.clone();
        st.crystal = crystal.clone();
    }
    Ok(parsed)
}

/// Rows of `items` (all required) in a table.
fn rows<'a>(
    tables: &HashMap<String, Table<'a>>,
    category: &str,
    items: &[&str],
) -> Option<Vec<Vec<&'a str>>> {
    let t = tables.get(category)?;
    let cols: Vec<usize> = items.iter().map(|i| t.column(i)).collect::<Option<_>>()?;
    Some(
        (0..t.rows())
            .map(|r| cols.iter().map(|&c| t.get(r, c)).collect())
            .collect(),
    )
}

fn assemblies(tables: &HashMap<String, Table<'_>>) -> Result<Vec<Assembly>, String> {
    let (Some(assem), Some(generators), Some(opers)) = (
        rows(tables, "pdbx_struct_assembly", &["id"]),
        rows(
            tables,
            "pdbx_struct_assembly_gen",
            &["assembly_id", "oper_expression", "asym_id_list"],
        ),
        rows(
            tables,
            "pdbx_struct_oper_list",
            &[
                "id",
                "matrix[1][1]",
                "matrix[1][2]",
                "matrix[1][3]",
                "vector[1]",
                "matrix[2][1]",
                "matrix[2][2]",
                "matrix[2][3]",
                "vector[2]",
                "matrix[3][1]",
                "matrix[3][2]",
                "matrix[3][3]",
                "vector[3]",
            ],
        ),
    ) else {
        return Ok(Vec::new());
    };
    let details = rows(tables, "pdbx_struct_assembly", &["details"]);
    let assem: Vec<(String, String)> = assem
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let d = details.as_ref().map_or("", |d| d[i][0]);
            (
                r[0].to_string(),
                if missing(d) {
                    String::new()
                } else {
                    d.to_string()
                },
            )
        })
        .collect();
    let generators: Vec<(String, String, String)> = generators
        .iter()
        .map(|r| (r[0].to_string(), r[1].to_string(), r[2].to_string()))
        .collect();
    let mut ops = Vec::new();
    for r in &opers {
        let v: Vec<f32> = r[1..]
            .iter()
            .map(|x| x.parse().unwrap_or(f32::NAN))
            .collect();
        if v.iter().any(|x| !x.is_finite()) {
            return Err(format!("bad matrix for operator {}", r[0]));
        }
        ops.push((
            r[0].to_string(),
            [
                [v[0], v[1], v[2], v[3]],
                [v[4], v[5], v[6], v[7]],
                [v[8], v[9], v[10], v[11]],
            ],
        ));
    }
    symmetry::assemblies_from_tables(&assem, &generators, &ops)
}

fn crystal(tables: &HashMap<String, Table<'_>>) -> Option<Crystal> {
    let one = |category: &str, item: &str| {
        let t = tables.get(category)?;
        let v = t.get(0, t.column(item)?);
        (!missing(v)).then_some(v)
    };
    let cell: Option<[f32; 6]> = [
        "length_a",
        "length_b",
        "length_c",
        "angle_alpha",
        "angle_beta",
        "angle_gamma",
    ]
    .iter()
    .map(|i| one("cell", i).and_then(|v| v.parse().ok()))
    .collect::<Option<Vec<f32>>>()
    .map(|v| [v[0], v[1], v[2], v[3], v[4], v[5]]);
    let space_group = one("symmetry", "space_group_name_h-m")
        .or_else(|| one("space_group", "name_h-m_alt"))
        .unwrap_or_default()
        .to_string();
    let xyz = rows(tables, "space_group_symop", &["operation_xyz"])
        .or_else(|| rows(tables, "symmetry_equiv", &["pos_as_xyz"]))
        .unwrap_or_default();
    if cell.is_none() && xyz.is_empty() {
        return None;
    }
    let mut c = Crystal {
        cell,
        space_group,
        operators: Vec::new(),
    };
    if let Some(axes) = c.axes() {
        let m = Affine3A::from_mat3(axes);
        let inv = m.inverse();
        let ops: Option<Vec<Affine3A>> = xyz.iter().map(|r| symmetry::parse_xyz(r[0])).collect();
        c.operators = ops
            .unwrap_or_default()
            .into_iter()
            .map(|f| m * f * inv)
            .collect();
    }
    Some(c)
}

fn add_ss(
    tables: &HashMap<String, Table<'_>>,
    category: &str,
    ss: SecStruct,
    b: &mut StructureBuilder,
) {
    let Some(t) = tables.get(category) else {
        return;
    };
    let cols = (
        t.column("beg_auth_asym_id"),
        t.column("beg_auth_seq_id"),
        t.column("end_auth_seq_id"),
    );
    let (Some(chain), Some(beg), Some(end)) = cols else {
        return;
    };
    let type_col = t.column("conf_type_id");
    for row in 0..t.rows() {
        // struct_conf may also list turns; only helices count.
        if let Some(tc) = type_col {
            if !t.get(row, tc).to_ascii_uppercase().starts_with("HELX") {
                continue;
            }
        }
        if let (Ok(a), Ok(e)) = (t.get(row, beg).parse(), t.get(row, end).parse()) {
            b.add_ss_range(ss, t.get(row, chain), a, e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_handles_quotes_and_text_fields() {
        let text = "data_x\n_a.b 'it''s here' # comment\n_a.c\n;line one\nline two\n;\nloop_\n_l.x\n_l.y\n1 \"two words\"\n3 4\n";
        let t = parse_tables(text).unwrap();
        assert_eq!(t["a"].values, vec!["it''s here", "line one\nline two"]);
        assert_eq!(t["l"].items, vec!["x", "y"]);
        assert_eq!(t["l"].rows(), 2);
        assert_eq!(t["l"].get(0, 1), "two words");
    }

    #[test]
    fn partial_loop_row_is_an_error() {
        assert!(parse_tables("data_x\nloop_\n_l.x\n_l.y\n1 2 3\n").is_err());
    }
}
