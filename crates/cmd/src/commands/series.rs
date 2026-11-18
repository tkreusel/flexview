//! mseries, info

use flexview_core::ModelId;
use flexview_core::metrics::metrics;
use flexview_core::motion::{Motion, MotionKind, SeriesState};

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
/// the model after/before the one shown (flipping through designs);
/// `mseries goto spec`: show that model; `mseries off` (`~mseries`): leave
/// the series, showing what was shown before it started.
pub fn mseries(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if a.eat("off") {
        a.finish()?;
        return leave(s);
    }
    if a.eat("goto") {
        let spec = a
            .spec()?
            .ok_or_else(|| CmdError::Usage("goto needs a model, e.g. mseries goto #12".into()))?;
        a.finish()?;
        let target = *require_models(&resolve(s, Some(&spec)))?
            .first()
            .expect("non-empty");
        let ids = match &s.scene.series {
            Some(x) if x.ids.contains(&target) => x.ids.clone(),
            _ => s.scene.ids(),
        };
        enter(s, &ids);
        s.scene.show_only(&ids, target);
        log_shown(s, &ids, target);
        return Ok(());
    }
    let direction = if a.eat("next") {
        Some(1isize)
    } else if a.eat("previous") || a.eat("prev") {
        Some(-1)
    } else {
        None
    };
    // Without a spec, next/previous continue the current series.
    let ids = match (&s.scene.series, direction, a.is_empty()) {
        (Some(x), Some(_), true) => x.ids.clone(),
        _ => models_of(s, a)?,
    };
    if let Some(dir) = direction {
        a.finish()?;
        enter(s, &ids);
        return flip(s, &ids, dir);
    }
    enter(s, &ids);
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

/// Start a series over `ids` unless it is the current one; models already
/// in the current series keep their shown state from before it.
fn enter(s: &mut Session, ids: &[ModelId]) {
    if s.scene.series.as_ref().is_some_and(|x| x.ids == ids) {
        return;
    }
    let mut new = SeriesState::new(&s.scene, ids.to_vec());
    if let Some(old) = &s.scene.series {
        for e in &mut new.before {
            if let Some(o) = old.before.iter().find(|o| o.0 == e.0) {
                e.1 = o.1;
            }
        }
    }
    s.scene.series = Some(new);
}

/// `mseries off`: stop playing and show what was shown before the series
/// (all models if no series is active).
fn leave(s: &mut Session) -> Result<(), CmdError> {
    s.scene
        .motions
        .retain(|m| !matches!(m.kind, MotionKind::Series { .. }));
    match s.scene.series.take() {
        Some(series) => {
            for (id, shown) in &series.before {
                s.scene.set_shown(*id, *shown);
            }
            let n = series.before.iter().filter(|x| x.1).count();
            s.log.info(format!(
                "Left the model series, showing {}",
                super::plural(n, "model")
            ));
        }
        None => {
            for id in s.scene.ids() {
                s.scene.set_shown(id, true);
            }
            s.log.info("Showing all models");
        }
    }
    Ok(())
}

/// `~mseries`.
pub fn unmseries(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    a.finish()?;
    leave(s)
}

fn log_shown(s: &mut Session, ids: &[ModelId], id: ModelId) {
    let index = ids.iter().position(|x| *x == id).unwrap_or(0);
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
    log_shown(s, ids, id);
    Ok(())
}

/// `info models [spec]`: one line per model with length, mean pLDDT
/// (B-factor) and the RMSD of its last superposition.
pub fn info(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if a.eat("sequence") || a.eat("sequences") {
        return info_sequence(s, a);
    }
    if !a.eat("models") {
        return Err(CmdError::Usage(
            "expected \"models\" or \"sequence\"".into(),
        ));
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
        for (k, v) in &m.scores {
            line.push_str(&format!(
                ", {k} {}",
                flexview_core::attributes::fmt_value(*v)
            ));
        }
        let attrs: Vec<&str> = m
            .structure
            .residue_attrs
            .keys()
            .map(String::as_str)
            .collect();
        if !attrs.is_empty() {
            line.push_str(&format!("; residue attributes {}", attrs.join(", ")));
        }
        lines.push(line);
    }
    s.log.info(lines.join("\n"));
    Ok(())
}

/// `info sequence [spec]`: the one-letter sequence of the specified
/// residues (all chains without a spec), FASTA when there are several runs.
fn info_sequence(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let spec = a.spec()?;
    a.finish()?;
    let sel = resolve(s, spec.as_ref());
    let segments = flexview_core::sequence::segments(&s.scene, &sel);
    if segments.is_empty() {
        return Err(CmdError::Failed("no polymer residues specified".into()));
    }
    let text = flexview_core::sequence::to_text(&segments);
    s.log.info(text.trim_end().to_string());
    Ok(())
}
