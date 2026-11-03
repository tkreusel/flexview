//! label, ~label

use std::collections::HashSet;

use flexview_core::color::parse_color;
use flexview_core::{Label, LabelTarget, ModelId};

use super::{plural, resolve};
use crate::args::Args;
use crate::{CmdError, Session};

/// Default text height in pixels (at 100% UI scale).
const DEFAULT_SIZE: f32 = 18.0;

/// Atoms or residues in the spec (residues: any atom of the residue).
fn targets(
    s: &Session,
    spec: Option<&flexview_core::atomspec::Spec>,
    atoms: bool,
) -> Vec<(ModelId, Vec<LabelTarget>)> {
    let sel = resolve(s, spec);
    sel.iter()
        .filter_map(|(id, mask)| {
            let st = &s.scene.get(id)?.structure;
            let t: Vec<LabelTarget> = if atoms {
                (0..mask.len())
                    .filter(|&a| mask[a])
                    .map(|a| LabelTarget::Atom(a as u32))
                    .collect()
            } else {
                (0..st.residues.len())
                    .filter(|&r| st.residues.atoms(r).any(|a| mask[a]))
                    .map(|r| LabelTarget::Residue(r as u32))
                    .collect()
            };
            Some((id, t))
        })
        .collect()
}

fn level(a: &mut Args) -> Option<bool> {
    if a.eat("atoms") {
        Some(true)
    } else if a.eat("residues") {
        Some(false)
    } else {
        None
    }
}

/// `label [spec] [atoms|residues] [text t] [color c|auto] [size px]`,
/// `label delete [spec] [atoms|residues]`.
pub fn label(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if a.eat("delete") {
        return delete(s, a);
    }
    let spec = a.spec()?;
    let atoms = level(a).unwrap_or(false);
    let kw = a.keywords(&["text", "color", "size"])?;
    let color = match kw.str("color") {
        None => None,
        Some(c) if c.eq_ignore_ascii_case("auto") => None,
        Some(c) => {
            Some(parse_color(c).ok_or_else(|| CmdError::Usage(format!("unknown color \"{c}\"")))?)
        }
    };
    let size = kw.parse::<f32>("size")?.unwrap_or(DEFAULT_SIZE);
    if !(size > 0.0 && size <= 200.0) {
        return Err(CmdError::Usage(
            "size must be between 0 and 200 pixels".into(),
        ));
    }
    let text = kw.str("text").map(str::to_string);
    let mut count = 0;
    for (id, targets) in targets(s, spec.as_ref(), atoms) {
        if targets.is_empty() {
            continue;
        }
        let Some(m) = s.scene.get_mut(id) else {
            continue;
        };
        let st = &mut m.structure;
        let new: HashSet<LabelTarget> = targets.iter().copied().collect();
        st.display.labels.retain(|l| !new.contains(&l.target));
        for t in targets {
            let text = text.clone().unwrap_or_else(|| st.default_label_text(t));
            st.display.labels.push(Label {
                target: t,
                text,
                color,
                size,
            });
            count += 1;
        }
    }
    if count == 0 {
        return Err(CmdError::Failed(
            "no atoms specified (or no models open)".into(),
        ));
    }
    Ok(())
}

/// `~label [spec] [atoms|residues]`: remove labels (all kinds if neither
/// is given).
pub fn unlabel(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    delete(s, a)
}

fn delete(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let spec = a.spec()?;
    let which = level(a);
    a.finish()?;
    let mut removed = 0;
    let groups: Vec<(ModelId, HashSet<LabelTarget>)> = [true, false]
        .into_iter()
        .filter(|&atoms| which.is_none_or(|w| w == atoms))
        .flat_map(|atoms| targets(s, spec.as_ref(), atoms))
        .map(|(id, t)| (id, t.into_iter().collect()))
        .collect();
    for (id, gone) in groups {
        let has = s.scene.get(id).is_some_and(|m| {
            m.structure
                .display
                .labels
                .iter()
                .any(|l| gone.contains(&l.target))
        });
        if !has {
            continue;
        }
        if let Some(m) = s.scene.get_mut(id) {
            let before = m.structure.display.labels.len();
            m.structure
                .display
                .labels
                .retain(|l| !gone.contains(&l.target));
            removed += before - m.structure.display.labels.len();
        }
    }
    let _ = plural(removed, "label");
    Ok(())
}
