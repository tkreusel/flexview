//! mseries, info

use flexview_core::ModelId;
use flexview_core::metrics::metrics;
use flexview_core::motion::{Motion, MotionKind};

use super::{require_models, resolve};
use crate::args::Args;
use crate::{CmdError, Session};

/// Models of an optional spec (all models without one).
fn models_of(s: &Session, a: &mut Args) -> Result<Vec<ModelId>, CmdError> {
    match a.spec()? {
        Some(spec) => require_models(&resolve(s, Some(&spec))),
        None if s.scene.is_empty() => Err(CmdError::Failed("no models open".into())),
        None => Ok(s.scene.ids()),
    }
}

/// `mseries spec [step i] [pauseFrames M] [loop N]` (ChimeraX): play
/// through the models one at a time. `mseries next|previous [spec]`: show
/// the model after/before the one shown (flipping through designs).
pub fn mseries(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let direction = if a.eat("next") {
        Some(1isize)
    } else if a.eat("previous") || a.eat("prev") {
        Some(-1)
    } else {
        None
    };
    let ids = models_of(s, a)?;
    if let Some(dir) = direction {
        a.finish()?;
        return flip(s, &ids, dir);
    }
    let kw = a.keywords(&["step", "pauseFrames", "loop"])?;
    let step: usize = kw.parse("step")?.unwrap_or(1);
    let pause: u32 = kw.parse("pauseFrames")?.unwrap_or(10);
    let loops: u32 = kw.parse("loop")?.unwrap_or(1);
    if step == 0 || pause == 0 || loops == 0 {
        return Err(CmdError::Usage(
            "step, pauseFrames and loop must be at least 1".into(),
        ));
    }
    let ids: Vec<ModelId> = ids.into_iter().step_by(step).collect();
    let total = ids.len() as u32 * pause * loops;
    s.scene.motions.push(Motion {
        kind: MotionKind::Series { ids, pause, total },
        frames: Some(total),
        models: None,
        center: None,
    });
    Ok(())
}

/// Show the next (`dir` 1) or previous (-1) model of `ids` and hide the
/// others; with zero or several shown, start at the first (or last).
fn flip(s: &mut Session, ids: &[ModelId], dir: isize) -> Result<(), CmdError> {
    let shown: Vec<usize> = ids
        .iter()
        .enumerate()
        .filter(|(_, id)| s.scene.get(**id).is_some_and(|m| m.shown))
        .map(|(i, _)| i)
        .collect();
    let n = ids.len() as isize;
    let index = match shown.as_slice() {
        [one] => (*one as isize + dir).rem_euclid(n) as usize,
        _ if dir > 0 => 0,
        _ => ids.len() - 1,
    };
    let id = ids[index];
    s.scene.show_only(ids, id);
    let name = s
        .scene
        .get(id)
        .map(|m| m.structure.name.clone())
        .unwrap_or_default();
    s.log.info(format!(
        "Showing {id} {name} ({} of {})",
        index + 1,
        ids.len()
    ));
    Ok(())
}

/// `info models [spec]`: one line per model with length, mean pLDDT
/// (B-factor) and the RMSD of its last superposition.
pub fn info(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if !a.eat("models") {
        return Err(CmdError::Usage("expected \"models\"".into()));
    }
    let ids = models_of(s, a)?;
    a.finish()?;
    let mut lines = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(m) = s.scene.get(id) else { continue };
        let x = metrics(m);
        let mut line = format!("{id} {}: {} residues", m.structure.name, x.residues);
        if let Some(p) = x.plddt {
            line.push_str(&format!(", pLDDT {p:.1}"));
        }
        if let Some((r, rmsd)) = x.rmsd {
            line.push_str(&format!(", RMSD to {r} {rmsd:.3}"));
        }
        lines.push(line);
    }
    s.log.info(lines.join("\n"));
    Ok(())
}
