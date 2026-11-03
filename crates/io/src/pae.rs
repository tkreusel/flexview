//! Predicted aligned error (PAE) JSON from AlphaFold DB (v1–v2
//! `residue1/residue2/distance`, v3+ `predicted_aligned_error`), ColabFold
//! (`pae`) and AlphaFold 3 (`pae` in `*_full_data_*.json`).
//!
//! A small hand-written scanner reads the matrix straight into a `Vec<f32>`:
//! a 3000-residue matrix is 9 million numbers, which as `serde_json::Value`s
//! would take hundreds of MB.

use std::path::Path;

use crate::IoError;

/// Square matrix, row-major: `values[i * n + j]` is the expected error at
/// residue j when aligned on residue i (Å).
#[derive(Clone, Debug, PartialEq)]
pub struct PaeMatrix {
    pub n: usize,
    pub values: Vec<f32>,
}

pub fn read_pae(path: &Path) -> Result<PaeMatrix, IoError> {
    let text = std::fs::read_to_string(path)?;
    parse_pae(&text).map_err(|msg| IoError::Parse { line: 0, msg })
}

pub fn parse_pae(text: &str) -> Result<PaeMatrix, String> {
    for key in ["predicted_aligned_error", "pae"] {
        if let Some(at) = value_of(text, key) {
            let mut s = Scanner {
                b: text.as_bytes(),
                i: at,
            };
            return s.matrix();
        }
    }
    if let (Some(r1), Some(r2), Some(d)) = (
        value_of(text, "residue1"),
        value_of(text, "residue2"),
        value_of(text, "distance"),
    ) {
        let read = |at| {
            Scanner {
                b: text.as_bytes(),
                i: at,
            }
            .numbers()
        };
        let (r1, r2, d) = (read(r1)?, read(r2)?, read(d)?);
        if r1.len() != d.len() || r2.len() != d.len() {
            return Err("residue1, residue2 and distance differ in length".into());
        }
        let n = r1.iter().fold(0.0f32, |a, &b| a.max(b)) as usize;
        let mut values = vec![0.0; n * n];
        for ((&i, &j), &e) in r1.iter().zip(&r2).zip(&d) {
            let (i, j) = (i as usize, j as usize);
            if i == 0 || j == 0 || i > n || j > n {
                return Err(format!("residue number {i} or {j} out of range"));
            }
            values[(i - 1) * n + j - 1] = e;
        }
        return Ok(PaeMatrix { n, values });
    }
    Err(
        "not AlphaFold predicted aligned error data: expected a \"pae\" or \
         \"predicted_aligned_error\" matrix"
            .into(),
    )
}

/// Byte offset of the value of object key `key` (the first occurrence that
/// is followed by `:`).
fn value_of(text: &str, key: &str) -> Option<usize> {
    let quoted = format!("\"{key}\"");
    let mut from = 0;
    while let Some(k) = text[from..].find(&quoted) {
        let end = from + k + quoted.len();
        let rest = text[end..].trim_start();
        if let Some(value) = rest.strip_prefix(':') {
            return Some(text.len() - value.len());
        }
        from = end;
    }
    None
}

struct Scanner<'a> {
    b: &'a [u8],
    i: usize,
}

impl Scanner<'_> {
    fn skip_ws(&mut self) {
        while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn expect(&mut self, c: u8) -> Result<(), String> {
        self.skip_ws();
        if self.b.get(self.i) == Some(&c) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at byte {}", c as char, self.i))
        }
    }

    fn number(&mut self) -> Result<f32, String> {
        self.skip_ws();
        let start = self.i;
        while self.i < self.b.len()
            && matches!(
                self.b[self.i],
                b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'
            )
        {
            self.i += 1;
        }
        std::str::from_utf8(&self.b[start..self.i])
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| format!("expected a number at byte {start}"))
    }

    /// `[x, y, …]`
    fn numbers(&mut self) -> Result<Vec<f32>, String> {
        self.expect(b'[')?;
        let mut out = Vec::new();
        self.skip_ws();
        if self.b.get(self.i) == Some(&b']') {
            self.i += 1;
            return Ok(out);
        }
        loop {
            out.push(self.number()?);
            self.skip_ws();
            match self.b.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(out);
                }
                _ => return Err(format!("expected ',' or ']' at byte {}", self.i)),
            }
        }
    }

    /// `[[…], […], …]`, square.
    fn matrix(&mut self) -> Result<PaeMatrix, String> {
        self.expect(b'[')?;
        let mut values = Vec::new();
        let mut rows = 0;
        loop {
            let row = self.numbers()?;
            if rows == 0 {
                values.reserve(row.len() * row.len());
            }
            values.extend(row);
            rows += 1;
            self.skip_ws();
            match self.b.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b']') => break,
                _ => return Err(format!("expected ',' or ']' at byte {}", self.i)),
            }
        }
        if values.len() != rows * rows {
            return Err(format!(
                "PAE matrix is not square ({rows} rows, {} values)",
                values.len()
            ));
        }
        Ok(PaeMatrix { n: rows, values })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        let afdb = r#"[{"predicted_aligned_error": [[0, 1.5], [2, 0.25]], "max_predicted_aligned_error": 31.75}]"#;
        let m = parse_pae(afdb).unwrap();
        assert_eq!((m.n, m.values.clone()), (2, vec![0.0, 1.5, 2.0, 0.25]));
        let colabfold = r#"{"max_pae": 30.0, "pae": [[1,2],[3,4]], "plddt": [90, 80]}"#;
        assert_eq!(
            parse_pae(colabfold).unwrap().values,
            vec![1.0, 2.0, 3.0, 4.0]
        );
        let old = r#"[{"residue1":[1,1,2,2],"residue2":[1,2,1,2],"distance":[0,5,6,0]}]"#;
        assert_eq!(parse_pae(old).unwrap().values, vec![0.0, 5.0, 6.0, 0.0]);
        assert!(parse_pae(r#"{"pae": [[1,2],[3]]}"#).is_err());
        assert!(parse_pae(r#"{"plddt": [1]}"#).is_err());
        // "pae" only as a value, not a key.
        assert!(parse_pae(r#"{"name": "pae", "x": 1}"#).is_err());
    }
}
