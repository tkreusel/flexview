//! Atom specifiers: a subset of the ChimeraX atomspec language.
//!
//! ```text
//! #1  #1-5,8  #2/A  /A,B:10-50  :ALA,GLY  :12@CA,CB  @C*      hierarchy
//! protein nucleic ligand solvent ions backbone sidechain     keywords
//! helix strand coil sel all
//! ~spec   a & b   a | b   a b (union)   ( ... )               operators
//! ```
//!
//! Precedence, tightest first: `~`, juxtaposition (union), `&`, `|`.
//! Chain IDs are case-sensitive; residue and atom names are not and accept
//! `*` / `?` wildcards. See docs/COMMANDS.md for what is not supported yet.

use thiserror::Error;

use crate::residue::{ResidueKind, SecStruct, is_protein_backbone_atom};
use crate::scene::{Model, Scene};
use crate::selection::Selection;

#[derive(Clone, Debug, PartialEq)]
pub enum Spec {
    Hier(Hier),
    Keyword(Keyword),
    Not(Box<Spec>),
    Union(Vec<Spec>),
    Intersect(Vec<Spec>),
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Hier {
    pub models: Option<Vec<(u32, u32)>>,
    pub chains: Option<Vec<String>>,
    pub residues: Option<Vec<ResItem>>,
    pub atoms: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ResItem {
    Range(i32, i32),
    Name(String),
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
            "backbone" => Keyword::Backbone,
            "sidechain" => Keyword::Sidechain,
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
    if core.is_empty() || core == "&" || core == "|" {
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
        while let Some(t) = self.unary()? {
            terms.push(t);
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
    if w.starts_with(['#', '/', ':', '@']) {
        return parse_hier(w).map(Spec::Hier);
    }
    Keyword::parse(w)
        .map(Spec::Keyword)
        .ok_or_else(|| SpecError::Unknown(w.to_string()))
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
                let mut v = Vec::new();
                for item in items {
                    let (a, b) = match item.split_once('-') {
                        Some((a, b)) => (a, b),
                        None => (item, item),
                    };
                    let a = a.parse().map_err(|_| bad("model number"))?;
                    let b = b.parse().map_err(|_| bad("model number"))?;
                    v.push((a, b));
                }
                h.models = Some(v);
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

/// `5`, `-3`, `5-10`, `-3-10`, `-10--3`.
fn parse_range(s: &str) -> Option<(i32, i32)> {
    let num_end = |t: &str| {
        let start = usize::from(t.starts_with('-'));
        start
            + t[start..]
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(t.len() - start)
    };
    let e = num_end(s);
    let a: i32 = s[..e].parse().ok()?;
    let rest = &s[e..];
    if rest.is_empty() {
        return Some((a, a));
    }
    let b: i32 = rest.strip_prefix('-')?.parse().ok()?;
    Some((a, b))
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

impl Spec {
    pub fn resolve(&self, scene: &Scene) -> Selection {
        let mut sel = Selection::new();
        for m in scene.models() {
            sel.set_mask(m.id, self.eval(scene, m));
        }
        sel
    }

    fn eval(&self, scene: &Scene, m: &Model) -> Vec<bool> {
        let n = m.structure.atoms.len();
        match self {
            Spec::Hier(h) => h.eval(m),
            Spec::Keyword(k) => keyword_mask(*k, scene, m),
            Spec::Not(s) => s.eval(scene, m).into_iter().map(|b| !b).collect(),
            Spec::Union(v) => v.iter().fold(vec![false; n], |mut acc, s| {
                acc.iter_mut()
                    .zip(s.eval(scene, m))
                    .for_each(|(a, b)| *a |= b);
                acc
            }),
            Spec::Intersect(v) => v.iter().fold(vec![true; n], |mut acc, s| {
                acc.iter_mut()
                    .zip(s.eval(scene, m))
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
            if !models.iter().any(|&(a, b)| m.id.0 >= a && m.id.0 <= b) {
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
                            ResItem::Range(a, b) => (*a..=*b).contains(&s.residues.number[r]),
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
                Keyword::Sidechain => {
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
    fn parses_hierarchy() {
        let Spec::Hier(h) = parse("#1-3,5/A,B:10-20,-2,ALA@CA,C*").unwrap() else {
            panic!()
        };
        assert_eq!(h.models, Some(vec![(1, 3), (5, 5)]));
        assert_eq!(h.chains, Some(vec!["A".into(), "B".into()]));
        assert_eq!(
            h.residues,
            Some(vec![
                ResItem::Range(10, 20),
                ResItem::Range(-2, -2),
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
    fn ranges() {
        assert_eq!(parse_range("-10--3"), Some((-10, -3)));
        assert_eq!(parse_range("-3-10"), Some((-3, 10)));
        assert_eq!(parse_range("12"), Some((12, 12)));
        assert_eq!(parse_range("12x"), None);
    }

    #[test]
    fn wildcards() {
        assert!(wildcard_match("C*", "CA"));
        assert!(wildcard_match("c?", "CB"));
        assert!(!wildcard_match("C?", "C"));
        assert!(wildcard_match("*", ""));
    }
}
