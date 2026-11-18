//! defattr, scores, key: per-residue attributes and per-model scores from
//! files, and the color key.
//!
//! Files: ChimeraX `.defattr`; tables (`.csv`, `.tsv`, Rosetta `.sc`,
//! whitespace text) with a model-name column (scores) or a residue column
//! (residue attributes, optionally per model and chain); `.npz` arrays of
//! one value per polymer residue (attributes) or scalars (scores);
//! confidence `.json` from structure predictors (scalar fields → scores).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use flexview_core::atomspec::{Spec, parse as parse_spec};
use flexview_core::attributes::KeyPosition;
use flexview_core::{ModelId, Scene};
use flexview_io::tables::{self, Recipient, Table, name_key, parse_number};
use rayon::prelude::*;

use super::{id_list, plural, resolve};
use crate::args::{Args, parse_bool};
use crate::{CmdError, Session};

/// Columns that name the model a row is about.
const MODEL_COLUMNS: &[&str] = &[
    "model",
    "name",
    "description",
    "design",
    "design_name",
    "file",
    "filename",
    "path",
    "tag",
    "pdb",
    "structure",
    "seq_name",
    "id",
];
/// Columns that give the residue number (with an optional insertion code).
const RESIDUE_COLUMNS: &[&str] = &[
    "residue",
    "res",
    "resnum",
    "residue_number",
    "resi",
    "resid",
    "resseq",
    "position",
    "pos",
    "seqpos",
    "residue_index",
];
const CHAIN_COLUMNS: &[&str] = &["chain", "chain_id", "chainid", "chain_name"];
/// DesignData arrays that are structure, not attributes.
const NPZ_STRUCTURE: &[&str] = &[
    "atom_positions",
    "atom_mask",
    "aa",
    "aa_profile",
    "mask",
    "residue_index",
    "chain_index",
    "batch_index",
    "tie_index",
];

/// `defattr file [spec] [attrName name] [columns a,b]`: assign residue
/// attributes or model scores from a file to the specified models (all
/// structures without a spec).
pub fn defattr(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let file = a
        .take()
        .ok_or_else(|| CmdError::Usage("no file given".into()))?;
    let spec = a.spec()?;
    let kw = a.keywords(&["attrName", "columns"])?;
    let columns: Option<Vec<String>> = kw
        .str("columns")
        .map(|c| c.split(',').map(|x| x.trim().to_string()).collect());
    let path = s.resolve_path(&file);
    load(
        s,
        &path,
        spec.as_ref(),
        kw.str("attrName"),
        columns.as_deref(),
    )
}

/// Structure models of a spec (all structures without one).
fn targets(s: &Session, spec: Option<&Spec>) -> Result<Vec<ModelId>, CmdError> {
    let ids: Vec<ModelId> = resolve(s, spec)
        .models()
        .into_iter()
        .filter(|id| s.scene.get(*id).is_some_and(|m| m.volume.is_none()))
        .collect();
    if ids.is_empty() {
        return Err(CmdError::Failed("no structures specified (or open)".into()));
    }
    Ok(ids)
}

/// Load attributes or scores from `path` by its extension.
pub(crate) fn load(
    s: &mut Session,
    path: &Path,
    spec: Option<&Spec>,
    attr_name: Option<&str>,
    columns: Option<&[String]>,
) -> Result<(), CmdError> {
    if !path.is_file() {
        return Err(CmdError::Failed(format!(
            "no such file: {}",
            path.display()
        )));
    }
    let ids = targets(s, spec)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let fail = |e: flexview_io::IoError| CmdError::Failed(format!("{}: {e}", path.display()));
    match ext.as_str() {
        "defattr" => {
            let text = std::fs::read_to_string(path).map_err(|e| fail(e.into()))?;
            let d = tables::parse_defattr(&text).map_err(fail)?;
            apply_defattr(s, &d, &ids, attr_name)
        }
        "npz" => {
            let bytes = std::fs::read(path).map_err(|e| fail(e.into()))?;
            let npz = flexview_io::npz::Npz::new(bytes).map_err(fail)?;
            apply_npz(s, &npz, &ids)
        }
        "json" => {
            let text = std::fs::read_to_string(path).map_err(|e| fail(e.into()))?;
            let scores = confidence_scores(&text).ok_or_else(|| {
                CmdError::Failed(format!("{}: not a JSON object", path.display()))
            })?;
            if scores.is_empty() {
                return Err(CmdError::Failed(format!(
                    "{}: no numeric fields",
                    path.display()
                )));
            }
            let names: Vec<String> = scores.iter().map(|(n, _)| n.clone()).collect();
            for &id in &ids {
                if let Some(m) = s.scene.get_mut(id) {
                    m.scores.extend(scores.iter().cloned());
                }
            }
            s.log.info(format!(
                "Read scores {} for {}",
                names.join(", "),
                id_list(&ids)
            ));
            Ok(())
        }
        _ => {
            let t = tables::read_table(path).map_err(fail)?;
            apply_table(s, &t, &ids, attr_name, columns)
        }
    }
}

/// Keys a model can be found by in a table: its name and its file name.
fn model_keys(s: &Scene, id: ModelId) -> Vec<String> {
    let Some(m) = s.get(id) else {
        return Vec::new();
    };
    let mut keys = vec![name_key(&m.structure.name)];
    if let Some(src) = &m.source {
        if let Some(f) = src.path.file_name() {
            keys.push(name_key(&f.to_string_lossy()));
        }
    }
    keys.dedup();
    keys
}

/// Rows of a table for a model: its name, or its name plus a Rosetta
/// `_0001` suffix.
fn rows_for<'a>(index: &'a HashMap<String, Vec<usize>>, keys: &[String]) -> Option<&'a [usize]> {
    for k in keys {
        if let Some(rows) = index.get(k) {
            return Some(rows);
        }
    }
    for k in keys {
        if let Some((_, rows)) = index.iter().find(|(row, _)| {
            row.strip_prefix(k.as_str())
                .and_then(|r| r.strip_prefix('_'))
                .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
        }) {
            return Some(rows);
        }
    }
    None
}

/// Residues by (number, insertion code), with their chain IDs.
fn residue_index(st: &flexview_core::Structure) -> HashMap<(i32, u8), Vec<(String, usize)>> {
    let mut map: HashMap<(i32, u8), Vec<(String, usize)>> = HashMap::new();
    for r in 0..st.residues.len() {
        let chain = st.chains.id[st.residues.chain[r] as usize]
            .as_str()
            .trim()
            .to_string();
        map.entry((
            st.residues.number[r],
            st.residues.insertion[r].to_ascii_uppercase(),
        ))
        .or_default()
        .push((chain, r));
    }
    map
}

/// `52`, `52A`, `-3` → number and insertion code.
fn parse_res(cell: &str) -> Option<(i32, u8)> {
    let cell = cell.trim();
    let (num, ins) = match cell.as_bytes().last() {
        Some(c) if c.is_ascii_alphabetic() => (&cell[..cell.len() - 1], c.to_ascii_uppercase()),
        _ => (cell, b' '),
    };
    Some((num.parse().ok()?, ins))
}

fn apply_table(
    s: &mut Session,
    t: &Table,
    ids: &[ModelId],
    attr_name: Option<&str>,
    columns: Option<&[String]>,
) -> Result<(), CmdError> {
    let model_col = t.column(MODEL_COLUMNS);
    let res_col = t.column(RESIDUE_COLUMNS);
    let chain_col = t.column(CHAIN_COLUMNS);
    let skip: Vec<usize> = [model_col, res_col, chain_col]
        .into_iter()
        .flatten()
        .collect();
    let mut value_cols = t.numeric_columns(&skip);
    if let Some(cols) = columns {
        let mut chosen = Vec::new();
        for c in cols {
            let i = t
                .headers
                .iter()
                .position(|h| h.eq_ignore_ascii_case(c))
                .ok_or_else(|| CmdError::Failed(format!("no column \"{c}\"")))?;
            if !value_cols.contains(&i) {
                return Err(CmdError::Failed(format!("column \"{c}\" is not numeric")));
            }
            chosen.push(i);
        }
        value_cols = chosen;
    }
    if value_cols.is_empty() {
        return Err(CmdError::Failed("the table has no numeric columns".into()));
    }
    if attr_name.is_some() && value_cols.len() > 1 {
        return Err(CmdError::Usage(
            "attrName needs a single value column (use columns)".into(),
        ));
    }
    let names: Vec<String> = value_cols
        .iter()
        .map(|&c| attr_name.map_or_else(|| t.headers[c].clone(), str::to_string))
        .collect();
    let cell = |row: usize, col: usize| t.rows[row].get(col).map_or("", |c| c.trim());
    let mut index: HashMap<String, Vec<usize>> = HashMap::new();
    if let Some(mc) = model_col {
        for row in 0..t.rows.len() {
            index.entry(name_key(cell(row, mc))).or_default().push(row);
        }
    }

    match (res_col, model_col) {
        (Some(rc), _) => {
            // Residue attributes, per model (by name) or for all targets.
            let (mut models, mut residues) = (0, 0);
            for &id in ids {
                let rows: Vec<usize> = match model_col {
                    Some(_) => match rows_for(&index, &model_keys(&s.scene, id)) {
                        Some(r) => r.to_vec(),
                        None => continue,
                    },
                    None => (0..t.rows.len()).collect(),
                };
                let Some(m) = s.scene.get_mut(id) else {
                    continue;
                };
                let st = &mut m.structure;
                let lookup = residue_index(st);
                let n = st.residues.len();
                let mut assigned = vec![false; n];
                for (k, &col) in value_cols.iter().enumerate() {
                    let values = st
                        .residue_attrs
                        .entry(names[k].clone())
                        .or_insert_with(|| vec![f32::NAN; n]);
                    for &row in &rows {
                        let (Some((num, ins)), Some(v)) =
                            (parse_res(cell(row, rc)), parse_number(cell(row, col)))
                        else {
                            continue;
                        };
                        let chain = chain_col.map(|c| cell(row, c));
                        for (ch, r) in lookup.get(&(num, ins)).into_iter().flatten() {
                            if chain.is_none_or(|c| c == ch) {
                                values[*r] = v;
                                assigned[*r] = true;
                            }
                        }
                    }
                }
                let count = assigned.iter().filter(|&&b| b).count();
                if count > 0 {
                    models += 1;
                    residues += count;
                } else {
                    for name in &names {
                        if st.residue_attrs[name].iter().all(|v| v.is_nan()) {
                            st.residue_attrs.remove(name);
                        }
                    }
                }
            }
            if residues == 0 {
                return Err(CmdError::Failed(
                    "no table row matched a residue of the specified models".into(),
                ));
            }
            s.log.info(format!(
                "Assigned residue attribute{} {} to {} of {}",
                if names.len() == 1 { "" } else { "s" },
                names.join(", "),
                plural(residues, "residue"),
                plural(models, "model")
            ));
            Ok(())
        }
        (None, Some(_)) => {
            // Model scores, one row per model.
            let mut matched = 0;
            let mut used = vec![false; t.rows.len()];
            for &id in ids {
                let Some(rows) = rows_for(&index, &model_keys(&s.scene, id)) else {
                    continue;
                };
                let row = rows[0];
                for &r in rows {
                    used[r] = true;
                }
                let Some(m) = s.scene.get_mut(id) else {
                    continue;
                };
                for (k, &col) in value_cols.iter().enumerate() {
                    if let Some(v) = parse_number(cell(row, col)) {
                        m.scores.insert(names[k].clone(), v);
                    }
                }
                matched += 1;
            }
            if matched == 0 {
                return Err(CmdError::Failed(format!(
                    "no table row names a specified model (column \"{}\")",
                    t.headers[model_col.expect("model column")]
                )));
            }
            let unused = used.iter().filter(|&&u| !u).count();
            let mut line = format!(
                "Read scores {} for {matched} of {}",
                names.join(", "),
                plural(ids.len(), "model")
            );
            if unused > 0 {
                line.push_str(&format!(
                    " ({} matched no open model)",
                    plural(unused, "row")
                ));
            }
            s.log.info(line);
            Ok(())
        }
        (None, None) => Err(CmdError::Failed(
            "the table needs a column naming the model (name, description, model, file, …) \
             or the residue (residue, resnum, position, …)"
                .into(),
        )),
    }
}

/// ChimeraX `.defattr`: each line's spec within the specified models.
fn apply_defattr(
    s: &mut Session,
    d: &tables::DefAttr,
    ids: &[ModelId],
    attr_name: Option<&str>,
) -> Result<(), CmdError> {
    let name = attr_name.unwrap_or(&d.name).to_string();
    let mut residues = 0;
    let mut models_set = 0;
    let mut values: HashMap<ModelId, Vec<f32>> = HashMap::new();
    for (spec_text, value_text) in &d.entries {
        let value = parse_number(value_text.trim_matches('"')).ok_or_else(|| {
            CmdError::Failed(format!(
                "\"{value_text}\" is not a number (only numeric attributes are supported)"
            ))
        })?;
        let spec = parse_spec(spec_text)?;
        let sel = spec.resolve(&s.scene);
        for &id in ids {
            let Some(mask) = sel.mask(id) else { continue };
            let Some(m) = s.scene.get_mut(id) else {
                continue;
            };
            if d.recipient == Recipient::Models {
                m.scores.insert(name.clone(), value);
                models_set += 1;
                continue;
            }
            let st = &m.structure;
            let v = values.entry(id).or_insert_with(|| {
                st.residue_attrs
                    .get(&name)
                    .cloned()
                    .unwrap_or_else(|| vec![f32::NAN; st.residues.len()])
            });
            for (r, slot) in v.iter_mut().enumerate() {
                if st.residues.atoms(r).any(|a| mask[a]) {
                    *slot = value;
                    residues += 1;
                }
            }
        }
    }
    for (id, v) in values {
        if let Some(m) = s.scene.get_mut(id) {
            m.structure.residue_attrs.insert(name.clone(), v);
        }
    }
    if d.recipient == Recipient::Models {
        s.log.info(format!(
            "Assigned model attribute {name} to {}",
            plural(models_set, "model")
        ));
    } else {
        if residues == 0 {
            return Err(CmdError::Failed(format!(
                "no assignment of {name} matched the specified models"
            )));
        }
        s.log.info(format!(
            "Assigned residue attribute {name} to {}",
            plural(residues, "residue")
        ));
    }
    Ok(())
}

/// NPZ arrays: one value per polymer residue → residue attribute (a 2-D
/// array with one row per specified model assigns row i to model i);
/// scalars → scores.
fn apply_npz(
    s: &mut Session,
    npz: &flexview_io::npz::Npz,
    ids: &[ModelId],
) -> Result<(), CmdError> {
    let mut attrs = Vec::new();
    let mut scores = Vec::new();
    let names: Vec<String> = npz.names().map(str::to_string).collect();
    for name in names {
        if NPZ_STRUCTURE.contains(&name.as_str()) {
            continue;
        }
        let Ok(Some(array)) = npz.array(&name) else {
            continue;
        };
        let values = array.to_f32();
        match array.shape.as_slice() {
            [] | [1] if !values.is_empty() => {
                for &id in ids {
                    if let Some(m) = s.scene.get_mut(id) {
                        m.scores.insert(name.clone(), values[0]);
                    }
                }
                scores.push(name);
            }
            [n] => {
                if assign_polymer(s, ids, &name, |_| Some(&values[..]), *n) > 0 {
                    attrs.push(name);
                }
            }
            [b, n] if *b == ids.len() && *b > 1 => {
                let rows: Vec<&[f32]> = values.chunks(*n).collect();
                if assign_polymer(s, ids, &name, |i| rows.get(i).copied(), *n) > 0 {
                    attrs.push(name);
                }
            }
            _ => {}
        }
    }
    if attrs.is_empty() && scores.is_empty() {
        return Err(CmdError::Failed(
            "no arrays with one value per polymer residue of the specified models, \
             and no scalars"
                .into(),
        ));
    }
    let mut parts = Vec::new();
    if !attrs.is_empty() {
        parts.push(format!("residue attributes {}", attrs.join(", ")));
    }
    if !scores.is_empty() {
        parts.push(format!("scores {}", scores.join(", ")));
    }
    s.log.info(format!(
        "Assigned {} to {}",
        parts.join(" and "),
        id_list(ids)
    ));
    Ok(())
}

/// Values in polymer-residue order for model `i` of `ids`, where the
/// count matches. Returns the number of models assigned.
fn assign_polymer<'a>(
    s: &mut Session,
    ids: &[ModelId],
    name: &str,
    row: impl Fn(usize) -> Option<&'a [f32]>,
    n: usize,
) -> usize {
    let mut count = 0;
    for (i, &id) in ids.iter().enumerate() {
        let Some(values) = row(i) else { continue };
        let Some(m) = s.scene.get_mut(id) else {
            continue;
        };
        let st = &mut m.structure;
        let polymer: Vec<usize> = (0..st.residues.len())
            .filter(|&r| st.residues.kind[r].is_polymer())
            .collect();
        if polymer.len() != n {
            continue;
        }
        let mut v = vec![f32::NAN; st.residues.len()];
        for (k, &r) in polymer.iter().enumerate() {
            v[r] = values[k];
        }
        st.residue_attrs.insert(name.to_string(), v);
        count += 1;
    }
    count
}

/// Score name and value pairs.
type Scores = Vec<(String, f32)>;

/// Top-level numeric (and boolean) fields of a confidence JSON:
/// `iptm`, `ptm`, `ranking_score`, `max_pae`, `confidence_score`, …
pub(crate) fn confidence_scores(text: &str) -> Option<Vec<(String, f32)>> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let obj = v.as_object()?;
    Some(
        obj.iter()
            .filter_map(|(k, v)| {
                let x = match v {
                    serde_json::Value::Number(n) => n.as_f64()?,
                    serde_json::Value::Bool(b) => f64::from(u8::from(*b)),
                    _ => return None,
                };
                Some((k.clone(), x as f32))
            })
            .collect(),
    )
}

/// Confidence files predictors write next to a model: AlphaFold Server
/// `fold_x_model_0.cif` → `fold_x_summary_confidences_0.json`, AlphaFold 3
/// `x_model.cif` → `x_summary_confidences.json`, Boltz `x_model_0.cif` →
/// `confidence_x_model_0.json`, ColabFold `…_unrelaxed_rank_001_….pdb` →
/// `…_scores_rank_001_….json`.
pub(crate) fn guess_confidence_file(structure: &Path) -> Option<PathBuf> {
    let dir = structure.parent()?;
    let mut stem = structure.file_name()?.to_str()?.to_string();
    if let Some(s) = stem.strip_suffix(".gz") {
        stem = s.to_string();
    }
    let stem = stem
        .rsplit_once('.')
        .map_or(stem.clone(), |(s, _)| s.to_string());
    let replace_last = |from: &str, to: &str| -> Option<String> {
        let at = stem.rfind(from)?;
        Some(format!("{}{to}{}", &stem[..at], &stem[at + from.len()..]))
    };
    [
        replace_last("_model_", "_summary_confidences_"),
        stem.strip_suffix("_model")
            .map(|s| format!("{s}_summary_confidences")),
        Some(format!("confidence_{stem}")),
        replace_last("_unrelaxed_", "_scores_"),
        replace_last("_relaxed_", "_scores_"),
    ]
    .into_iter()
    .flatten()
    .map(|c| dir.join(format!("{c}.json")))
    .find(|p| p.is_file())
}

/// `scores [spec] [file path] [columns a,b]`: model scores from a table
/// (or `.json`), or without `file` from the confidence files next to each
/// model (AlphaFold 3 / Server, Boltz, ColabFold).
pub fn scores(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let spec = a.spec()?;
    let kw = a.keywords(&["file", "columns"])?;
    if let Some(file) = kw.str("file") {
        let columns: Option<Vec<String>> = kw
            .str("columns")
            .map(|c| c.split(',').map(|x| x.trim().to_string()).collect());
        let path = s.resolve_path(file);
        return load(s, &path, spec.as_ref(), None, columns.as_deref());
    }
    let ids = targets(s, spec.as_ref())?;
    let work: Vec<(ModelId, PathBuf)> = ids
        .iter()
        .filter_map(|&id| {
            let src = s.scene.get(id)?.source.as_ref()?;
            Some((id, guess_confidence_file(&src.path)?))
        })
        .collect();
    if work.is_empty() {
        return Err(CmdError::Failed(
            "no confidence files found next to the model files (AlphaFold 3 / Server \
             *_summary_confidences*.json, Boltz confidence_*.json, ColabFold *_scores_*.json); \
             for a table use scores file path"
                .into(),
        ));
    }
    let read: Vec<(ModelId, Option<Scores>)> = work
        .par_iter()
        .map(|(id, p)| {
            (
                *id,
                std::fs::read_to_string(p)
                    .ok()
                    .and_then(|t| confidence_scores(&t)),
            )
        })
        .collect();
    let mut names: Vec<String> = Vec::new();
    let mut count = 0;
    for (id, scores) in read {
        let Some(scores) = scores else { continue };
        let Some(m) = s.scene.get_mut(id) else {
            continue;
        };
        for (k, v) in scores {
            if !names.contains(&k) {
                names.push(k.clone());
            }
            m.scores.insert(k, v);
        }
        count += 1;
    }
    s.log.info(format!(
        "Read scores {} for {count} of {}",
        names.join(", "),
        plural(ids.len(), "model")
    ));
    Ok(())
}

/// `key [true|false] [title text] [position bottomRight|bottomLeft|
/// topRight|topLeft]`: show or hide the color key of the last palette
/// coloring (`color bfactor`, `color byattribute`, …); `~key` hides it.
pub fn key(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let show = match a.peek() {
        Some(t) if parse_bool(t).is_ok() => Some(parse_bool(&a.take().expect("peeked"))?),
        _ => None,
    };
    let kw = a.keywords(&["title", "position"])?;
    let position = kw
        .str("position")
        .map(|p| {
            KeyPosition::parse(p).ok_or_else(|| {
                CmdError::Usage(format!(
                    "unknown position \"{p}\" (bottomRight, bottomLeft, topRight, topLeft)"
                ))
            })
        })
        .transpose()?;
    let Some(k) = s.scene.color_key.as_mut() else {
        return Err(CmdError::Failed(
            "no palette coloring to make a key for (color bfactor, color byattribute)".into(),
        ));
    };
    k.shown = show.unwrap_or(true);
    if let Some(t) = kw.str("title") {
        k.title = t.to_string();
    }
    if let Some(p) = position {
        k.position = p;
    }
    Ok(())
}

pub fn unkey(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    a.finish()?;
    if let Some(k) = s.scene.color_key.as_mut() {
        k.shown = false;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confidence_files_next_to_models() {
        let dir = std::env::temp_dir().join(format!("fv_conf_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let touch = |n: &str| std::fs::write(dir.join(n), "{}").unwrap();
        touch("fold_a_summary_confidences_0.json");
        touch("b_summary_confidences.json");
        touch("confidence_c_model_0.json");
        let g = |n: &str| {
            guess_confidence_file(&dir.join(n)).map(|p| p.file_name().unwrap().to_owned())
        };
        assert_eq!(
            g("fold_a_model_0.cif").unwrap(),
            "fold_a_summary_confidences_0.json"
        );
        assert_eq!(g("b_model.cif").unwrap(), "b_summary_confidences.json");
        assert_eq!(g("c_model_0.cif").unwrap(), "confidence_c_model_0.json");
        assert!(g("other.pdb").is_none());
        std::fs::remove_dir_all(&dir).ok();
        let v = confidence_scores(r#"{"iptm": 0.8, "has_clash": true, "pae": [[1, 2]]}"#).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(parse_res("52a"), Some((52, b'A')));
        assert_eq!(parse_res("-3"), Some((-3, b' ')));
    }
}
