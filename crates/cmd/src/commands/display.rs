//! show, hide, cartoon, ~cartoon, style

use flexview_core::structure::NONE;
use flexview_core::{AtomStyle, Selection};

use super::{require_models, resolve};
use crate::args::Args;
use crate::{CmdError, Session};

#[derive(Clone, Copy, PartialEq)]
enum What {
    Atoms,
    Cartoons,
    Models,
}

fn what(a: &mut Args) -> Result<What, CmdError> {
    let w = match a.take().map(|t| t.to_ascii_lowercase()) {
        None => What::Atoms,
        Some(t) => match t.as_str() {
            "atoms" | "a" => What::Atoms,
            "cartoons" | "cartoon" | "ribbons" | "c" => What::Cartoons,
            "models" | "m" => What::Models,
            _ => {
                return Err(CmdError::Usage(format!(
                    "expected atoms, cartoons or models, got \"{t}\""
                )));
            }
        },
    };
    a.finish()?;
    Ok(w)
}

fn set(s: &mut Session, sel: &Selection, what: What, on: bool) {
    for (id, mask) in sel.iter() {
        let Some(m) = s.scene.get_mut(id) else {
            continue;
        };
        match what {
            What::Models => m.shown = on,
            What::Atoms => {
                for (shown, &sel) in m.structure.display.atom_shown.iter_mut().zip(mask) {
                    if sel {
                        *shown = on;
                    }
                }
                // Showing atoms of a hidden model would do nothing visible.
                if on {
                    m.shown = true;
                }
            }
            What::Cartoons => {
                let st = &mut m.structure;
                for r in 0..st.residues.len() {
                    let p = st.residues.principal[r];
                    if p != NONE && mask[p as usize] {
                        st.display.ribbon_shown[r] = on;
                    }
                }
                if on {
                    m.shown = true;
                }
            }
        }
    }
}

pub fn show(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let sel = resolve(s, a.spec()?.as_ref());
    let w = what(a)?;
    require_models(&sel)?;
    set(s, &sel, w, true);
    Ok(())
}

pub fn hide(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let sel = resolve(s, a.spec()?.as_ref());
    let w = what(a)?;
    require_models(&sel)?;
    set(s, &sel, w, false);
    Ok(())
}

pub fn cartoon(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let on = !a.eat("hide");
    let sel = resolve(s, a.spec()?.as_ref());
    a.finish()?;
    require_models(&sel)?;
    set(s, &sel, What::Cartoons, on);
    Ok(())
}

pub fn uncartoon(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let sel = resolve(s, a.spec()?.as_ref());
    a.finish()?;
    require_models(&sel)?;
    set(s, &sel, What::Cartoons, false);
    Ok(())
}

pub fn style(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let sel = resolve(s, a.spec()?.as_ref());
    let name = a
        .take()
        .ok_or_else(|| CmdError::Usage("no style given".into()))?;
    a.finish()?;
    let style = match name.to_ascii_lowercase().as_str() {
        "stick" => AtomStyle::Stick,
        "ball" => AtomStyle::Ball,
        "sphere" => AtomStyle::Sphere,
        _ => return Err(CmdError::Usage(format!("unknown style \"{name}\""))),
    };
    require_models(&sel)?;
    for (id, mask) in sel.iter() {
        let Some(m) = s.scene.get_mut(id) else {
            continue;
        };
        for (st, &sel) in m.structure.display.atom_style.iter_mut().zip(mask) {
            if sel {
                *st = style;
            }
        }
    }
    Ok(())
}
