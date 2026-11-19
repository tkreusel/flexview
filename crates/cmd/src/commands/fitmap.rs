//! fitmap: rigidly fit atoms into a density map (ChimeraX): atom mode
//! (mean map value at the atoms) or, with `resolution`, the correlation of
//! a map simulated from the atoms with the target map.

use flexview_core::fit::{MapFrame, Metric, correlation, local_fit_metric, random_starts};
use flexview_core::gaussian::{GaussianParams, gaussian_grid};
use flexview_core::glam::{Affine3A, Vec3};
use flexview_core::volume::{MapStats, fmt_g3};
use flexview_core::{Element, ModelId};
use rayon::prelude::*;

use super::{id_list, plural, resolve};
use crate::args::{Args, parse_bool};
use crate::{CmdError, Session};

/// Most simulated-map points sampled for correlation fitting.
const MAX_SAMPLES: usize = 60_000;

/// `fitmap spec inMap #map [resolution r] [search n] [seed s] [maxSteps
/// 2000]`: move the models of the specified atoms to maximize the mean map
/// value at the (non-hydrogen) atoms, or with `resolution` the correlation
/// between a map simulated from the atoms at that resolution (as `molmap`,
/// sampled inside its contour enclosing 95% of the mass) and the target.
/// `search n` starts from n random placements (centers on map points above
/// the contour level, random orientations) and keeps the best fit.
pub fn fitmap(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let spec = a
        .spec()?
        .ok_or_else(|| CmdError::Usage("no atoms specified".into()))?;
    let kw = a.keywords(&[
        "inMap",
        "search",
        "seed",
        "maxSteps",
        "moveWholeMolecules",
        "resolution",
    ])?;
    if kw
        .str("moveWholeMolecules")
        .map(parse_bool)
        .transpose()?
        .is_some_and(|b| !b)
    {
        return Err(CmdError::Failed(
            "only whole models can be moved (moveWholeMolecules true)".into(),
        ));
    }
    let map_text = kw
        .str("inMap")
        .ok_or_else(|| CmdError::Usage("inMap #n is required".into()))?;
    let map_sel = resolve(s, Some(&flexview_core::atomspec::parse(map_text)?));
    let maps: Vec<ModelId> = map_sel
        .models()
        .into_iter()
        .filter(|id| s.scene.get(*id).is_some_and(|m| m.volume.is_some()))
        .collect();
    let [map_id] = maps.as_slice() else {
        return Err(CmdError::Failed(format!(
            "inMap must name one map ({} found)",
            maps.len()
        )));
    };
    let search: usize = kw.parse("search")?.unwrap_or(0);
    let seed: u64 = kw.parse("seed")?.unwrap_or(1);
    let max_steps: usize = kw.parse("maxSteps")?.unwrap_or(2000);
    let resolution: Option<f32> = kw.parse("resolution")?;
    if resolution.is_some_and(|r| r.is_nan() || r <= 0.0) {
        return Err(CmdError::Usage("resolution must be positive".into()));
    }

    let sel = resolve(s, Some(&spec));
    let mut atoms = Vec::new();
    let mut numbers = Vec::new();
    let mut movers = Vec::new();
    for (id, mask) in sel.iter() {
        let Some(m) = s.scene.get(id) else { continue };
        if m.volume.is_some() {
            continue;
        }
        let before = atoms.len();
        for (i, &on) in mask.iter().enumerate() {
            let e = m.structure.atoms.element[i];
            if on && e != Element::H {
                atoms.push(m.scene_coord(i));
                numbers.push(e.0 as f32);
            }
        }
        if atoms.len() > before {
            movers.push(id);
        }
    }
    if atoms.len() < 3 {
        return Err(CmdError::Failed("fitmap needs at least 3 atoms".into()));
    }
    // What is moved and scored: the atoms, or points of the simulated map.
    let (points, weights): (Vec<Vec3>, Vec<f32>) = match resolution {
        None => (atoms.clone(), Vec::new()),
        Some(r) => simulated_samples(&atoms, &numbers, r),
    };
    if points.len() < 3 {
        return Err(CmdError::Failed(
            "the simulated map has no points to fit".into(),
        ));
    }
    let metric = if weights.is_empty() {
        Metric::Mean
    } else {
        Metric::Correlation(&weights)
    };
    let m = s.scene.get(*map_id).expect("map");
    let v = m.volume.as_ref().expect("map");
    let grid = v.grid.clone();
    let level = v.display.level;
    let map_name = m.structure.name.clone();
    let frame = MapFrame {
        grid: &grid,
        scene_to_grid: m.position.inverse(),
        grid_to_scene: m.position,
    };
    let what = if resolution.is_some() {
        "correlations"
    } else {
        "average map values"
    };
    let fit = if search > 0 {
        let starts = random_starts(&frame, &points, level, search, seed);
        if starts.is_empty() {
            return Err(CmdError::Failed(
                "no map points at or above the contour level to search from".into(),
            ));
        }
        let mut fits: Vec<_> = starts
            .par_iter()
            .map(|t| local_fit_metric(&frame, &points, metric, *t, max_steps))
            .collect();
        fits.sort_by(|a, b| b.mean.total_cmp(&a.mean));
        let top: Vec<String> = fits
            .iter()
            .take(5)
            .map(|f| format!("{:.4}", f.mean))
            .collect();
        s.log.info(format!(
            "Search from {} random placements: best {what} {}",
            starts.len(),
            top.join(", ")
        ));
        fits[0]
    } else {
        local_fit_metric(&frame, &points, metric, Affine3A::IDENTITY, max_steps)
    };
    let (shift, angle) = fit.motion(&atoms);
    let names: Vec<String> = movers
        .iter()
        .filter_map(|id| s.scene.get(*id).map(|m| m.structure.name.clone()))
        .collect();
    let mut line = match resolution {
        None => {
            let outside = atoms
                .iter()
                .filter(|&&p| frame.value(fit.transform.transform_point3(p)) < level)
                .count();
            format!(
                "Fit molecule {} ({}) to map {map_name} ({map_id}) using {}\n  \
                 average map value {:.4}, steps {}, shift {shift:.3}, angle {angle:.3} degrees\n  \
                 {outside} of {} atoms outside contour = {}",
                names.join(", "),
                id_list(&movers),
                plural(atoms.len(), "atom"),
                fit.mean,
                fit.steps,
                atoms.len(),
                fmt_g3(level)
            )
        }
        Some(r) => {
            let (cos, about_mean, overlap) = correlation(&frame, &points, &weights, &fit.transform);
            format!(
                "Fit map {} map {} ({}) in map {map_name} ({map_id}) using {}\n  \
                 correlation = {cos:.4}, correlation about mean = {about_mean:.4}, overlap = {}\n  \
                 steps {}, shift {shift:.3}, angle {angle:.3} degrees",
                names.join(", "),
                fmt_g3(r),
                id_list(&movers),
                plural(points.len(), "point"),
                fmt_g3(overlap),
                fit.steps
            )
        }
    };
    if fit.steps >= max_steps {
        line.push_str(&format!("\n  stopped after maxSteps {max_steps}"));
    }
    for &id in &movers {
        if let Some(m) = s.scene.get(id) {
            let p = fit.transform * m.position;
            s.scene.set_position(id, p);
        }
    }
    s.log.info(line);
    Ok(())
}

/// Points and values of a map simulated from the atoms (`molmap` at
/// `resolution`) inside its contour enclosing 95% of the mass, in scene
/// coordinates; at most [`MAX_SAMPLES`] points.
fn simulated_samples(atoms: &[Vec3], numbers: &[f32], resolution: f32) -> (Vec<Vec3>, Vec<f32>) {
    let grid = gaussian_grid(atoms, numbers, &GaussianParams::for_resolution(resolution));
    let level = MapStats::of(&grid.data).mass_rank_value(0.05);
    let [nx, ny, _] = grid.size;
    let above = grid.data.iter().filter(|&&v| v >= level).count();
    let stride = above.div_ceil(MAX_SAMPLES).max(1);
    let (mut points, mut weights) = (Vec::new(), Vec::new());
    for (k, &v) in grid
        .data
        .iter()
        .enumerate()
        .filter(|(_, v)| **v >= level)
        .step_by(stride)
    {
        let ijk = Vec3::new(
            (k % nx) as f32,
            ((k / nx) % ny) as f32,
            (k / (nx * ny)) as f32,
        );
        points.push(grid.point(ijk));
        weights.push(v);
    }
    (points, weights)
}
