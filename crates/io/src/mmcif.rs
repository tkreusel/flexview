//! mmCIF reader.
//!
//! A small CIF tokenizer feeds a table builder that keeps every category of
//! the first data block as string slices into the input (no copies). The
//! structure is built from `_atom_site`; secondary structure from
//! `_struct_conf` (helices) and `_struct_sheet_range` (strands).
//!
//! Author (`auth_*`) chain IDs, residue numbers and names are used when
//! present, as ChimeraX and the PDB-format files do. Each
//! `pdbx_PDB_model_num` becomes its own structure; for alternate locations
//! the first alt ID seen is kept.

use std::collections::HashMap;

use flexview_core::glam::Vec3;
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

    let mut builders = vec![StructureBuilder::new(name)];
    let warnings = Vec::new();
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
    }

    for b in &mut builders {
        add_ss(&tables, "struct_conf", SecStruct::Helix, b);
        add_ss(&tables, "struct_sheet_range", SecStruct::Strand, b);
    }
    Parsed::from_builders(builders, warnings)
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
