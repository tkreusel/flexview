//! Density maps: opening, `volume`, `measure mapstats`.

use std::collections::HashMap;
use std::path::PathBuf;

use flexview_core::ModelId;
use flexview_core::scene::ModelSource;
use flexview_core::volume::{VolumeStyle, fmt_g3};
use rayon::prelude::*;

use super::{require_models, resolve};
use crate::args::{Args, parse_bool};
use crate::{CmdError, Session};

/// Open map files (read in parallel); fetched maps are named by ID.
pub(crate) fn open_maps(
    s: &mut Session,
    paths: &[PathBuf],
    names: &HashMap<PathBuf, String>,
) -> Result<Vec<ModelId>, CmdError> {
    let read: Vec<_> = paths
        .par_iter()
        .map(|p| flexview_io::mrc::read_map(p))
        .collect();
    let mut ids = Vec::new();
    for (path, result) in paths.iter().zip(read) {
        let map = match result {
            Ok(m) => m,
            Err(e) => {
                s.log.error(format!("{}: {e}", path.display()));
                continue;
            }
        };
        let name = names.get(path).cloned().unwrap_or_else(|| map_name(path));
        let id = s.scene.add_volume(&name, map.grid);
        let m = s.scene.get_mut(id).expect("just added");
        m.source = Some(ModelSource {
            path: path.clone(),
            index: 0,
        });
        let info = m.volume.as_ref().expect("map").info();
        s.log.info(format!("Opened {name} as {id}, {info}"));
        for w in map.warnings {
            s.log.warn(format!("{name}: {w}"));
        }
        ids.push(id);
    }
    if ids.is_empty() && !paths.is_empty() {
        return Err(CmdError::Failed("no maps could be opened".into()));
    }
    Ok(ids)
}

/// File name without `.gz` (ChimeraX names maps by file).
fn map_name(path: &std::path::Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    name.strip_suffix(".gz").map(str::to_string).unwrap_or(name)
}

/// Map models of an optional spec (all maps without one).
fn maps_of(s: &Session, a: &mut Args) -> Result<Vec<ModelId>, CmdError> {
    let ids = match a.spec()? {
        Some(spec) => require_models(&resolve(s, Some(&spec)))?,
        None => s.scene.ids(),
    };
    let maps: Vec<ModelId> = ids
        .into_iter()
        .filter(|id| s.scene.get(*id).is_some_and(|m| m.volume.is_some()))
        .collect();
    if maps.is_empty() {
        return Err(CmdError::Failed("no maps specified".into()));
    }
    Ok(maps)
}

/// `volume [spec] [level v | rmsLevel x | sdLevel x] [color c]
/// [style surface|mesh] [step n] [transparency t] [show|hide]`.
pub fn volume(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let ids = maps_of(s, a)?;
    let show = if a.eat("show") {
        Some(true)
    } else if a.eat("hide") {
        Some(false)
    } else {
        None
    };
    let kw = a.keywords(&[
        "level",
        "rmsLevel",
        "sdLevel",
        "color",
        "style",
        "step",
        "transparency",
        "showOutlineBox",
    ])?;
    let level: Option<f32> = kw.parse("level")?;
    let rms_level: Option<f32> = kw.parse("rmsLevel")?;
    let sd_level: Option<f32> = kw.parse("sdLevel")?;
    if [level.is_some(), rms_level.is_some(), sd_level.is_some()]
        .iter()
        .filter(|&&b| b)
        .count()
        > 1
    {
        return Err(CmdError::Usage(
            "give one of level, rmsLevel, sdLevel".into(),
        ));
    }
    let color = kw
        .str("color")
        .map(|c| {
            flexview_core::color::parse_color(c)
                .ok_or_else(|| CmdError::Usage(format!("unknown color \"{c}\"")))
        })
        .transpose()?;
    let style = match kw.str("style").map(str::to_ascii_lowercase).as_deref() {
        None => None,
        Some("surface") => Some(VolumeStyle::Surface),
        Some("mesh") => Some(VolumeStyle::Mesh),
        Some(o) => return Err(CmdError::Usage(format!("unknown style \"{o}\""))),
    };
    let step: Option<usize> = kw.parse("step")?;
    if step.is_some_and(|v| v == 0 || v > 64) {
        return Err(CmdError::Usage("step must be 1 to 64".into()));
    }
    let transparency: Option<f32> = kw.parse("transparency")?;
    if transparency.is_some_and(|t| !(0.0..=1.0).contains(&t)) {
        return Err(CmdError::Usage("transparency is 0 to 1".into()));
    }
    if let Some(b) = kw.str("showOutlineBox") {
        parse_bool(b)?; // accepted for ChimeraX scripts; no outline box yet
    }
    let nothing = level.is_none()
        && rms_level.is_none()
        && sd_level.is_none()
        && color.is_none()
        && style.is_none()
        && step.is_none()
        && transparency.is_none()
        && show.is_none();
    for id in ids {
        if nothing {
            let m = s.scene.get(id).expect("map");
            let info = m.volume.as_ref().expect("map").info();
            s.log.info(format!("{} {id}, {info}", m.structure.name));
            continue;
        }
        if let Some(v) = show {
            s.scene.set_shown(id, v);
        }
        let m = s.scene.get_mut(id).expect("map");
        let vol = m.volume.as_mut().expect("map");
        let st = &vol.stats;
        if let Some(l) = level {
            vol.display.level = l;
        } else if let Some(x) = rms_level {
            vol.display.level = x * st.rms;
        } else if let Some(x) = sd_level {
            vol.display.level = st.mean + x * st.sd;
        }
        if let Some(c) = color {
            let alpha = vol.display.color[3];
            vol.display.color = [c[0], c[1], c[2], alpha];
            m.color = [c[0], c[1], c[2], 255];
        }
        if let Some(t) = transparency {
            vol.display.color[3] = ((1.0 - t) * 255.0).round() as u8;
        }
        if let Some(st) = style {
            vol.display.style = st;
        }
        if let Some(n) = step {
            vol.display.step = n;
        }
        if show == Some(true) {
            vol.display.surface_shown = true;
        }
    }
    Ok(())
}

/// Set a map's color from `color` (keeps its transparency).
pub(crate) fn color_maps(s: &mut Session, ids: &[ModelId], c: flexview_core::Rgba) {
    for &id in ids {
        if s.scene.get(id).is_some_and(|m| m.volume.is_some()) {
            let m = s.scene.get_mut(id).expect("map");
            let vol = m.volume.as_mut().expect("map");
            vol.display.color = [c[0], c[1], c[2], vol.display.color[3]];
            m.color = [c[0], c[1], c[2], 255];
        }
    }
}

/// `measure mapstats [spec]` (ChimeraX): minimum, maximum, mean, SD, RMS.
pub fn measure(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if !a.eat("mapstats") {
        return Err(CmdError::Usage("expected \"mapstats\"".into()));
    }
    let ids = maps_of(s, a)?;
    a.finish()?;
    let mut lines = Vec::new();
    for id in ids {
        let m = s.scene.get(id).expect("map");
        let st = &m.volume.as_ref().expect("map").stats;
        lines.push(format!(
            "{} {id}, minimum {}, maximum {}, mean {}, SD {}, RMS {}",
            m.structure.name,
            fmt_g3(st.min),
            fmt_g3(st.max),
            fmt_g3(st.mean),
            fmt_g3(st.sd),
            fmt_g3(st.rms)
        ));
    }
    s.log.info(lines.join("\n"));
    Ok(())
}
