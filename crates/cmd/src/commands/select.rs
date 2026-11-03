//! select, ~select

use super::{plural, resolve};
use crate::args::Args;
use crate::{CmdError, Session};

fn report(s: &mut Session) {
    let sel = &s.scene.selection;
    let atoms = sel.atom_count();
    let mut residues = 0;
    for (id, mask) in sel.iter() {
        if let Some(m) = s.scene.get(id) {
            let st = &m.structure;
            residues += (0..st.residues.len())
                .filter(|&r| st.residues.atoms(r).any(|a| mask[a]))
                .count();
        }
    }
    let models = sel.models().len();
    let text = format!(
        "{}, {}, {} selected",
        plural(atoms, "atom"),
        plural(residues, "residue"),
        plural(models, "model")
    );
    s.log.info(text);
}

pub fn select(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if a.eat("clear") {
        a.finish()?;
        s.scene.selection.clear();
        return Ok(());
    }
    let mode = if a.eat("add") {
        1
    } else if a.eat("subtract") {
        2
    } else {
        0
    };
    let spec = a.spec()?;
    a.finish()?;
    if mode != 0 && spec.is_none() {
        return Err(CmdError::Usage("add/subtract needs a spec".into()));
    }
    let new = resolve(s, spec.as_ref());
    match mode {
        1 => s.scene.selection.union(&new),
        2 => s.scene.selection.subtract(&new),
        _ => s.scene.selection = new,
    }
    report(s);
    Ok(())
}

pub fn unselect(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let spec = a.spec()?;
    a.finish()?;
    match spec {
        None => s.scene.selection.clear(),
        Some(spec) => {
            let sel = spec.resolve(&s.scene);
            s.scene.selection.subtract(&sel);
        }
    }
    report(s);
    Ok(())
}
