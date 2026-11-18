//! Tables of values for attributes and scores: CSV / TSV / whitespace
//! text, Rosetta score files (`.sc`), and ChimeraX attribute assignment
//! files (`.defattr`). Matching rows to models and residues is the
//! command's job (`defattr`, `scores` in flexview-cmd).

use std::path::Path;

use crate::IoError;

/// A table with a header row; all cells as text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl Table {
    /// Index of the first header equal (case-insensitive, ignoring `_`,
    /// `-` and spaces) to one of `names`.
    pub fn column(&self, names: &[&str]) -> Option<usize> {
        let norm = |s: &str| {
            s.chars()
                .filter(|c| !matches!(c, '_' | '-' | ' '))
                .collect::<String>()
                .to_ascii_lowercase()
        };
        names.iter().find_map(|n| {
            let n = norm(n);
            self.headers.iter().position(|h| norm(h) == n)
        })
    }

    /// Columns (other than `skip`) whose non-empty cells are all numbers,
    /// with at least one number.
    pub fn numeric_columns(&self, skip: &[usize]) -> Vec<usize> {
        (0..self.headers.len())
            .filter(|c| !skip.contains(c))
            .filter(|&c| {
                let mut any = false;
                let all = self.rows.iter().all(|row| {
                    let cell = row.get(c).map_or("", |s| s.trim());
                    if cell.is_empty() || is_missing(cell) {
                        return true;
                    }
                    any = true;
                    parse_number(cell).is_some()
                });
                all && any
            })
            .collect()
    }
}

/// `NA`, `nan`, `None`, `-`: no value.
fn is_missing(cell: &str) -> bool {
    matches!(
        cell.to_ascii_lowercase().as_str(),
        "na" | "nan" | "none" | "null" | "-" | "n/a"
    )
}

/// A number, or `true`/`false` as 1/0.
pub fn parse_number(cell: &str) -> Option<f32> {
    let cell = cell.trim();
    match cell.to_ascii_lowercase().as_str() {
        "true" => return Some(1.0),
        "false" => return Some(0.0),
        _ => {}
    }
    cell.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// Read a table by extension: `.csv` comma, `.tsv`/`.tab` tab, `.sc`
/// Rosetta score file, anything else comma if the header has one, else
/// tab, else whitespace.
pub fn read_table(path: &Path) -> Result<Table, IoError> {
    let text = std::fs::read_to_string(path)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "sc" => parse_rosetta(&text),
        "csv" => parse_delimited(&text, Some(',')),
        "tsv" | "tab" => parse_delimited(&text, Some('\t')),
        _ => parse_delimited(&text, None),
    }
}

/// Lines that are not empty and not `#` comments.
fn content_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
}

/// Split one CSV line (double quotes may enclose separators).
fn split_csv(line: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == sep && !quoted => out.push(std::mem::take(&mut cell).trim().to_string()),
            c => cell.push(c),
        }
    }
    out.push(cell.trim().to_string());
    out
}

pub fn parse_delimited(text: &str, sep: Option<char>) -> Result<Table, IoError> {
    let mut lines = content_lines(text);
    let header = lines
        .next()
        .ok_or_else(|| IoError::Format("empty table".into()))?;
    let sep = sep.or_else(|| [',', '\t'].into_iter().find(|&c| header.contains(c)));
    let split = |l: &str| match sep {
        Some(c) => split_csv(l, c),
        None => l.split_whitespace().map(str::to_string).collect(),
    };
    let headers = split(header);
    let rows: Vec<Vec<String>> = lines.map(split).collect();
    if rows.is_empty() {
        return Err(IoError::Format("table has a header but no rows".into()));
    }
    Ok(Table { headers, rows })
}

/// Rosetta score files: `SCORE:` lines, the first being the header;
/// `SEQUENCE:` lines and repeated headers are skipped.
pub fn parse_rosetta(text: &str) -> Result<Table, IoError> {
    let mut table = Table::default();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("SCORE:") else {
            continue;
        };
        let cells: Vec<String> = rest.split_whitespace().map(str::to_string).collect();
        if table.headers.is_empty() {
            table.headers = cells;
        } else if cells != table.headers {
            table.rows.push(cells);
        }
    }
    if table.headers.is_empty() {
        return Err(IoError::Format(
            "no SCORE: lines (not a Rosetta score file)".into(),
        ));
    }
    Ok(table)
}

/// What a `.defattr` file assigns to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recipient {
    Atoms,
    Residues,
    Models,
}

/// A ChimeraX attribute assignment file.
#[derive(Clone, Debug, PartialEq)]
pub struct DefAttr {
    pub name: String,
    pub recipient: Recipient,
    /// Atom spec (as written) and value text.
    pub entries: Vec<(String, String)>,
}

/// ChimeraX `.defattr`: header lines `attribute: name`, `recipient:
/// residues`, `match mode: …` (ignored), then one assignment per line,
/// `<tab>spec<tab>value`.
pub fn parse_defattr(text: &str) -> Result<DefAttr, IoError> {
    let mut name = None;
    let mut recipient = Recipient::Atoms;
    let mut entries = Vec::new();
    for line in text.lines().map(|l| l.trim_end_matches('\r')) {
        // Comments start in the first column; specs may start with `#`.
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with(['\t', ' ']) {
            let mut parts = line.split('\t').map(str::trim).filter(|s| !s.is_empty());
            let (Some(spec), Some(value)) = (parts.next(), parts.next()) else {
                let mut ws = line.split_whitespace();
                match (ws.next(), ws.next()) {
                    (Some(a), Some(b)) => entries.push((a.to_string(), b.to_string())),
                    _ => return Err(IoError::Format(format!("bad assignment line \"{line}\""))),
                }
                continue;
            };
            entries.push((spec.to_string(), value.to_string()));
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            return Err(IoError::Format(format!("bad header line \"{line}\"")));
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "attribute" => name = Some(value.trim().to_string()),
            "recipient" => {
                recipient = match value.trim().to_ascii_lowercase().as_str() {
                    "atoms" => Recipient::Atoms,
                    "residues" => Recipient::Residues,
                    "molecules" | "structures" | "models" => Recipient::Models,
                    other => {
                        return Err(IoError::Format(format!("unknown recipient \"{other}\"")));
                    }
                }
            }
            _ => {}
        }
    }
    let name = name.ok_or_else(|| IoError::Format("no \"attribute:\" line".into()))?;
    Ok(DefAttr {
        name,
        recipient,
        entries,
    })
}

/// File name without folders and structure/archive extensions, lower
/// case: the key for matching table rows to models (`runs/d_3.pdb.gz` →
/// `d_3`).
pub fn name_key(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut s = base.to_string();
    loop {
        let lower = s.to_ascii_lowercase();
        let Some(ext) = [
            ".gz", ".pdb", ".ent", ".cif", ".mmcif", ".npz", ".json", ".bcif",
        ]
        .into_iter()
        .find(|e| lower.ends_with(e)) else {
            break;
        };
        s.truncate(s.len() - ext.len());
    }
    s.to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_tsv_and_whitespace() {
        let t = parse_delimited(
            "# scores\nname,iptm,\"note, quoted\"\nd_1.pdb,0.81,ok\nd_2,NA,\"a, b\"\n",
            None,
        )
        .unwrap();
        assert_eq!(t.headers, ["name", "iptm", "note, quoted"]);
        assert_eq!(t.rows[1], ["d_2", "NA", "a, b"]);
        assert_eq!(t.column(&["description", "Name"]), Some(0));
        assert_eq!(t.numeric_columns(&[0]), [1]);
        let w = parse_delimited("chain resi score\nA 10 0.5\nA 11 0.7\n", None).unwrap();
        assert_eq!(w.rows.len(), 2);
        assert_eq!(w.column(&["res_i", "resi"]), Some(1));
        assert!(parse_delimited("a,b\n", None).is_err());
    }

    #[test]
    fn rosetta_score_files() {
        let t = parse_rosetta(
            "SEQUENCE:\nSCORE: total_score dG_separated description\n\
             SCORE: -320.5 -45.2 d_1_0001\nSCORE: total_score dG_separated description\n\
             SCORE: -301.0 -38.0 d_2_0001\n",
        )
        .unwrap();
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.column(&["description"]), Some(2));
        assert_eq!(t.numeric_columns(&[2]), [0, 1]);
    }

    #[test]
    fn defattr_files() {
        let d = parse_defattr(
            "attribute: conservation\nmatch mode: 1-to-1\nrecipient: residues\n\
             \t#1/A:10\t0.5\n\t:11\t0.75\n",
        )
        .unwrap();
        assert_eq!(d.name, "conservation");
        assert_eq!(d.recipient, Recipient::Residues);
        assert_eq!(d.entries[1], (":11".to_string(), "0.75".to_string()));
        assert!(parse_defattr("recipient: residues\n").is_err());
    }

    #[test]
    fn name_keys() {
        assert_eq!(name_key("runs/D_3.pdb.gz"), "d_3");
        assert_eq!(name_key("C:\\x\\fold_a_model_0.cif"), "fold_a_model_0");
        assert_eq!(name_key("d_3_0001"), "d_3_0001");
    }
}
