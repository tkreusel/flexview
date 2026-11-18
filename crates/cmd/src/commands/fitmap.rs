//! fitmap: rigidly fit atoms into a density map (ChimeraX atom mode).

use flexview_core::fit::{MapFrame, local_fit, random_starts};
use flexview_core::glam::Affine3A;
use flexview_core::{Element, ModelId};
use rayon::prelude::*;

use super::{id_list, plural, resolve};
use crate::args::{Args, parse_bool};
use crate::{CmdError, Session};

/// `fitmap spec inMap #map [search n] [seed s] [maxSteps 2000]`: move the
/// models of the specified atoms to maximize the mean map value at the
/// (non-hydrogen) atoms. `search n` starts from n random placements
/// (centers on map points above the contour level, random orientations)
/// and keeps the best fit.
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
    if kw.str("resolution").is_some() {
        return Err(CmdError::Failed(
            "fitmap fits atom positions; correlation with a simulated map (resolution) \
             is not supported yet"
                .into(),
        ));
    }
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

    let sel = resolve(s, Some(&spec));
    let mut points = Vec::new();
    let mut movers = Vec::new();
    for (id, mask) in sel.iter() {
        let Some(m) = s.scene.get(id) else { continue };
        if m.volume.is_some() {
            continue;
        }
        let before = points.len();
        for (i, &on) in mask.iter().enumerate() {
            if on && m.structure.atoms.element[i] != Element::H {
                points.push(m.scene_coord(i));
            }
        }
        if points.len() > before {
            movers.push(id);
        }
    }
    if points.len() < 3 {
        return Err(CmdError::Failed("fitmap needs at least 3 atoms".into()));
    }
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
    let fit = if search > 0 {
        let starts = random_starts(&frame, &points, level, search, seed);
        if starts.is_empty() {
            return Err(CmdError::Failed(
                "no map points at or above the contour level to search from".into(),
            ));
        }
        let mut fits: Vec<_> = starts
            .par_iter()
            .map(|t| local_fit(&frame, &points, *t, max_steps))
            .collect();
        fits.sort_by(|a, b| b.mean.total_cmp(&a.mean));
        let top: Vec<String> = fits
            .iter()
            .take(5)
            .map(|f| format!("{:.4}", f.mean))
            .collect();
        s.log.info(format!(
            "Search from {} random placements: best average map values {}",
            starts.len(),
            top.join(", ")
        ));
        fits[0]
    } else {
        local_fit(&frame, &points, Affine3A::IDENTITY, max_steps)
    };
    let (shift, angle) = fit.motion(&points);
    let outside = points
        .iter()
        .filter(|&&p| frame.value(fit.transform.transform_point3(p)) < level)
        .count();
    let names: Vec<String> = movers
        .iter()
        .filter_map(|id| s.scene.get(*id).map(|m| m.structure.name.clone()))
        .collect();
    for &id in &movers {
        if let Some(m) = s.scene.get(id) {
            let p = fit.transform * m.position;
            s.scene.set_position(id, p);
        }
    }
    s.log.info(format!(
        "Fit molecule {} ({}) to map {map_name} ({map_id}) using {}\n  \
         average map value {:.4}, steps {}, shift {shift:.3}, angle {angle:.3} degrees\n  \
         {outside} of {} atoms outside contour = {}",
        names.join(", "),
        id_list(&movers),
        plural(points.len(), "atom"),
        fit.mean,
        fit.steps,
        points.len(),
        flexview_core::volume::fmt_g3(level)
    ));
    Ok(())
}
