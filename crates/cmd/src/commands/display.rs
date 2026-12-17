//! show, hide, cartoon, ~cartoon, style

use flexview_core::structure::NONE;
use flexview_core::{AtomStyle, Selection};

use super::{require_models, resolve};
use crate::args::Args;
use crate::{CmdError, Session};

#[derive(Clone, Copy, PartialEq)]
enum What {
    Atoms,
    /// Atoms plus a style (`show :10 sticks`, a flexview shorthand for
    /// `show :10 atoms; style :10 stick`).
    Styled(AtomStyle),
    Cartoons,
    Surfaces,
    Models,
}

/// Parse an atom style word: ChimeraX's `stick`, `ball`, `sphere` plus
/// plurals and common spellings.
fn style_word(w: &str) -> Option<AtomStyle> {
    Some(match w {
        "stick" | "sticks" => AtomStyle::Stick,
        "ball" | "balls" | "ball+stick" | "ballandstick" | "ball-and-stick" | "ball&stick" => {
            AtomStyle::Ball
        }
        "sphere" | "spheres" | "spacefilling" | "space-filling" | "cpk" => AtomStyle::Sphere,
        _ => return None,
    })
}

fn what(a: &mut Args) -> Result<What, CmdError> {
    let w = match a.take().map(|t| t.to_ascii_lowercase()) {
        None => What::Atoms,
        Some(t) => match t.as_str() {
            "atoms" | "atom" | "a" => What::Atoms,
            "cartoons" | "cartoon" | "ribbons" | "ribbon" | "c" | "r" => What::Cartoons,
            "surfaces" | "surface" | "s" => What::Surfaces,
            "models" | "model" | "m" => What::Models,
            w => match style_word(w) {
                Some(st) => What::Styled(st),
                None => {
                    return Err(CmdError::Usage(format!(
                        "expected atoms, sticks, spheres, balls, cartoons, surfaces or models, got \"{t}\""
                    )));
                }
            },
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
            // Handled by the callers (surfaces are made by `surface`).
            What::Surfaces => {}
            What::Atoms | What::Styled(_) => {
                if let (What::Styled(style), true) = (what, on) {
                    for (st, &sel) in m.structure.display.atom_style.iter_mut().zip(mask) {
                        if sel {
                            *st = style;
                        }
                    }
                }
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
    show_or_hide(s, a, true)
}

pub fn hide(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    show_or_hide(s, a, false)
}

fn show_or_hide(s: &mut Session, a: &mut Args, on: bool) -> Result<(), CmdError> {
    let (spec, text) = match a.spec_with_text()? {
        Some((spec, text)) => (Some(spec), text),
        None => (None, String::new()),
    };
    let sel = resolve(s, spec.as_ref());
    let w = what(a)?;
    if w == What::Surfaces {
        let verb = if on { "surface" } else { "surface hide" };
        return crate::run(s, &format!("{verb} {text}"));
    }
    require_models(&sel)?;
    set(s, &sel, w, on);
    Ok(())
}

pub fn cartoon(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if a.eat("style") {
        return cartoon_style(s, a);
    }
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
    let style = style_word(&name.to_ascii_lowercase()).ok_or_else(|| {
        CmdError::Usage(format!("unknown style \"{name}\" (stick, ball, sphere)"))
    })?;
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

/// `cartoon style [spec] [width w] [thickness t] [xsection oval|rectangle|barbell]
/// [arrows bool] [arrowsHelix bool] [arrowScale s] [modeHelix default|tube]
/// [radius r|auto]` (ChimeraX). Options apply to the kinds of secondary
/// structure (helix, strand, coil, nucleic) that the specified residues
/// include; with no options, report the current style.
pub fn cartoon_style(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    use flexview_core::{HelixMode, ResidueKind, SecStruct, XSection};
    let spec = a.spec()?;
    let kw = a.keywords(&[
        "width",
        "thickness",
        "xsection",
        "arrows",
        "arrowsHelix",
        "arrowScale",
        "modeHelix",
        "radius",
    ])?;
    let positive = |key: &str| -> Result<Option<f32>, CmdError> {
        match kw.parse::<f32>(key)? {
            Some(v) if !(v > 0.0 && v.is_finite()) => {
                Err(CmdError::Usage(format!("{key} must be positive")))
            }
            v => Ok(v),
        }
    };
    let width = positive("width")?;
    let thickness = positive("thickness")?;
    let arrow_scale = positive("arrowScale")?;
    let bool_kw = |key: &str| kw.str(key).map(crate::args::parse_bool).transpose();
    let arrows = bool_kw("arrows")?;
    let arrows_helix = bool_kw("arrowsHelix")?;
    let xsection = match kw.str("xsection").map(str::to_ascii_lowercase).as_deref() {
        None => None,
        Some("oval" | "round") => Some(XSection::Oval),
        Some("rectangle" | "square") => Some(XSection::Rectangle),
        Some("barbell" | "piping") => Some(XSection::Barbell),
        Some(x) => {
            return Err(CmdError::Usage(format!(
                "xsection \"{x}\": oval, rectangle or barbell"
            )));
        }
    };
    let mode = match kw.str("modeHelix").map(str::to_ascii_lowercase).as_deref() {
        None => None,
        Some("default") => Some(HelixMode::Default),
        Some("tube") => Some(HelixMode::Tube),
        Some(x) => {
            return Err(CmdError::Usage(format!(
                "modeHelix \"{x}\": default or tube"
            )));
        }
    };
    let radius = match kw.str("radius") {
        None => None,
        Some(r) if r.eq_ignore_ascii_case("auto") => Some(None),
        Some(_) => Some(positive("radius")?),
    };
    let report = [
        width.is_some(),
        thickness.is_some(),
        arrow_scale.is_some(),
        arrows.is_some(),
        arrows_helix.is_some(),
        xsection.is_some(),
        mode.is_some(),
        radius.is_some(),
    ]
    .iter()
    .all(|set| !set);

    let sel = resolve(s, spec.as_ref());
    require_models(&sel)?;
    let mut lines = Vec::new();
    for (id, mask) in sel.iter() {
        let Some(m) = s.scene.get(id) else { continue };
        let st = &m.structure;
        if st.residues.is_empty() {
            continue;
        }
        if report {
            let y = |b: bool| if b { "True" } else { "False" };
            let xs = |x: XSection| match x {
                XSection::Oval => "oval",
                XSection::Rectangle => "rectangle",
                XSection::Barbell => "barbell",
            };
            let st = &st.display.ribbon_style;
            let mode = match st.helix_mode {
                HelixMode::Default => "default",
                HelixMode::Tube => "tube",
            };
            lines.push(format!("{id}"));
            for (name, ss, arrow) in [("helix", &st.helix, true), ("strand", &st.strand, true)] {
                lines.push(format!(
                    "  - {name}{} xsection={} width={:.2} height={:.2} arrow={} arrow scale={:.2}",
                    if name == "helix" {
                        format!(" mode={mode}")
                    } else {
                        String::new()
                    },
                    xs(ss.xsection),
                    ss.width,
                    ss.thickness,
                    y(ss.arrow && arrow),
                    ss.arrow_scale
                ));
            }
            lines.push(format!(
                "  - coil xsection={} width={:.2} height={:.2}",
                xs(st.coil.xsection),
                st.coil.thickness,
                st.coil.thickness
            ));
            lines.push(format!(
                "  - nucleic xsection={} width={:.2} height={:.2}",
                xs(st.nucleic.xsection),
                st.nucleic.width,
                st.nucleic.thickness
            ));
            if st.helix_mode == HelixMode::Tube {
                lines.push(format!(
                    "  - tube radius={}",
                    st.tube_radius
                        .map_or("auto".to_string(), |r| format!("{r:.2}"))
                ));
            }
            continue;
        }
        // Which kinds of secondary structure the specified residues include.
        let (mut helix, mut strand, mut coil, mut nucleic) = (false, false, false, false);
        for r in 0..st.residues.len() {
            if !st.residues.atoms(r).any(|a| mask[a]) {
                continue;
            }
            match (st.residues.kind[r], st.residues.ss[r]) {
                (ResidueKind::Nucleic, _) => nucleic = true,
                (ResidueKind::Protein, SecStruct::Helix) => helix = true,
                (ResidueKind::Protein, SecStruct::Strand) => strand = true,
                (ResidueKind::Protein, _) => coil = true,
                _ => {}
            }
        }
        let m = s.scene.get_mut(id).expect("model");
        let style = &mut m.structure.display.ribbon_style;
        for (on, ss, arrow) in [
            (helix, &mut style.helix, arrows_helix),
            (strand, &mut style.strand, arrows),
            (nucleic, &mut style.nucleic, None),
        ] {
            if !on {
                continue;
            }
            if let Some(w) = width {
                ss.width = w;
            }
            if let Some(t) = thickness {
                ss.thickness = t;
            }
            if let Some(x) = xsection {
                ss.xsection = x;
            }
            if let Some(v) = arrow {
                ss.arrow = v;
            }
            if let Some(v) = arrow_scale {
                ss.arrow_scale = v;
            }
        }
        // Coil backbones are round or square tubes.
        if coil {
            if let Some(t) = thickness {
                style.coil.thickness = t;
                style.coil.width = t;
            }
            if let Some(x) = xsection.filter(|x| *x != XSection::Barbell) {
                style.coil.xsection = x;
            }
        }
        if helix {
            if let Some(v) = mode {
                style.helix_mode = v;
            }
            if let Some(r) = radius {
                style.tube_radius = r;
            }
        }
    }
    if report {
        s.log.info(lines.join("\n"));
    }
    Ok(())
}

/// `nucleotides [spec] ladder|off` (ChimeraX, reduced): show the bases of
/// the specified nucleic acid residues as ladder rungs and stubs along the
/// cartoon (default), or not at all. Only residues whose cartoon is shown
/// have a ladder.
pub fn nucleotides(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    use flexview_core::ResidueKind;
    let sel = resolve(s, a.spec()?.as_ref());
    let on = match a.take().map(|t| t.to_ascii_lowercase()).as_deref() {
        None | Some("ladder" | "stubs") => true,
        Some("off" | "hide" | "none") => false,
        Some(x) => {
            return Err(CmdError::Usage(format!(
                "unknown representation \"{x}\" (ladder, off)"
            )));
        }
    };
    a.finish()?;
    require_models(&sel)?;
    for (id, mask) in sel.iter() {
        let Some(m) = s.scene.get_mut(id) else {
            continue;
        };
        let st = &mut m.structure;
        if st.display.ladder_shown.len() != st.residues.len() {
            st.display.ladder_shown.resize(st.residues.len(), false);
        }
        for r in 0..st.residues.len() {
            if st.residues.kind[r] == ResidueKind::Nucleic && st.residues.atoms(r).any(|x| mask[x])
            {
                st.display.ladder_shown[r] = on;
            }
        }
        if on {
            m.shown = true;
        }
    }
    Ok(())
}
