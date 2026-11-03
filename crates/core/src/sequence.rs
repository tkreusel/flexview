//! Sequences of selected residues as text (copying from the sequence
//! viewer, `info sequence`).

use crate::scene::{ModelId, Scene};
use crate::selection::Selection;

/// A run of consecutive selected polymer residues of one chain.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub model: ModelId,
    pub model_name: String,
    /// Chain ID (may be empty).
    pub chain: String,
    pub first: i32,
    pub last: i32,
    /// One-letter codes.
    pub letters: String,
}

impl Segment {
    /// `#1/A:5-20` (atom specifier of the segment).
    pub fn spec(&self) -> String {
        let mut s = self.model.to_string();
        if !self.chain.is_empty() {
            s.push('/');
            s.push_str(&self.chain);
        }
        if self.first == self.last {
            s.push_str(&format!(":{}", self.first));
        } else {
            s.push_str(&format!(":{}-{}", self.first, self.last));
        }
        s
    }
}

/// Selected polymer residues (any atom selected), split into runs at
/// unselected residues and chain ends, in model and chain order.
pub fn segments(scene: &Scene, selection: &Selection) -> Vec<Segment> {
    let mut out = Vec::new();
    for (id, mask) in selection.iter() {
        let Some(m) = scene.get(id) else { continue };
        let st = &m.structure;
        for c in 0..st.chains.len() {
            let chain = st.chains.id[c].as_str().trim().to_string();
            let mut run: Option<Segment> = None;
            for r in st.chains.residues(c) {
                if !st.residues.kind[r].is_polymer() {
                    continue;
                }
                let selected = st.residues.atoms(r).any(|a| mask[a]);
                if !selected {
                    out.extend(run.take());
                    continue;
                }
                let number = st.residues.number[r];
                let seg = run.get_or_insert_with(|| Segment {
                    model: id,
                    model_name: st.name.clone(),
                    chain: chain.clone(),
                    first: number,
                    last: number,
                    letters: String::new(),
                });
                seg.last = number;
                seg.letters.push(st.residues.letter(r) as char);
            }
            out.extend(run);
        }
    }
    out
}

/// One segment: just its letters (paste into BLAST, ColabFold, …).
/// Several: FASTA, `>name #1/A:5-20` headers, sequences on one line.
pub fn to_text(segments: &[Segment]) -> String {
    match segments {
        [] => String::new(),
        [one] => one.letters.clone(),
        many => {
            let mut s = String::new();
            for seg in many {
                s.push_str(&format!(
                    ">{} {}\n{}\n",
                    seg.model_name,
                    seg.spec(),
                    seg.letters
                ));
            }
            s
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structure::{AtomRecord, StructureBuilder};

    fn record<'a>(chain: &'a str, name: &'a str, number: i32) -> AtomRecord<'a> {
        AtomRecord {
            chain_id: chain,
            residue_name: name,
            residue_number: number,
            insertion: b' ',
            atom_name: "CA",
            element: crate::Element::C,
            coord: crate::glam::Vec3::new(number as f32 * 3.8, 0.0, 0.0),
            bfactor: 0.0,
            occupancy: 1.0,
            hetero: false,
        }
    }

    #[test]
    fn runs_split_at_gaps_and_chains() {
        let mut b = StructureBuilder::new("x");
        for (i, n) in ["ALA", "GLY", "SER", "TRP"].iter().enumerate() {
            b.add_atom(record("A", n, i as i32 + 1));
        }
        b.add_atom(record("B", "LYS", 1));
        let mut scene = Scene::new();
        let id = scene.add(b.finish());
        let mut sel = Selection::new();
        sel.set_mask(id, vec![true, true, false, true, true]);
        let segs = segments(&scene, &sel);
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0].letters, "AG");
        assert_eq!(segs[0].spec(), "#1/A:1-2");
        assert_eq!(segs[1].spec(), "#1/A:4");
        assert_eq!(to_text(&segs[..1]), "AG");
        assert_eq!(
            to_text(&segs),
            ">x #1/A:1-2\nAG\n>x #1/A:4\nW\n>x #1/B:1\nK\n"
        );
    }
}
