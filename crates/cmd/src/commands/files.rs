//! open, close, save, cd

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use std::collections::HashMap;

use flexview_core::ModelSource;
use flexview_io::fetch::{Source, fetch, parse_source};
use flexview_io::{Format, read_many};
use rayon::prelude::*;

use super::{id_list, plural, require_models, resolve};
use crate::args::{Args, parse_bool};
use crate::{CmdError, ImageRequest, Session, SvgRequest, SvgStyle};

/// Above this many files, `open` logs one summary line instead of one per model.
const DETAIL_LIMIT: usize = 10;

pub fn open(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let names = a.rest();
    if names.is_empty() {
        return Err(CmdError::Usage("no file given".into()));
    }
    // Files and globs, or database IDs (pdb:1abc, alphafold:P69905, 1abc)
    // when no file of that name exists; IDs are fetched in parallel.
    let mut paths = Vec::new();
    let mut fetches: Vec<(usize, Source)> = Vec::new();
    for name in &names {
        let plain = !name.contains(['*', '?', '[']);
        if plain && !s.resolve_path(name).exists() {
            if let Some(src) = parse_source(name) {
                fetches.push((paths.len(), src));
                paths.push(PathBuf::new());
                continue;
            }
        }
        paths.extend(expand(s, name)?);
    }
    let cache = s.fetch_cache.clone();
    let fetched: Vec<_> = fetches
        .par_iter()
        .map(|(_, src)| fetch(src, &cache))
        .collect();
    let mut model_names: HashMap<PathBuf, String> = HashMap::new();
    for ((i, src), result) in fetches.iter().zip(fetched) {
        let (path, downloaded) =
            result.map_err(|e| CmdError::Failed(format!("{}: {e}", src.model_name())))?;
        if downloaded {
            s.log.info(format!(
                "Fetched {} from {}",
                src.model_name(),
                src.database()
            ));
        }
        model_names.insert(path.clone(), src.model_name());
        paths[*i] = path;
    }

    let has_ext = |p: &Path, ext: &str| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
    let (sessions, paths): (Vec<PathBuf>, Vec<PathBuf>) =
        paths.into_iter().partition(|p| has_ext(p, "fvs"));
    let (scripts, paths): (Vec<PathBuf>, Vec<PathBuf>) = paths
        .into_iter()
        .partition(|p| has_ext(p, "cxc") || has_ext(p, "py"));
    // Attribute and score tables apply to the models already open (and
    // those opened with them).
    let (attr_files, paths): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| {
        ["defattr", "csv", "tsv", "sc"]
            .iter()
            .any(|e| has_ext(p, e))
    });
    let (maps, structures): (Vec<PathBuf>, Vec<PathBuf>) = paths
        .into_iter()
        .partition(|p| flexview_io::mrc::is_map_path(p));
    if sessions.len() > 1 {
        return Err(CmdError::Failed("open one session at a time".into()));
    }
    // A session replaces everything; files given with it are added after.
    if let Some(p) = sessions.first() {
        crate::session_file::restore(s, p)?;
    }
    for p in &structures {
        if Format::from_path(p).is_none() {
            return Err(CmdError::Failed(format!(
                "unrecognized format for {} (supported: .pdb .ent .cif .mmcif, DesignData .npz, maps .mrc .map .ccp4, also .gz, .cxc, .py, .fvs, and attribute or score tables .defattr .csv .tsv .sc)",
                p.display()
            )));
        }
    }

    if !structures.is_empty() {
        open_structures(s, &structures, &model_names)?;
    }
    if !maps.is_empty() {
        let was_empty = s.scene.is_empty();
        super::volume::open_maps(s, &maps, &model_names)?;
        if was_empty {
            s.scene.view_all();
        }
    }
    for p in attr_files {
        super::load_attributes(s, &p, None, None, None)?;
    }
    for p in scripts {
        if has_ext(&p, "py") {
            crate::python::run_file(s, &p, &[])?;
        } else {
            run_script(s, &p)?;
        }
    }
    Ok(())
}

/// `runscript file [args…]` (ChimeraX): a Python file with the arguments
/// in `sys.argv[1:]`, or a command file.
pub fn runscript(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let file = a
        .take()
        .ok_or_else(|| CmdError::Usage("no script given".into()))?;
    let args = a.rest();
    let path = s.resolve_path(&file);
    if !path.is_file() {
        return Err(CmdError::Failed(format!(
            "no such file: {}",
            path.display()
        )));
    }
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("py") => crate::python::run_file(s, &path, &args),
        Some("cxc") if args.is_empty() => run_script(s, &path),
        Some("cxc") => Err(CmdError::Usage("command files take no arguments".into())),
        _ => Err(CmdError::Failed("runscript runs .py and .cxc files".into())),
    }
}

fn open_structures(
    s: &mut Session,
    paths: &[PathBuf],
    model_names: &HashMap<PathBuf, String>,
) -> Result<(), CmdError> {
    let was_empty = s.scene.is_empty();
    let results = read_many(paths);
    let detail = paths.len() <= DETAIL_LIMIT;
    let mut ids = Vec::new();
    let mut atoms = 0;
    let mut failures = 0;
    for (path, result) in paths.iter().zip(results) {
        match result {
            Ok(mut parsed) => {
                // Fetched entries are named by ID, not by cache file name.
                if let Some(name) = model_names.get(path) {
                    parsed.structure.name.clone_from(name);
                    for m in &mut parsed.other_models {
                        m.name.clone_from(name);
                    }
                }
                let st = &parsed.structure;
                let line = format!(
                    "{}, {}, {}",
                    plural(
                        st.chains
                            .id
                            .iter()
                            .collect::<std::collections::BTreeSet<_>>()
                            .len(),
                        "chain"
                    ),
                    plural(st.residues.len(), "residue"),
                    plural(st.atoms.len(), "atom"),
                );
                let n_models = parsed.model_count();
                atoms += st.atoms.len() * n_models;
                let name = st.name.clone();
                let warnings = parsed.warnings.clone();
                let new_ids = s.scene.add_models(parsed.into_models());
                for (index, id) in new_ids.iter().enumerate() {
                    if let Some(m) = s.scene.get_mut(*id) {
                        m.source = Some(ModelSource {
                            path: path.clone(),
                            index,
                            chains: None,
                        });
                    }
                }
                if detail {
                    if n_models > 1 {
                        s.log.info(format!(
                            "Opened {name} as {} ({} models): {line} each",
                            id_list(&new_ids),
                            n_models
                        ));
                    } else {
                        s.log
                            .info(format!("Opened {name} as {}: {line}", new_ids[0]));
                    }
                }
                ids.extend(new_ids);
                for w in warnings {
                    s.log.warn(format!("{name}: {w}"));
                }
            }
            Err(e) => {
                failures += 1;
                s.log.error(format!("{}: {e}", path.display()));
            }
        }
    }
    if !detail && !ids.is_empty() {
        s.log.info(format!(
            "Opened {} as {} ({} total)",
            plural(ids.len(), "model"),
            id_list(&ids),
            plural(atoms, "atom")
        ));
    }
    if was_empty && !ids.is_empty() {
        s.scene.view_all();
    }
    if ids.is_empty() && failures > 0 {
        return Err(CmdError::Failed("no files could be opened".into()));
    }
    Ok(())
}

fn run_script(s: &mut Session, path: &Path) -> Result<(), CmdError> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| CmdError::Failed(format!("{}: {e}", path.display())))?;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        s.log.command(line);
        crate::run(s, line)?;
    }
    Ok(())
}

/// A path or glob pattern, relative to the session directory. Globs are
/// sorted naturally (design_2 before design_10).
pub(crate) fn expand(s: &Session, name: &str) -> Result<Vec<PathBuf>, CmdError> {
    let full = s.resolve_path(name);
    if !name.contains(['*', '?', '[']) {
        if !full.exists() {
            return Err(CmdError::Failed(format!(
                "no such file: {}",
                full.display()
            )));
        }
        return Ok(vec![full]);
    }
    let pattern = full.to_string_lossy().replace('\\', "/");
    let mut found: Vec<PathBuf> = glob::glob(&pattern)
        .map_err(|e| CmdError::Usage(format!("bad pattern \"{name}\": {e}")))?
        .filter_map(Result::ok)
        .filter(|p| p.is_file())
        .collect();
    if found.is_empty() {
        return Err(CmdError::Failed(format!("no files match {name}")));
    }
    found.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    Ok(found)
}

pub(crate) fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        match (a.first(), b.first()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let la = a.iter().take_while(|c| c.is_ascii_digit()).count();
                let lb = b.iter().take_while(|c| c.is_ascii_digit()).count();
                let (da, db) = (&a[..la], &b[..lb]);
                let ta = trim_zeros(da);
                let tb = trim_zeros(db);
                let ord = ta
                    .len()
                    .cmp(&tb.len())
                    .then_with(|| ta.cmp(tb))
                    .then(la.cmp(&lb));
                if ord != Ordering::Equal {
                    return ord;
                }
                a = &a[la..];
                b = &b[lb..];
            }
            (Some(x), Some(y)) => {
                let ord = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                a = &a[1..];
                b = &b[1..];
            }
        }
    }
}

fn trim_zeros(d: &[u8]) -> &[u8] {
    let z = d.iter().take_while(|&&c| c == b'0').count();
    &d[z.min(d.len().saturating_sub(1))..]
}

pub fn close(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let spec = a.spec()?;
    a.finish()?;
    let ids = match spec {
        None => s.scene.ids(),
        Some(spec) => require_models(&resolve(s, Some(&spec)))?,
    };
    for id in &ids {
        s.scene.remove(*id);
    }
    Ok(())
}

pub fn save(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let file = a
        .take()
        .ok_or_else(|| CmdError::Usage("no file name given".into()))?;
    let mut path = s.resolve_path(&file);
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    // Images with a relative path go to `set imageDir` if set.
    if matches!(ext.as_deref(), Some("png" | "svg")) && !Path::new(&file).is_absolute() {
        if let Some(dir) = &s.settings.image_dir {
            path = dir.join(&file);
        }
    }
    let svg = match ext.as_deref() {
        Some("png") => false,
        Some("svg") => true,
        Some("fvs") => {
            a.finish()?;
            return crate::session_file::save(s, &path);
        }
        Some("mrc" | "map" | "ccp4") => return save_map(s, a, &path),
        _ => {
            return Err(CmdError::Failed(
                "can save .png and .svg images, .fvs sessions and .mrc maps".into(),
            ));
        }
    };
    let allowed: &[&str] = if svg {
        &[
            "width",
            "height",
            "supersample",
            "traceScale",
            "bands",
            "style",
            "transparentBackground",
        ]
    } else {
        &["width", "height", "supersample"]
    };
    let kw = a.keywords(allowed)?;
    let req = ImageRequest {
        width: kw.parse("width")?,
        height: kw.parse("height")?,
        supersample: kw.parse("supersample")?.unwrap_or(3),
    };
    if req.width == Some(0) || req.height == Some(0) || req.supersample == 0 {
        return Err(CmdError::Usage(
            "width, height and supersample must be positive".into(),
        ));
    }
    let svg_req = if svg {
        let style = match kw.str("style").map(str::to_ascii_lowercase).as_deref() {
            None | Some("banded") => SvgStyle::Banded,
            Some("flat") => SvgStyle::Flat,
            Some("raster") => SvgStyle::Raster,
            Some(other) => {
                return Err(CmdError::Usage(format!(
                    "style must be banded, flat or raster, not \"{other}\""
                )));
            }
        };
        let trace_scale: u32 = kw.parse("traceScale")?.unwrap_or(3);
        let bands: u32 = kw.parse("bands")?.unwrap_or(3);
        if !(1..=8).contains(&trace_scale) || !(1..=8).contains(&bands) {
            return Err(CmdError::Usage(
                "traceScale and bands must be between 1 and 8".into(),
            ));
        }
        let transparent_background = kw
            .str("transparentBackground")
            .map(parse_bool)
            .transpose()?
            // On by default for figures; raster's embedded image is opaque.
            .unwrap_or(style != SvgStyle::Raster);
        if transparent_background && style == SvgStyle::Raster {
            return Err(CmdError::Failed(
                "transparentBackground does not work with style raster yet (the embedded \
                 image is opaque)"
                    .into(),
            ));
        }
        Some(SvgRequest {
            image: req.clone(),
            trace_scale,
            bands,
            style,
            transparent_background,
        })
    } else {
        None
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| CmdError::Failed(format!("cannot create {}: {e}", parent.display())))?;
    }
    let saver = s
        .image_saver
        .as_mut()
        .ok_or_else(|| CmdError::Failed("cannot save images: no renderer".into()))?;
    let failed = |e: String| CmdError::Failed(format!("cannot save {}: {e}", path.display()));
    match svg_req {
        Some(r) => {
            let summary = saver.save_svg(&s.scene, &path, &r).map_err(failed)?;
            s.log.info(summary);
        }
        None => saver.save_image(&s.scene, &path, &req).map_err(failed)?,
    }
    s.log.info(format!("Saved {}", path.display()));
    Ok(())
}

pub fn cd(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if let Some(dir) = a.take() {
        a.finish()?;
        let p = s.resolve_path(&dir);
        if !p.is_dir() {
            return Err(CmdError::Failed(format!(
                "not a directory: {}",
                p.display()
            )));
        }
        // Not canonicalize(): on Windows it yields verbatim (\\?\C:\...) paths
        // that glob cannot handle. Resolve `.` and `..` by hand instead.
        s.cwd = normalize(&p);
    }
    s.log
        .info(format!("Current working directory is: {}", s.cwd.display()));
    Ok(())
}

/// `C:\x\designs\..\.\runs` → `C:\x\runs`, without touching the disk.
fn normalize(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else {
                    out.push(c);
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// `pwd` (ChimeraX): show the working directory.
pub fn pwd(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    a.finish()?;
    s.log
        .info(format!("Current working directory is: {}", s.cwd.display()));
    Ok(())
}

/// Longest listing; the rest is counted.
const LS_LIMIT: usize = 200;

/// `ls [folder|glob]`: folders (with `/`) then files, in natural order,
/// with a count line; structure files are counted separately.
pub fn ls(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let target = a.take();
    a.finish()?;
    let (title, mut entries): (String, Vec<(bool, String)>) = match target.as_deref() {
        Some(t) if t.contains(['*', '?', '[']) => {
            let files = expand(s, t)?;
            let names = files
                .iter()
                .map(|p| {
                    let name = p.strip_prefix(&s.cwd).unwrap_or(p).display().to_string();
                    (p.is_dir(), name)
                })
                .collect();
            (t.to_string(), names)
        }
        other => {
            let dir = other.map_or_else(|| s.cwd.clone(), |d| s.resolve_path(d));
            let read = std::fs::read_dir(&dir)
                .map_err(|e| CmdError::Failed(format!("{}: {e}", dir.display())))?;
            let names = read
                .filter_map(|e| e.ok())
                .map(|e| {
                    let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
                    (is_dir, e.file_name().to_string_lossy().to_string())
                })
                .collect();
            (normalize(&dir).display().to_string(), names)
        }
    };
    entries.sort_by(|(da, a), (db, b)| db.cmp(da).then_with(|| natural_cmp(a, b)));
    let folders = entries.iter().filter(|(d, _)| *d).count();
    let files = entries.len() - folders;
    let structures = entries
        .iter()
        // Most .npz files are not structures (profiles, distograms).
        .filter(|(d, n)| {
            !d && Format::from_path(Path::new(n)).is_some_and(|f| f != Format::DesignData)
        })
        .count();
    let mut lines = vec![format!(
        "{title}: {}, {}{}",
        plural(folders, "folder"),
        plural(files, "file"),
        if structures > 0 {
            format!(" ({structures} structures)")
        } else {
            String::new()
        }
    )];
    for (is_dir, name) in entries.iter().take(LS_LIMIT) {
        lines.push(if *is_dir {
            format!("  {name}/")
        } else {
            format!("  {name}")
        });
    }
    if entries.len() > LS_LIMIT {
        lines.push(format!("  … and {} more", entries.len() - LS_LIMIT));
    }
    s.log.info(lines.join("\n"));
    Ok(())
}

/// `save file.mrc [models #n]` (ChimeraX): write a map as float32 MRC, in
/// its own coordinates.
fn save_map(s: &mut Session, a: &mut Args, path: &Path) -> Result<(), CmdError> {
    let kw = a.keywords(&["models"])?;
    let spec = kw
        .str("models")
        .map(flexview_core::atomspec::parse)
        .transpose()?;
    let ids: Vec<_> = super::resolve(s, spec.as_ref())
        .models()
        .into_iter()
        .filter(|id| s.scene.get(*id).is_some_and(|m| m.volume.is_some()))
        .collect();
    let id = match ids.as_slice() {
        [one] => *one,
        [] => return Err(CmdError::Failed("no map to save".into())),
        _ => {
            return Err(CmdError::Usage(
                "several maps: choose one with models #n".into(),
            ));
        }
    };
    let grid = &s
        .scene
        .get(id)
        .expect("map")
        .volume
        .as_ref()
        .expect("map")
        .grid;
    flexview_io::mrc::write_map(path, grid)
        .map_err(|e| CmdError::Failed(format!("{}: {e}", path.display())))?;
    s.log.info(format!("Saved {id} to {}", path.display()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["d_10.pdb", "d_2.pdb", "d_1.pdb", "D_3.pdb", "d_02.pdb"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            v,
            vec!["d_1.pdb", "d_2.pdb", "d_02.pdb", "D_3.pdb", "d_10.pdb"]
        );
    }
}
