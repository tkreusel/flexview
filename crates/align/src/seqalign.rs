//! Global pairwise sequence alignment (Needleman–Wunsch with affine gaps,
//! Gotoh), end gaps free.
//!
//! A gap of length L costs `gap_open + (L - 1) * gap_extend`. Defaults match
//! ChimeraX matchmaker: BLOSUM-62, open 12, extend 1. ChimeraX additionally
//! mixes in a secondary-structure score (30%); that needs DSSP and is on the
//! roadmap.

#[derive(Clone, Copy, Debug)]
pub struct GapPenalties {
    pub open: i32,
    pub extend: i32,
}

impl Default for GapPenalties {
    fn default() -> Self {
        GapPenalties {
            open: 12,
            extend: 1,
        }
    }
}

/// Substitution scores for one-letter codes.
pub trait Scoring {
    fn score(&self, a: u8, b: u8) -> i32;
}

const BLOSUM_ORDER: &[u8; 24] = b"ARNDCQEGHILKMFPSTWYVBZX*";

#[rustfmt::skip]
const BLOSUM62: [[i8; 24]; 24] = [
    [ 4,-1,-2,-2, 0,-1,-1, 0,-2,-1,-1,-1,-1,-2,-1, 1, 0,-3,-2, 0,-2,-1, 0,-4],
    [-1, 5, 0,-2,-3, 1, 0,-2, 0,-3,-2, 2,-1,-3,-2,-1,-1,-3,-2,-3,-1, 0,-1,-4],
    [-2, 0, 6, 1,-3, 0, 0, 0, 1,-3,-3, 0,-2,-3,-2, 1, 0,-4,-2,-3, 3, 0,-1,-4],
    [-2,-2, 1, 6,-3, 0, 2,-1,-1,-3,-4,-1,-3,-3,-1, 0,-1,-4,-3,-3, 4, 1,-1,-4],
    [ 0,-3,-3,-3, 9,-3,-4,-3,-3,-1,-1,-3,-1,-2,-3,-1,-1,-2,-2,-1,-3,-3,-2,-4],
    [-1, 1, 0, 0,-3, 5, 2,-2, 0,-3,-2, 1, 0,-3,-1, 0,-1,-2,-1,-2, 0, 3,-1,-4],
    [-1, 0, 0, 2,-4, 2, 5,-2, 0,-3,-3, 1,-2,-3,-1, 0,-1,-3,-2,-2, 1, 4,-1,-4],
    [ 0,-2, 0,-1,-3,-2,-2, 6,-2,-4,-4,-2,-3,-3,-2, 0,-2,-2,-3,-3,-1,-2,-1,-4],
    [-2, 0, 1,-1,-3, 0, 0,-2, 8,-3,-3,-1,-2,-1,-2,-1,-2,-2, 2,-3, 0, 0,-1,-4],
    [-1,-3,-3,-3,-1,-3,-3,-4,-3, 4, 2,-3, 1, 0,-3,-2,-1,-3,-1, 3,-3,-3,-1,-4],
    [-1,-2,-3,-4,-1,-2,-3,-4,-3, 2, 4,-2, 2, 0,-3,-2,-1,-2,-1, 1,-4,-3,-1,-4],
    [-1, 2, 0,-1,-3, 1, 1,-2,-1,-3,-2, 5,-1,-3,-1, 0,-1,-3,-2,-2, 0, 1,-1,-4],
    [-1,-1,-2,-3,-1, 0,-2,-3,-2, 1, 2,-1, 5, 0,-2,-1,-1,-1,-1, 1,-3,-1,-1,-4],
    [-2,-3,-3,-3,-2,-3,-3,-3,-1, 0, 0,-3, 0, 6,-4,-2,-2, 1, 3,-1,-3,-3,-1,-4],
    [-1,-2,-2,-1,-3,-1,-1,-2,-2,-3,-3,-1,-2,-4, 7,-1,-1,-4,-3,-2,-2,-1,-2,-4],
    [ 1,-1, 1, 0,-1, 0, 0, 0,-1,-2,-2, 0,-1,-2,-1, 4, 1,-3,-2,-2, 0, 0, 0,-4],
    [ 0,-1, 0,-1,-1,-1,-1,-2,-2,-1,-1,-1,-1,-2,-1, 1, 5,-2,-2, 0,-1,-1, 0,-4],
    [-3,-3,-4,-4,-2,-2,-3,-2,-2,-3,-2,-3,-1, 1,-4,-3,-2,11, 2,-3,-4,-3,-2,-4],
    [-2,-2,-2,-3,-2,-1,-2,-3, 2,-1,-1,-2,-1, 3,-3,-2,-2, 2, 7,-1,-3,-2,-1,-4],
    [ 0,-3,-3,-3,-1,-2,-2,-3,-3, 3, 1,-2, 1,-1,-2,-2, 0,-3,-1, 4,-3,-2,-1,-4],
    [-2,-1, 3, 4,-3, 0, 1,-1, 0,-3,-4, 0,-3,-3,-2, 0,-1,-4,-3,-3, 4, 1,-1,-4],
    [-1, 0, 0, 1,-3, 3, 4,-2, 0,-3,-3, 1,-1,-3,-1, 0,-1,-3,-2,-2, 1, 4,-1,-4],
    [ 0,-1,-1,-1,-2,-1,-1,-1,-1,-1,-1,-1,-1,-1,-2, 0, 0,-2,-1,-1,-1,-1,-1,-4],
    [-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4, 1],
];

pub struct Blosum62 {
    index: [u8; 256],
}

impl Default for Blosum62 {
    fn default() -> Self {
        let x = BLOSUM_ORDER.iter().position(|&c| c == b'X').unwrap() as u8;
        let mut index = [x; 256];
        for (i, &c) in BLOSUM_ORDER.iter().enumerate() {
            index[c as usize] = i as u8;
            index[c.to_ascii_lowercase() as usize] = i as u8;
        }
        // Selenocysteine / pyrrolysine score like C / K.
        index[b'U' as usize] = index[b'C' as usize];
        index[b'O' as usize] = index[b'K' as usize];
        Blosum62 { index }
    }
}

impl Scoring for Blosum62 {
    fn score(&self, a: u8, b: u8) -> i32 {
        BLOSUM62[self.index[a as usize] as usize][self.index[b as usize] as usize] as i32
    }
}

/// Nucleotides: +5 match, -4 mismatch (T and U match each other).
pub struct NucleicScoring;

impl Scoring for NucleicScoring {
    fn score(&self, a: u8, b: u8) -> i32 {
        let norm = |c: u8| if c == b'T' { b'U' } else { c };
        if norm(a) == norm(b) && a != b'N' {
            5
        } else {
            -4
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Alignment {
    pub score: i32,
    /// Aligned (non-gap) positions as (index in a, index in b), ascending.
    pub pairs: Vec<(usize, usize)>,
}

const NEG: i32 = i32::MIN / 4;
// States: 0 = match, 1 = gap in b (consume a), 2 = gap in a (consume b).
const M: u8 = 0;
const X: u8 = 1;
const Y: u8 = 2;

pub fn needleman_wunsch(
    a: &[u8],
    b: &[u8],
    scoring: &dyn Scoring,
    gaps: GapPenalties,
) -> Alignment {
    let (n, m) = (a.len(), b.len());
    let w = m + 1;
    let idx = |i: usize, j: usize| i * w + j;
    let size = (n + 1) * w;
    let mut s = [vec![NEG; size], vec![NEG; size], vec![NEG; size]];
    // Traceback: previous state for each (state, cell). Row/column 0 never
    // need entries because traceback stops when either index reaches 0.
    let mut tb = [vec![M; size], vec![M; size], vec![M; size]];

    // Leading end gaps are free.
    s[M as usize][idx(0, 0)] = 0;
    for i in 1..=n {
        s[X as usize][idx(i, 0)] = 0;
    }
    for j in 1..=m {
        s[Y as usize][idx(0, j)] = 0;
    }

    let best3 = |v: [i32; 3]| -> (i32, u8) {
        let mut k = 0;
        for i in 1..3 {
            if v[i] > v[k] {
                k = i;
            }
        }
        (v[k], k as u8)
    };

    for i in 1..=n {
        for j in 1..=m {
            let d = idx(i - 1, j - 1);
            let (v, k) = best3([s[0][d], s[1][d], s[2][d]]);
            s[0][idx(i, j)] = v + scoring.score(a[i - 1], b[j - 1]);
            tb[0][idx(i, j)] = k;

            let u = idx(i - 1, j);
            let (v, k) = best3([
                s[0][u] - gaps.open,
                s[1][u] - gaps.extend,
                s[2][u] - gaps.open,
            ]);
            s[1][idx(i, j)] = v;
            tb[1][idx(i, j)] = k;

            let l = idx(i, j - 1);
            let (v, k) = best3([
                s[0][l] - gaps.open,
                s[1][l] - gaps.open,
                s[2][l] - gaps.extend,
            ]);
            s[2][idx(i, j)] = v;
            tb[2][idx(i, j)] = k;
        }
    }

    // Trailing end gaps are free: best cell in the last row or column.
    let mut end = (n, m, M, NEG);
    let mut consider = |i: usize, j: usize| {
        for st in [M, X, Y] {
            let v = s[st as usize][idx(i, j)];
            if v > end.3 {
                end = (i, j, st, v);
            }
        }
    };
    for j in 0..=m {
        consider(n, j);
    }
    for i in 0..=n {
        consider(i, m);
    }

    let (mut i, mut j, mut st, score) = end;
    let mut pairs = Vec::new();
    while i > 0 && j > 0 {
        let prev = tb[st as usize][idx(i, j)];
        match st {
            M => {
                pairs.push((i - 1, j - 1));
                i -= 1;
                j -= 1;
            }
            X => i -= 1,
            _ => j -= 1,
        }
        st = prev;
    }
    pairs.reverse();
    Alignment { score, pairs }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blosum_is_symmetric() {
        for i in 0..24 {
            for j in 0..24 {
                assert_eq!(
                    BLOSUM62[i][j], BLOSUM62[j][i],
                    "{} {}",
                    BLOSUM_ORDER[i] as char, BLOSUM_ORDER[j] as char
                );
            }
        }
        let b = Blosum62::default();
        assert_eq!(b.score(b'W', b'W'), 11);
        assert_eq!(b.score(b'a', b'A'), 4);
        assert_eq!(b.score(b'J', b'A'), 0); // unknown → X
    }

    #[test]
    fn identical_sequences_align_on_the_diagonal() {
        let s = b"MKTAYIAKQRQISFVKSHFSRQ";
        let a = needleman_wunsch(s, s, &Blosum62::default(), GapPenalties::default());
        assert_eq!(a.pairs, (0..s.len()).map(|i| (i, i)).collect::<Vec<_>>());
    }

    #[test]
    fn terminal_overhangs_are_free_and_internal_gap_found() {
        let a = b"GGGGGMKTAYIAKQRQISFVKSHFSRQ";
        let b = b"MKTAYIAKQRWWWQISFVKSHFSRQ";
        let al = needleman_wunsch(a, b, &Blosum62::default(), GapPenalties::default());
        // M of b aligns with M of a (offset 5), and the WWW insertion is skipped.
        assert_eq!(al.pairs[0], (5, 0));
        assert!(al.pairs.contains(&(15, 13)), "{:?}", al.pairs); // Q after the insertion
        assert_eq!(al.pairs.len(), 22);
    }

    #[test]
    fn empty_input() {
        let al = needleman_wunsch(b"", b"ACD", &Blosum62::default(), GapPenalties::default());
        assert!(al.pairs.is_empty());
    }
}
