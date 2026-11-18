//! alphafold pae

use std::path::{Path, PathBuf};
use std::sync::Arc;

use flexview_core::pae::{Pae, PaeRow, domains};
use flexview_core::{ModelId, Rgba};
use rayon::prelude::*;

use super::{require_models, resolve};
use crate::args::{Args, parse_bool};
use crate::{CmdError, Effect, Session};

/// Domain colors (cycled); rows outside domains are light gray. ChimeraX
/// uses random colors, which can be hard to tell apart.
const DOMAIN_COLORS: [Rgba; 12] = [
    [70, 130, 230, 255],
    [235, 120, 50, 255],
    [70, 180, 90, 255],
    [215, 70, 90, 255],
    [150, 100, 210, 255],
    [230, 190, 50, 255],
    [60, 190, 190, 255],
    [225, 110, 180, 255],
    [140, 100, 60, 255],
    [120, 160, 40, 255],
    [40, 90, 150, 255],
    [180, 40, 140, 255],
];
const OTHER: Rgba = [211, 211, 211, 255];

/// `alphafold pae [spec] [file path] [plot t|f] [colorDomains t|f]
/// [minSize 10] [connectMaxPae 5] [cluster 0.5]`
pub fn alphafold(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if !a.eat("pae") {
        return Err(CmdError::Usage("expected \"pae\"".into()));
    }
    let spec = a.spec()?;
    let kw = a.keywords(&[
        "file",
        "plot",
        "colorDomains",
        "minSize",
        "connectMaxPae",
        "cluster",
    ])?;
    let ids = require_models(&resolve(s, spec.as_ref()))?;
    let file = kw.str("file").map(|f| s.resolve_path(f));
    let color = kw
        .str("colorDomains")
        .map(parse_bool)
        .transpose()?
        .unwrap_or(false);
    let plot = kw
        .str("plot")
        .map(parse_bool)
        .transpose()?
        .unwrap_or(!color);
    let min_size: usize = kw.parse("minSize")?.unwrap_or(10);
    let max_pae: f32 = kw.parse("connectMaxPae")?.unwrap_or(5.0);
    let cluster: f32 = kw.parse("cluster")?.unwrap_or(0.5);
    if file.is_some() && ids.len() > 1 {
        return Err(CmdError::Usage(
            "a PAE file can be given for one model only".into(),
        ));
    }

    load(s, &ids, file.as_deref())?;
    if color {
        color_domains(s, &ids, max_pae, cluster, min_size);
    }
    if plot {
        s.effects.push(Effect::PaePlot(ids[0]));
    }
    Ok(())
}

/// A PAE file read for a model: path, whether it was downloaded, matrix.
type Loaded = (PathBuf, bool, flexview_io::pae::PaeMatrix);

/// Give each model PAE data: from `file`, else keep what it has, else a
/// file next to its structure file, else AlphaFold DB for fetched models.
fn load(s: &mut Session, ids: &[ModelId], file: Option<&Path>) -> Result<(), CmdError> {
    enum Plan {
        Have,
        Read(PathBuf),
        Fetch(String),
    }
    let mut plans = Vec::with_capacity(ids.len());
    for &id in ids {
        let m = s.scene.get(id).expect("resolved model");
        let plan = if let Some(f) = file {
            Plan::Read(f.to_path_buf())
        } else if m.pae.is_some() {
            Plan::Have
        } else if let Some(f) = m.source.as_ref().and_then(|src| guess_pae_file(&src.path)) {
            Plan::Read(f)
        } else if let Some(uniprot) = afdb_id(m) {
            Plan::Fetch(uniprot)
        } else {
            return Err(CmdError::Failed(format!(
                "No predicted aligned error (PAE) data opened for structure {id}; give it \
                 with file, or put the JSON next to the model file"
            )));
        };
        plans.push(plan);
    }
    let cache = s.fetch_cache.clone();
    // Read (or download) all files in parallel.
    let read: Vec<Result<Option<Loaded>, String>> = plans
        .par_iter()
        .map(|plan| {
            let (path, fetched) = match plan {
                Plan::Have => return Ok(None),
                Plan::Read(p) => (p.clone(), false),
                Plan::Fetch(id) => flexview_io::fetch::fetch_afdb_pae(id, &cache)
                    .map_err(|e| format!("AlphaFold DB PAE for {id}: {e}"))?,
            };
            let m = flexview_io::pae::read_pae(&path)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(Some((path, fetched, m)))
        })
        .collect();
    let detail = ids.len() <= 10;
    let mut loaded = 0;
    for (&id, result) in ids.iter().zip(read) {
        let Some((path, fetched, matrix)) = result.map_err(CmdError::Failed)? else {
            continue;
        };
        let m = s.scene.get(id).expect("resolved model");
        let pae = Pae::new(matrix.n, matrix.values, &m.structure, Some(path.clone()))
            .map_err(CmdError::Failed)?;
        if fetched {
            s.log
                .info(format!("Fetched {} from AlphaFold DB", file_name(&path)));
        }
        if detail {
            s.log.info(format!(
                "Opened PAE {} for {id} ({n}×{n})",
                file_name(&path),
                n = pae.n
            ));
        }
        set_pae(s, id, pae);
        loaded += 1;
    }
    if !detail && loaded > 0 {
        s.log.info(format!("Opened PAE for {loaded} models"));
    }
    interface_scores(s, ids, detail);
    Ok(())
}

/// Attach PAE without bumping the model revision (display is unchanged).
pub(crate) fn set_pae(s: &mut Session, id: ModelId, pae: Pae) {
    s.scene.set_pae(id, Some(Arc::new(pae)));
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into())
}

/// UniProt ID of a model fetched from AlphaFold DB (`AF-P69905-F1-…`).
fn afdb_id(m: &flexview_core::Model) -> Option<String> {
    let from_file = m.source.as_ref().and_then(|src| {
        let name = src.path.file_name()?.to_str()?;
        let rest = name.strip_prefix("AF-")?;
        Some(rest[..rest.find("-F")?].to_string())
    });
    from_file.or_else(|| {
        m.structure
            .name
            .strip_prefix("AlphaFold ")
            .map(str::to_string)
    })
}

/// The PAE JSON that predictors write next to a model:
/// ColabFold `x_unrelaxed_rank_001_….pdb` → `x_scores_rank_001_….json`,
/// AlphaFold DB `AF-…-model_v4.cif` → `AF-…-predicted_aligned_error_v4.json`,
/// AlphaFold Server `fold_x_model_0.cif` → `fold_x_full_data_0.json`,
/// AlphaFold 3 `x_model.cif` → `x_confidences.json`, or `x.json`.
pub(crate) fn guess_pae_file(structure: &Path) -> Option<PathBuf> {
    let dir = structure.parent()?;
    let mut stem = structure.file_name()?.to_str()?.to_string();
    if let Some(s) = stem.strip_suffix(".gz") {
        stem = s.to_string();
    }
    let stem = match stem.rsplit_once('.') {
        Some((s, _)) => s.to_string(),
        None => stem,
    };
    let replace_last = |from: &str, to: &str| -> Option<String> {
        let at = stem.rfind(from)?;
        Some(format!("{}{to}{}", &stem[..at], &stem[at + from.len()..]))
    };
    let candidates = [
        replace_last("_unrelaxed_", "_scores_"),
        replace_last("_relaxed_", "_scores_"),
        replace_last("-model_", "-predicted_aligned_error_"),
        replace_last("_model_", "_full_data_"),
        stem.strip_suffix("_model")
            .map(|s| format!("{s}_confidences")),
        (stem == "model").then(|| "confidences".to_string()),
        Some(stem.clone()),
    ];
    candidates
        .into_iter()
        .flatten()
        .map(|c| dir.join(format!("{c}.json")))
        .find(|p| p.is_file())
}

/// Color each model's PAE domains (residues outside domains light gray).
fn color_domains(s: &mut Session, ids: &[ModelId], max_pae: f32, cluster: f32, min_size: usize) {
    let work: Vec<(ModelId, Arc<Pae>)> = ids
        .iter()
        .filter_map(|&id| Some((id, s.scene.get(id)?.pae.clone()?)))
        .collect();
    let clusters: Vec<Vec<Vec<usize>>> = work
        .par_iter()
        .map(|(_, pae)| domains(pae, max_pae, cluster, min_size))
        .collect();
    for ((id, pae), domains) in work.iter().zip(clusters) {
        let mut row_color = vec![OTHER; pae.n];
        for (k, d) in domains.iter().enumerate() {
            for &row in d {
                row_color[row] = DOMAIN_COLORS[k % DOMAIN_COLORS.len()];
            }
        }
        let Some(m) = s.scene.get_mut(*id) else {
            continue;
        };
        let st = &mut m.structure;
        for (row, &c) in pae.rows.iter().zip(&row_color) {
            match *row {
                PaeRow::Residue(r) => {
                    let r = r as usize;
                    st.display.ribbon_color[r] = c;
                    for a in st.residues.atoms(r) {
                        st.display.atom_color[a] = c;
                    }
                }
                PaeRow::Atom(a) => st.display.atom_color[a as usize] = c,
            }
        }
        if ids.len() <= 10 {
            s.log.info(format!(
                "{id}: {} PAE domain{} of at least {min_size} residues",
                domains.len(),
                if domains.len() == 1 { "" } else { "s" }
            ));
        }
    }
}

/// Interface scores from PAE (`ipae`, `ipae_min`, `ipsae`, `iplddt`) as
/// model scores of the multi-chain models among `ids`, in parallel.
fn interface_scores(s: &mut Session, ids: &[ModelId], detail: bool) {
    let work: Vec<(ModelId, Vec<(&'static str, f32)>)> = ids
        .par_iter()
        .filter_map(|&id| {
            let m = s.scene.get(id)?;
            let pae = m.pae.as_ref()?;
            let scores = flexview_core::pae::interface_scores(pae, &m.structure);
            (!scores.is_empty()).then_some((id, scores))
        })
        .collect();
    if work.is_empty() {
        return;
    }
    let mut lines = Vec::new();
    for (id, scores) in &work {
        if let Some(m) = s.scene.get_mut(*id) {
            for (k, v) in scores {
                m.scores.insert(k.to_string(), *v);
            }
        }
        let text: Vec<String> = scores
            .iter()
            .map(|(k, v)| format!("{k} {}", flexview_core::attributes::fmt_value(*v)))
            .collect();
        lines.push(format!("{id}: {}", text.join(", ")));
    }
    if detail {
        s.log
            .info(format!("Interface scores from PAE\n{}", lines.join("\n")));
    } else {
        s.log.info(format!(
            "Interface scores from PAE (ipae, ipae_min, ipsae, iplddt) for {} models",
            work.len()
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pae_file_names() {
        let dir = std::env::temp_dir().join(format!("flexview-pae-guess-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pairs = [
            (
                "x_unrelaxed_rank_001_alphafold2_ptm_model_3_seed_000.pdb",
                "x_scores_rank_001_alphafold2_ptm_model_3_seed_000.json",
            ),
            (
                "AF-P1-F1-model_v4.cif",
                "AF-P1-F1-predicted_aligned_error_v4.json",
            ),
            ("fold_y_model_0.cif", "fold_y_full_data_0.json"),
            ("z_model.cif.gz", "z_confidences.json"),
            ("design_7.pdb", "design_7.json"),
        ];
        for (structure, json) in pairs {
            std::fs::write(dir.join(json), "{}").unwrap();
            assert_eq!(
                guess_pae_file(&dir.join(structure)),
                Some(dir.join(json)),
                "{structure}"
            );
        }
        assert_eq!(guess_pae_file(&dir.join("other.pdb")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
