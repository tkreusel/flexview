//! Atom specifiers: a subset of the ChimeraX atomspec language.
//!
//! ```text
//! #1  #1-5,8  #2/A  /A,B:10-50  :ALA,GLY  :12@CA,CB  @C*      hierarchy
//! #1.2  #1.1-5,8  #1,2.3                                     submodels
//! protein nucleic ligand solvent ions backbone sidechain     keywords
//! helix strand coil sel all
//! H  C  Fe  (element symbols, case-sensitive)                 elements
//! @@bfactor>50  @@element=O  ::number<=20  ::ss_type=1        attributes
//! #1/A@@bfactor>70                                            combined
//! ~spec   a & b   a | b   a b (union)   ( ... )               operators
//! ```
//!
//! Precedence, tightest first: `~`, juxtaposition (union), `&`, `|`.
//! Chain IDs are case-sensitive; residue and atom names are not and accept
//! `*` / `?` wildcards. See docs/COMMANDS.md for what is not supported yet.

use std::collections::HashMap;

use thiserror::Error;

use crate::element::Element;
use crate::residue::{ResidueKind, SecStruct, is_protein_backbone_atom};
use crate::scene::{Model, Scene};
use crate::selection::Selection;

#[derive(Clone, Debug, PartialEq)]
pub enum Spec {
    Hier(Hier),
    Keyword(Keyword),
    Element(Element),
    Attr(AttrTest),
    Not(Box<Spec>),
    Union(Vec<Spec>),
    Intersect(Vec<Spec>),
    /// Atoms, residues or models within (or beyond) a distance of the
    /// atoms of `of`, in any model (ChimeraX `@<5`, `:<5`, `#>10`).
    Zone {
        of: Box<Spec>,
        level: ZoneLevel,
        within: bool,
        distance: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneLevel {
    Atom,
    Residue,
    Model,
}

/// `@<5` → (atom level, within, 5.0); `:>2.5`, `#<10` likewise.
fn parse_zone(w: &str) -> Option<(ZoneLevel, bool, f32)> {
    let mut chars = w.chars();
    let level = match chars.next()? {
        '@' => ZoneLevel::Atom,
        ':' => ZoneLevel::Residue,
        '#' => ZoneLevel::Model,
        _ => return None,
    };
    let within = match chars.next()? {
        '<' => true,
        '>' => false,
        _ => return None,
    };
    let d: f32 = chars.as_str().parse().ok()?;
    (d.is_finite() && d >= 0.0).then_some((level, within, d))
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Hier {
    pub models: Option<ModelSpec>,
    pub chains: Option<Vec<String>>,
    pub residues: Option<Vec<ResItem>>,
    pub atoms: Option<Vec<String>>,
}

/// Model numbers: top-level ranges and, after a `.`, submodel ranges.
/// `#1` matches model 1 and all its submodels; `#1.2-3` only submodels 2
/// and 3 of model 1; `#1,2.3` submodel 3 of models 1 and 2.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelSpec {
    pub top: Vec<(u32, u32)>,
    pub sub: Option<Vec<(u32, u32)>>,
}

impl ModelSpec {
    pub fn matches(&self, id: crate::scene::ModelId) -> bool {
        let within = |ranges: &[(u32, u32)], v: u32| ranges.iter().any(|&(a, b)| v >= a && v <= b);
        within(&self.top, id.top)
            && self
                .sub
                .as_ref()
                .is_none_or(|sub| id.sub != 0 && within(sub, id.sub))
    }
}

/// An attribute test: `@@attr op value` (atoms) or `::attr op value`
/// (residues).
#[derive(Clone, Debug, PartialEq)]
pub struct AttrTest {
    pub attr: Attr,
    pub op: Cmp,
    pub value: AttrValue,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Attr {
    AtomElement,
    AtomName,
    AtomBfactor,
    AtomOccupancy,
    ResidueName,
    ResidueNumber,
    /// 0 coil, 1 helix, 2 strand (ChimeraX `ss_type`).
    ResidueSsType,
    ResidueSsId,
    /// A loaded or built-in residue attribute by name (`::myscore>0.5`).
    ResidueCustom(String),
    /// Model name (`##name=design_*`).
    ModelName,
    /// A model score or built-in model attribute (`##iptm>0.8`).
    ModelCustom(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// A bare name: the attribute has a value.
    Present,
    /// `^name`: the attribute has no value.
    Missing,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AttrValue {
    Number(f32),
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ResItem {
    /// Inclusive, ordered by number, then insertion code (blank first), as
    /// ChimeraX: `:10` is residue 10 only, `:10-12` excludes 12A.
    Range(ResId, ResId),
    Name(String),
}

/// Residue number and insertion code (`b' '` for none).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ResId {
    pub number: i32,
    pub insertion: u8,
}

impl ResId {
    pub fn new(number: i32) -> ResId {
        ResId {
            number,
            insertion: b' ',
        }
    }

    /// Blank sorts before any insertion code.
    fn key(self) -> (i32, u8) {
        (
            self.number,
            if self.insertion == b' ' {
                0
            } else {
                self.insertion
            },
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keyword {
    All,
    Sel,
    Protein,
    Nucleic,
    Ligand,
    Solvent,
    Ions,
    Backbone,
    /// Side chain atoms only, without the alpha carbon that anchors them.
    SideOnly,
    Sidechain,
    Helix,
    Strand,
    Coil,
}

impl Keyword {
    fn parse(word: &str) -> Option<Keyword> {
        Some(match word.to_ascii_lowercase().as_str() {
            "all" => Keyword::All,
            "sel" => Keyword::Sel,
            "protein" => Keyword::Protein,
            "nucleic" | "nucleic-acid" => Keyword::Nucleic,
            "ligand" => Keyword::Ligand,
            "solvent" => Keyword::Solvent,
            "ions" => Keyword::Ions,
            "backbone" | "bb" | "mainchain" | "mc" => Keyword::Backbone,
            "sidechain" | "sc" => Keyword::Sidechain,
            "sideonly" => Keyword::SideOnly,
            "helix" => Keyword::Helix,
            "strand" => Keyword::Strand,
            "coil" => Keyword::Coil,
            _ => return None,
        })
    }
}

#[derive(Debug, Error, PartialEq)]
pub enum SpecError {
    #[error("unknown atom specifier \"{0}\"")]
    Unknown(String),
    #[error("bad {what} in \"{text}\"")]
    Bad { what: &'static str, text: String },
    #[error("unbalanced parentheses in atom specifier")]
    Parens,
    #[error("empty operand for \"{0}\"")]
    Empty(char),
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Word(String),
    Op(char),
}

fn lex(s: &str) -> Vec<Tok> {
    let mut toks = Vec::new();
    let mut word = String::new();
    for c in s.chars() {
        if c.is_whitespace() || matches!(c, '&' | '|' | '~' | '(' | ')') {
            if !word.is_empty() {
                toks.push(Tok::Word(std::mem::take(&mut word)));
            }
            if !c.is_whitespace() {
                toks.push(Tok::Op(c));
            }
        } else {
            word.push(c);
        }
    }
    if !word.is_empty() {
        toks.push(Tok::Word(word));
    }
    toks
}

/// Parse a specifier. An empty string means everything.
pub fn parse(s: &str) -> Result<Spec, SpecError> {
    let toks = lex(s);
    if toks.is_empty() {
        return Ok(Spec::Keyword(Keyword::All));
    }
    let mut p = Parser { toks, pos: 0 };
    let spec = p.or_expr()?;
    if p.pos != p.toks.len() {
        return Err(SpecError::Parens);
    }
    Ok(spec)
}

/// Whether a single command-line token can be part of an atom specifier.
/// Commands use this to find where the specifier ends and keywords begin.
pub fn is_spec_token(tok: &str) -> bool {
    let core = tok.trim_start_matches(['~', '(']).trim_end_matches(')');
    if core.is_empty() || core == "&" || core == "|" || parse_zone(core).is_some() {
        return true;
    }
    parse(core).is_ok()
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek_op(&self) -> Option<char> {
        match self.toks.get(self.pos) {
            Some(Tok::Op(c)) => Some(*c),
            _ => None,
        }
    }

    fn or_expr(&mut self) -> Result<Spec, SpecError> {
        let mut terms = vec![self.and_expr('|')?];
        while self.peek_op() == Some('|') {
            self.pos += 1;
            terms.push(self.and_expr('|')?);
        }
        Ok(if terms.len() == 1 {
            terms.pop().unwrap()
        } else {
            Spec::Union(terms)
        })
    }

    fn and_expr(&mut self, after: char) -> Result<Spec, SpecError> {
        let mut terms = vec![self.seq(after)?];
        while self.peek_op() == Some('&') {
            self.pos += 1;
            terms.push(self.seq('&')?);
        }
        Ok(if terms.len() == 1 {
            terms.pop().unwrap()
        } else {
            Spec::Intersect(terms)
        })
    }

    fn seq(&mut self, after: char) -> Result<Spec, SpecError> {
        let mut terms = Vec::new();
        loop {
            // A zone operator applies to everything before it in the sequence.
            if let Some(Tok::Word(w)) = self.toks.get(self.pos) {
                if let Some((level, within, distance)) = parse_zone(w) {
                    self.pos += 1;
                    let of = match terms.len() {
                        0 => return Err(SpecError::Empty(if within { '<' } else { '>' })),
                        1 => terms.pop().unwrap(),
                        _ => Spec::Union(std::mem::take(&mut terms)),
                    };
                    terms.push(Spec::Zone {
                        of: Box::new(of),
                        level,
                        within,
                        distance,
                    });
                    continue;
                }
            }
            match self.unary()? {
                Some(t) => terms.push(t),
                None => break,
            }
        }
        match terms.len() {
            0 => Err(SpecError::Empty(after)),
            1 => Ok(terms.pop().unwrap()),
            _ => Ok(Spec::Union(terms)),
        }
    }

    fn unary(&mut self) -> Result<Option<Spec>, SpecError> {
        match self.toks.get(self.pos).cloned() {
            Some(Tok::Op('~')) => {
                self.pos += 1;
                let inner = self.unary()?.ok_or(SpecError::Empty('~'))?;
                Ok(Some(Spec::Not(Box::new(inner))))
            }
            Some(Tok::Op('(')) => {
                self.pos += 1;
                let inner = self.or_expr()?;
                if self.peek_op() != Some(')') {
                    return Err(SpecError::Parens);
                }
                self.pos += 1;
                Ok(Some(inner))
            }
            Some(Tok::Word(w)) => {
                self.pos += 1;
                Ok(Some(parse_word(&w)?))
            }
            _ => Ok(None),
        }
    }
}

fn parse_word(w: &str) -> Result<Spec, SpecError> {
    let and = |mut parts: Vec<Spec>| {
        if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            Spec::Intersect(parts)
        }
    };
    // Model attributes, possibly after model numbers and before chain,
    // residue and atom parts: `##iptm>0.8`, `#1-50##name=d_*/A`.
    if let Some(at) = w.find("##") {
        let body = &w[at + 2..];
        let end = body.find(['/', ':', '@']).unwrap_or(body.len());
        let mut parts = Vec::new();
        if at > 0 {
            parts.push(Spec::Hier(parse_hier(&w[..at])?));
        }
        parts.push(parse_attr_list(&body[..end], AttrLevel::Model, w)?);
        if end < body.len() {
            parts.push(parse_word(&body[end..])?);
        }
        return Ok(and(parts));
    }
    // A residue or atom attribute test, possibly after a hierarchy part
    // (#1/A@@bfactor>50).
    if let Some(at) = [w.find("@@"), w.find("::")].into_iter().flatten().min() {
        let level = if w[at..].starts_with("@@") {
            AttrLevel::Atom
        } else {
            AttrLevel::Residue
        };
        let test = parse_attr_list(&w[at + 2..], level, w)?;
        return Ok(if at == 0 {
            test
        } else {
            and(vec![Spec::Hier(parse_hier(&w[..at])?), test])
        });
    }
    if w.starts_with(['#', '/', ':', '@']) {
        return parse_hier(w).map(Spec::Hier);
    }
    if let Some(k) = Keyword::parse(w) {
        return Ok(Spec::Keyword(k));
    }
    element_symbol(w)
        .map(Spec::Element)
        .ok_or_else(|| SpecError::Unknown(w.to_string()))
}

/// Element symbols are case-sensitive in specifiers (`C` carbon, `Ca`
/// calcium; `ca` is nothing), as in ChimeraX.
fn element_symbol(w: &str) -> Option<Element> {
    let b = w.as_bytes();
    let shape_ok = match b {
        [a] => a.is_ascii_uppercase(),
        [a, c] => a.is_ascii_uppercase() && c.is_ascii_lowercase(),
        _ => false,
    };
    if !shape_ok {
        return None;
    }
    let el = Element::from_symbol(w);
    (el != Element::UNKNOWN && el.symbol() == w).then_some(el)
}

/// `@@bfactor>50`, `::name=ALA,number<20`, `##iptm>0.8`: tests of one
/// level separated by commas, all of which must hold (ChimeraX).
fn parse_attr_list(body: &str, level: AttrLevel, word: &str) -> Result<Spec, SpecError> {
    let mut tests = Vec::new();
    let mut quote = None;
    let mut start = 0;
    for (i, c) in body.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, ',') => {
                tests.push(Spec::Attr(parse_attr(&body[start..i], level, word)?));
                start = i + 1;
            }
            _ => {}
        }
    }
    tests.push(Spec::Attr(parse_attr(&body[start..], level, word)?));
    Ok(if tests.len() == 1 {
        tests.pop().unwrap()
    } else {
        Spec::Intersect(tests)
    })
}

/// Which level an attribute test is about (`@@`, `::`, `##`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AttrLevel {
    Atom,
    Residue,
    Model,
}

/// One test: `name op value`, a bare `name` (has a value) or `^name`
/// (has none; loaded attributes and scores only).
fn parse_attr(text: &str, level: AttrLevel, word: &str) -> Result<AttrTest, SpecError> {
    let bad = |what| SpecError::Bad {
        what,
        text: word.to_string(),
    };
    let valid_name = |n: &str| {
        n.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let custom = |name: &str| -> Result<Attr, SpecError> {
        if !valid_name(name) {
            return Err(bad("attribute name"));
        }
        match level {
            AttrLevel::Atom => Err(bad("attribute name")),
            AttrLevel::Residue => Ok(Attr::ResidueCustom(name.to_string())),
            AttrLevel::Model => Ok(Attr::ModelCustom(name.to_string())),
        }
    };
    if let Some(name) = text.strip_prefix('^') {
        return Ok(AttrTest {
            attr: custom(name)?,
            op: Cmp::Missing,
            value: AttrValue::Number(0.0),
        });
    }
    let Some(op_at) = text.find(['=', '!', '<', '>']) else {
        // A bare name: the attribute has a value.
        return Ok(AttrTest {
            attr: custom(text).map_err(|_| bad("attribute test (missing comparison)"))?,
            op: Cmp::Present,
            value: AttrValue::Number(0.0),
        });
    };
    let (name, rest) = text.split_at(op_at);
    let (op, value) = [
        ("==", Cmp::Eq),
        ("!=", Cmp::Ne),
        ("<=", Cmp::Le),
        (">=", Cmp::Ge),
        ("=", Cmp::Eq),
        ("<", Cmp::Lt),
        (">", Cmp::Gt),
    ]
    .into_iter()
    .find_map(|(text, op)| rest.strip_prefix(text).map(|v| (op, v)))
    .ok_or_else(|| bad("comparison"))?;
    let value = value.trim_matches(['"', '\'']);
    if value.is_empty() {
        return Err(bad("attribute value"));
    }
    let attr = match (level, name.to_ascii_lowercase().as_str()) {
        (AttrLevel::Atom, "element") => Attr::AtomElement,
        (AttrLevel::Atom, "name") => Attr::AtomName,
        (AttrLevel::Atom, "bfactor") => Attr::AtomBfactor,
        (AttrLevel::Atom, "occupancy") => Attr::AtomOccupancy,
        (AttrLevel::Residue, "name") => Attr::ResidueName,
        (AttrLevel::Residue, "number") => Attr::ResidueNumber,
        (AttrLevel::Residue, "ss_type") => Attr::ResidueSsType,
        (AttrLevel::Residue, "ss_id") => Attr::ResidueSsId,
        (AttrLevel::Model, "name") => Attr::ModelName,
        _ => custom(name)?,
    };
    let textual = matches!(
        attr,
        Attr::AtomElement | Attr::AtomName | Attr::ResidueName | Attr::ModelName
    );
    let value = if textual {
        if !matches!(op, Cmp::Eq | Cmp::Ne) {
            return Err(bad("comparison for a name"));
        }
        AttrValue::Text(value.to_string())
    } else {
        AttrValue::Number(value.parse().map_err(|_| bad("number"))?)
    };
    Ok(AttrTest { attr, op, value })
}

impl AttrTest {
    fn test_number(&self, x: f32) -> bool {
        let AttrValue::Number(v) = self.value else {
            return false;
        };
        match self.op {
            Cmp::Eq => x == v,
            Cmp::Ne => x != v,
            Cmp::Lt => x < v,
            Cmp::Le => x <= v,
            Cmp::Gt => x > v,
            Cmp::Ge => x >= v,
            Cmp::Present => true,
            Cmp::Missing => false,
        }
    }

    /// A value that may be missing: `^name` matches only missing values,
    /// every other test needs one.
    fn test_option(&self, x: Option<f32>) -> bool {
        match (self.op, x) {
            (Cmp::Missing, x) => x.is_none(),
            (_, Some(v)) => self.test_number(v),
            (_, None) => false,
        }
    }

    fn test_text(&self, x: &str) -> bool {
        let AttrValue::Text(v) = &self.value else {
            return false;
        };
        let m = wildcard_match(v, x);
        if self.op == Cmp::Ne { !m } else { m }
    }

    /// Whether a model-level test holds for the model (`None` for atom
    /// and residue tests).
    fn model_test(&self, m: &Model) -> Option<bool> {
        match &self.attr {
            Attr::ModelName => Some(self.test_text(&m.structure.name)),
            Attr::ModelCustom(name) => {
                Some(self.test_option(crate::attributes::model_value(m, name)))
            }
            _ => None,
        }
    }

    fn eval(&self, m: &Model) -> Vec<bool> {
        let s = &m.structure;
        if let Some(b) = self.model_test(m) {
            return vec![b; s.atoms.len()];
        }
        if let Attr::ResidueCustom(name) = &self.attr {
            let res: Vec<bool> = (0..s.residues.len())
                .map(|r| self.test_option(crate::attributes::residue_value(s, name, r)))
                .collect();
            return s.atoms.residue.iter().map(|&r| res[r as usize]).collect();
        }
        (0..s.atoms.len())
            .map(|a| {
                let r = s.atoms.residue[a] as usize;
                match &self.attr {
                    Attr::AtomElement => self.test_text(s.atoms.element[a].symbol()),
                    Attr::AtomName => self.test_text(s.atoms.name[a].as_str()),
                    Attr::AtomBfactor => self.test_number(s.atoms.bfactor[a]),
                    Attr::AtomOccupancy => self.test_number(s.atoms.occupancy[a]),
                    Attr::ResidueName => self.test_text(s.residues.name[r].as_str()),
                    Attr::ResidueNumber => self.test_number(s.residues.number[r] as f32),
                    Attr::ResidueSsType => self.test_number(match s.residues.ss[r] {
                        SecStruct::Coil => 0.0,
                        SecStruct::Helix => 1.0,
                        SecStruct::Strand => 2.0,
                    }),
                    Attr::ResidueSsId => self.test_number(s.residues.ss_id[r] as f32),
                    Attr::ResidueCustom(_) | Attr::ModelName | Attr::ModelCustom(_) => {
                        unreachable!("handled above")
                    }
                }
            })
            .collect()
    }
}

fn parse_hier(w: &str) -> Result<Hier, SpecError> {
    let bad = |what| SpecError::Bad {
        what,
        text: w.to_string(),
    };
    let mut h = Hier::default();
    let mut rest = w;
    let mut level = 0;
    while let Some(c) = rest.chars().next() {
        let lvl = match c {
            '#' => 1,
            '/' => 2,
            ':' => 3,
            '@' => 4,
            _ => return Err(bad("specifier")),
        };
        if lvl <= level {
            return Err(bad("specifier order"));
        }
        level = lvl;
        let body_end = rest[1..]
            .find(['#', '/', ':', '@'])
            .map_or(rest.len(), |i| i + 1);
        let body = &rest[1..body_end];
        rest = &rest[body_end..];
        if body.is_empty() {
            return Err(bad("empty field"));
        }
        let items = body.split(',');
        match c {
            '#' => {
                let _ = items;
                let ranges = |text: &str| -> Result<Vec<(u32, u32)>, SpecError> {
                    text.split(',')
                        .map(|item| {
                            let (a, b) = item.split_once('-').unwrap_or((item, item));
                            Ok((
                                a.parse().map_err(|_| bad("model number"))?,
                                b.parse().map_err(|_| bad("model number"))?,
                            ))
                        })
                        .collect()
                };
                let (top, sub) = match body.split_once('.') {
                    Some((t, s)) => (ranges(t)?, Some(ranges(s)?)),
                    None => (ranges(body)?, None),
                };
                h.models = Some(ModelSpec { top, sub });
            }
            '/' => h.chains = Some(items.map(str::to_string).collect()),
            ':' => {
                let mut v = Vec::new();
                for item in items {
                    if item.is_empty() {
                        return Err(bad("residue"));
                    }
                    v.push(match parse_range(item) {
                        Some((a, b)) => ResItem::Range(a, b),
                        None if item.starts_with(|c: char| c.is_ascii_digit() || c == '-') => {
                            return Err(bad("residue range"));
                        }
                        None => ResItem::Name(item.to_string()),
                    });
                }
                h.residues = Some(v);
            }
            _ => h.atoms = Some(items.map(str::to_string).collect()),
        }
    }
    Ok(h)
}

/// A residue number with an optional insertion code (`10`, `-3`, `52A`)
/// at the start of `t`, and the rest of `t`.
fn parse_res_id(t: &str) -> Option<(ResId, &str)> {
    let start = usize::from(t.starts_with('-'));
    let digits = t[start..]
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(t.len() - start);
    let e = start + digits;
    let number: i32 = t[..e].parse().ok()?;
    let rest = &t[e..];
    match rest.as_bytes().first() {
        Some(&c) if c.is_ascii_alphabetic() => Some((
            ResId {
                number,
                insertion: c.to_ascii_uppercase(),
            },
            &rest[1..],
        )),
        _ => Some((
            ResId {
                number,
                insertion: b' ',
            },
            rest,
        )),
    }
}

/// `5`, `-3`, `52A`, `5-10`, `-3-10`, `-10--3`, `52A-60`.
fn parse_range(s: &str) -> Option<(ResId, ResId)> {
    let (a, rest) = parse_res_id(s)?;
    if rest.is_empty() {
        return Some((a, a));
    }
    let (b, rest) = parse_res_id(rest.strip_prefix('-')?)?;
    rest.is_empty().then_some((a, b))
}

/// Case-insensitive match with `*` (any run) and `?` (any one char).
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    fn rec(p: &[u8], t: &[u8]) -> bool {
        match p.first() {
            None => t.is_empty(),
            Some(b'*') => (0..=t.len()).any(|i| rec(&p[1..], &t[i..])),
            Some(b'?') => !t.is_empty() && rec(&p[1..], &t[1..]),
            Some(c) => {
                t.first().is_some_and(|d| c.eq_ignore_ascii_case(d)) && rec(&p[1..], &t[1..])
            }
        }
    }
    rec(pattern.as_bytes(), text.as_bytes())
}

/// Reference atoms of zone specs, hashed once per `resolve` (zones look at
/// every model, and `resolve` evaluates model by model).
#[derive(Default)]
struct ZoneCache {
    grids: std::cell::RefCell<Vec<(*const Spec, f32, std::rc::Rc<ZoneGrid>)>>,
}

impl ZoneCache {
    fn grid(&self, of: &Spec, scene: &Scene, distance: f32) -> std::rc::Rc<ZoneGrid> {
        let key = of as *const Spec;
        if let Some((_, _, g)) = self
            .grids
            .borrow()
            .iter()
            .find(|(k, d, _)| *k == key && *d == distance)
        {
            return g.clone();
        }
        let sel = of.resolve(scene);
        let mut points = Vec::new();
        for (id, mask) in sel.iter() {
            let Some(m) = scene.get(id) else { continue };
            for (a, &on) in mask.iter().enumerate() {
                if on {
                    points.push(m.scene_coord(a));
                }
            }
        }
        let g = std::rc::Rc::new(ZoneGrid::new(&points, distance));
        self.grids.borrow_mut().push((key, distance, g.clone()));
        g
    }
}

/// Points hashed into cells of the zone distance: a query looks at 27 cells.
pub struct ZoneGrid {
    cell: f32,
    distance2: f32,
    cells: HashMap<[i32; 3], Vec<glam::Vec3>>,
}

impl ZoneGrid {
    pub fn new(points: &[glam::Vec3], distance: f32) -> ZoneGrid {
        let cell = distance.max(0.5);
        let mut cells: HashMap<[i32; 3], Vec<glam::Vec3>> = HashMap::new();
        for &p in points {
            cells.entry(Self::key(p, cell)).or_default().push(p);
        }
        ZoneGrid {
            cell,
            distance2: distance * distance,
            cells,
        }
    }

    fn key(p: glam::Vec3, cell: f32) -> [i32; 3] {
        (p / cell).floor().as_ivec3().to_array()
    }

    /// Any point closer than the distance (strictly) to `p`.
    pub fn near(&self, p: glam::Vec3) -> bool {
        let [x, y, z] = Self::key(p, self.cell);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(list) = self.cells.get(&[x + dx, y + dy, z + dz]) {
                        if list.iter().any(|q| q.distance_squared(p) < self.distance2) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}

impl Spec {
    pub fn resolve(&self, scene: &Scene) -> Selection {
        let mut sel = Selection::new();
        let zones = ZoneCache::default();
        for m in scene.models() {
            if m.structure.atoms.is_empty() {
                // Maps have no atoms: they match model-level specs only.
                if self.whole_model(scene, m) {
                    sel.include_model(m.id);
                }
            } else {
                sel.set_mask(m.id, self.eval(scene, m, &zones));
            }
        }
        sel
    }

    /// Whether a model without atoms is specified: by model number (`#2`,
    /// `~#1`), `all` or `sel`, not by atom-level parts (`protein`, `:10`).
    fn whole_model(&self, scene: &Scene, m: &Model) -> bool {
        match self {
            Spec::Hier(h) => {
                h.chains.is_none()
                    && h.residues.is_none()
                    && h.atoms.is_none()
                    && h.models.as_ref().is_none_or(|ms| ms.matches(m.id))
            }
            Spec::Keyword(Keyword::All) => true,
            Spec::Keyword(Keyword::Sel) => scene.selection.mask(m.id).is_some(),
            Spec::Attr(t) => t.model_test(m).unwrap_or(false),
            Spec::Keyword(_) | Spec::Element(_) => false,
            Spec::Not(s) => !s.whole_model(scene, m),
            Spec::Zone { .. } => false,
            Spec::Union(v) => v.iter().any(|s| s.whole_model(scene, m)),
            Spec::Intersect(v) => v.iter().all(|s| s.whole_model(scene, m)),
        }
    }

    fn eval(&self, scene: &Scene, m: &Model, zones: &ZoneCache) -> Vec<bool> {
        let n = m.structure.atoms.len();
        match self {
            Spec::Hier(h) => h.eval(m),
            Spec::Keyword(k) => keyword_mask(*k, scene, m),
            Spec::Element(e) => m.structure.atoms.element.iter().map(|x| x == e).collect(),
            Spec::Attr(t) => t.eval(m),
            Spec::Not(s) => s.eval(scene, m, zones).into_iter().map(|b| !b).collect(),
            Spec::Zone {
                of,
                level,
                within,
                distance,
            } => {
                let grid = zones.grid(of, scene, *distance);
                let st = &m.structure;
                let near: Vec<bool> = (0..n).map(|a| grid.near(m.scene_coord(a))).collect();
                let hit: Vec<bool> = match level {
                    ZoneLevel::Atom => near,
                    ZoneLevel::Residue => {
                        let mut res = vec![false; st.residues.len()];
                        for (a, &x) in near.iter().enumerate() {
                            if x {
                                res[st.atoms.residue[a] as usize] = true;
                            }
                        }
                        (0..n).map(|a| res[st.atoms.residue[a] as usize]).collect()
                    }
                    ZoneLevel::Model => vec![near.iter().any(|&x| x); n],
                };
                if *within {
                    hit
                } else {
                    hit.into_iter().map(|b| !b).collect()
                }
            }
            Spec::Union(v) => v.iter().fold(vec![false; n], |mut acc, s| {
                acc.iter_mut()
                    .zip(s.eval(scene, m, zones))
                    .for_each(|(a, b)| *a |= b);
                acc
            }),
            Spec::Intersect(v) => v.iter().fold(vec![true; n], |mut acc, s| {
                acc.iter_mut()
                    .zip(s.eval(scene, m, zones))
                    .for_each(|(a, b)| *a &= b);
                acc
            }),
        }
    }
}

impl Hier {
    fn eval(&self, m: &Model) -> Vec<bool> {
        let s = &m.structure;
        let n = s.atoms.len();
        if let Some(models) = &self.models {
            if !models.matches(m.id) {
                return vec![false; n];
            }
        }
        let chain_ok: Vec<bool> = (0..s.chains.len())
            .map(|c| {
                self.chains
                    .as_ref()
                    .is_none_or(|ids| ids.iter().any(|id| s.chains.id[c] == id.as_str()))
            })
            .collect();
        let res_ok: Vec<bool> = (0..s.residues.len())
            .map(|r| {
                chain_ok[s.residues.chain[r] as usize]
                    && self.residues.as_ref().is_none_or(|items| {
                        items.iter().any(|it| match it {
                            ResItem::Range(a, b) => {
                                let id = ResId {
                                    number: s.residues.number[r],
                                    insertion: s.residues.insertion[r].to_ascii_uppercase(),
                                }
                                .key();
                                a.key() <= id && id <= b.key()
                            }
                            ResItem::Name(p) => wildcard_match(p, s.residues.name[r].as_str()),
                        })
                    })
            })
            .collect();
        (0..n)
            .map(|a| {
                res_ok[s.atoms.residue[a] as usize]
                    && self.atoms.as_ref().is_none_or(|pats| {
                        pats.iter()
                            .any(|p| wildcard_match(p, s.atoms.name[a].as_str()))
                    })
            })
            .collect()
    }
}

fn keyword_mask(k: Keyword, scene: &Scene, m: &Model) -> Vec<bool> {
    let s = &m.structure;
    let n = s.atoms.len();
    if k == Keyword::Sel {
        return scene
            .selection
            .mask(m.id)
            .map_or_else(|| vec![false; n], <[bool]>::to_vec);
    }
    (0..n)
        .map(|a| {
            let r = s.atoms.residue[a] as usize;
            let kind = s.residues.kind[r];
            let name = s.atoms.name[a].as_str();
            match k {
                Keyword::All => true,
                Keyword::Protein => kind == ResidueKind::Protein,
                Keyword::Nucleic => kind == ResidueKind::Nucleic,
                Keyword::Solvent => kind == ResidueKind::Water,
                Keyword::Ions => kind == ResidueKind::Other && s.residues.atoms(r).len() == 1,
                Keyword::Ligand => kind == ResidueKind::Other && s.residues.atoms(r).len() > 1,
                Keyword::Backbone => kind == ResidueKind::Protein && is_protein_backbone_atom(name),
                // As in ChimeraX, the side chain includes the atom that
                // anchors it (CA; Pro's N closes the ring), so a drawn side
                // chain connects to the cartoon.
                Keyword::Sidechain => {
                    kind == ResidueKind::Protein
                        && (!is_protein_backbone_atom(name)
                            || name == "CA"
                            || (name == "N" && s.residues.name[r].as_str() == "PRO"))
                }
                Keyword::SideOnly => {
                    kind == ResidueKind::Protein && !is_protein_backbone_atom(name)
                }
                Keyword::Helix => s.residues.ss[r] == SecStruct::Helix,
                Keyword::Strand => s.residues.ss[r] == SecStruct::Strand,
                Keyword::Coil => {
                    kind == ResidueKind::Protein && s.residues.ss[r] == SecStruct::Coil
                }
                Keyword::Sel => unreachable!(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_match_model_level_specs_only() {
        use crate::glam::Vec3;
        use crate::scene::ModelId;
        use crate::volume::Grid;
        let mut scene = Scene::new();
        let grid = Grid::new([2, 2, 2], vec![0.0; 8], Vec3::ZERO, Vec3::ONE);
        let id = scene.add_volume("map", grid);
        assert_eq!(id, ModelId::new(1));
        let has = |spec: &str, scene: &Scene| parse(spec).unwrap().resolve(scene).models() == [id];
        assert!(has("#1", &scene) && has("all", &scene) && has("~#2", &scene));
        assert!(!has("#2", &scene) && !has("protein", &scene) && !has("#1:10", &scene));
        assert!(!has("sel", &scene));
        scene.selection.include_model(id);
        assert!(has("sel", &scene));
        assert_eq!(scene.selection.atom_count(), 0);
        assert!(scene.get(id).unwrap().bounds().is_some());
    }

    #[test]
    fn parses_hierarchy() {
        let Spec::Hier(h) = parse("#1-3,5/A,B:10-20,-2,ALA@CA,C*").unwrap() else {
            panic!()
        };
        assert_eq!(
            h.models,
            Some(ModelSpec {
                top: vec![(1, 3), (5, 5)],
                sub: None
            })
        );
        let Spec::Hier(h2) = parse("#1,2.3-4").unwrap() else {
            panic!()
        };
        let m = h2.models.unwrap();
        use crate::scene::ModelId;
        assert!(m.matches(ModelId::sub(2, 4)) && m.matches(ModelId::sub(1, 3)));
        assert!(!m.matches(ModelId::new(1)) && !m.matches(ModelId::sub(1, 5)));
        let Spec::Hier(h3) = parse("#1").unwrap() else {
            panic!()
        };
        let m = h3.models.unwrap();
        assert!(m.matches(ModelId::new(1)) && m.matches(ModelId::sub(1, 7)));
        assert!(parse("#1.").is_err() && parse("#1.x").is_err());
        assert_eq!(h.chains, Some(vec!["A".into(), "B".into()]));
        assert_eq!(
            h.residues,
            Some(vec![
                ResItem::Range(ResId::new(10), ResId::new(20)),
                ResItem::Range(ResId::new(-2), ResId::new(-2)),
                ResItem::Name("ALA".into())
            ])
        );
        assert_eq!(h.atoms, Some(vec!["CA".into(), "C*".into()]));
    }

    #[test]
    fn operators_and_precedence() {
        let s = parse("#1 #2 & protein | ~ligand").unwrap();
        let Spec::Union(or) = s else { panic!("{s:?}") };
        assert!(matches!(&or[0], Spec::Intersect(v) if matches!(&v[0], Spec::Union(_))));
        assert!(matches!(&or[1], Spec::Not(_)));
        assert!(parse("(#1 | #2) & :5").is_ok());
        assert_eq!(parse("(#1"), Err(SpecError::Parens));
        assert_eq!(parse("#1 &"), Err(SpecError::Empty('&')));
    }

    #[test]
    fn rejects_non_specs() {
        assert!(parse("#ff0000").is_err());
        assert!(parse("red").is_err());
        assert!(parse(":1@CA/A").is_err());
        assert!(is_spec_token("#1"));
        assert!(is_spec_token("~sel"));
        assert!(is_spec_token("&"));
        assert!(is_spec_token("(#1"));
        assert!(!is_spec_token("palette"));
        assert!(!is_spec_token("#fff"));
    }

    #[test]
    fn elements_and_attributes() {
        assert_eq!(parse("H"), Ok(Spec::Element(Element::H)));
        assert_eq!(parse("Fe"), Ok(Spec::Element(Element(26))));
        // Case-sensitive: lower case and odd shapes are not elements.
        assert!(parse("h").is_err());
        assert!(parse("FE").is_err());
        assert!(parse("Xx").is_err());
        assert!(is_spec_token("H"));
        assert!(!is_spec_token("red"));
        let Spec::Attr(t) = parse("@@bfactor>=50").unwrap() else {
            panic!()
        };
        assert_eq!((t.attr, t.op), (Attr::AtomBfactor, Cmp::Ge));
        assert_eq!(t.value, AttrValue::Number(50.0));
        assert!(matches!(parse("::name=ALA"), Ok(Spec::Attr(_))));
        assert!(matches!(parse("#1/A@@bfactor<30"), Ok(Spec::Intersect(_))));
        assert!(parse("@@bfactor>x").is_err());
        assert!(parse("@@nope=1").is_err());
        assert!(parse("::name>ALA").is_err());
        assert!(parse("@@bfactor").is_err());
    }

    #[test]
    fn ranges() {
        let r = |n| ResId::new(n);
        assert_eq!(parse_range("-10--3"), Some((r(-10), r(-3))));
        assert_eq!(parse_range("-3-10"), Some((r(-3), r(10))));
        assert_eq!(parse_range("12"), Some((r(12), r(12))));
        let ins = ResId {
            number: 52,
            insertion: b'A',
        };
        assert_eq!(parse_range("52a"), Some((ins, ins)));
        assert_eq!(parse_range("52A-60"), Some((ins, r(60))));
        assert_eq!(parse_range("12xy"), None);
    }

    /// Chain A: residues 10, 10A, 10B, 11 (insertion codes), with a
    /// loaded attribute; the model has a score.
    fn insertion_scene() -> (Scene, crate::scene::ModelId) {
        use crate::structure::{AtomRecord, StructureBuilder};
        let mut b = StructureBuilder::new("design_7");
        for (i, (num, ins)) in [(10, b' '), (10, b'A'), (10, b'B'), (11, b' ')]
            .into_iter()
            .enumerate()
        {
            b.add_atom(AtomRecord {
                chain_id: "A",
                residue_name: "ALA",
                residue_number: num,
                insertion: ins,
                atom_name: "CA",
                element: Element::C,
                coord: glam::Vec3::new(i as f32 * 3.8, 0.0, 0.0),
                bfactor: 50.0 + i as f32 * 10.0,
                occupancy: 1.0,
                hetero: false,
            });
        }
        let mut st = b.finish();
        st.residue_attrs
            .insert("score".into(), vec![0.1, f32::NAN, 0.7, 0.9]);
        let mut scene = Scene::new();
        let id = scene.add(st);
        scene
            .get_mut(id)
            .unwrap()
            .scores
            .insert("iptm".into(), 0.82);
        (scene, id)
    }

    #[test]
    fn insertion_codes_and_attributes() {
        let (scene, id) = insertion_scene();
        let count = |spec: &str| parse(spec).unwrap().resolve(&scene).atom_count();
        // :10 is residue 10 only; ranges order insertion codes after blank.
        assert_eq!(count(":10"), 1);
        assert_eq!(count(":10A"), 1);
        assert_eq!(count(":10a-11"), 3);
        assert_eq!(count(":10-10B"), 3);
        // Loaded residue attributes, several tests per word, present/missing.
        assert_eq!(count("::score>0.5"), 2);
        assert_eq!(count("::score>0.5,number<11"), 1);
        assert_eq!(count("::score"), 3);
        assert_eq!(count("::^score"), 1);
        assert_eq!(count("::nosuch>1"), 0);
        assert_eq!(count("@@bfactor>55,bfactor<75"), 2);
        assert_eq!(count("::kdHydrophobicity>1"), 4);
        // Model attributes: scores, name, built-ins; with other parts.
        assert_eq!(count("##iptm>0.8"), 4);
        assert_eq!(count("##iptm<0.8"), 0);
        assert_eq!(count("##name=design_*"), 4);
        assert_eq!(count("##name=other"), 0);
        assert_eq!(count("#1##iptm>0.5/A:11"), 1);
        assert_eq!(count("##residues=4"), 4);
        assert_eq!(count("##^iptm"), 0);
        assert!(parse("##iptm>x").is_err());
        assert!(parse("::1bad>2").is_err());
        assert!(is_spec_token("##iptm>0.8") && is_spec_token("::score"));
        let _ = id;
    }

    #[test]
    fn wildcards() {
        assert!(wildcard_match("C*", "CA"));
        assert!(wildcard_match("c?", "CB"));
        assert!(!wildcard_match("C?", "C"));
        assert!(wildcard_match("*", ""));
    }
}
