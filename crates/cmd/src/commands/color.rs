//! color, rainbow

use flexview_core::color::{chain_color, parse_color};
use flexview_core::structure::{NONE, element_color};
use flexview_core::{Element, Palette, Rgba, Selection, Structure};

use super::{plural, require_models, resolve};
use crate::args::Args;
use crate::{CmdError, Session};

#[derive(Clone, Copy)]
struct Targets {
    atoms: bool,
    cartoons: bool,
}

/// Trailing `atoms` / `cartoons` words or `target ac` (ChimeraX letters).
fn targets(a: &mut Args) -> Result<Targets, CmdError> {
    let mut t = Targets {
        atoms: false,
        cartoons: false,
    };
    let mut any = false;
    while let Some(tok) = a.take() {
        any = true;
        match tok.to_ascii_lowercase().as_str() {
            "atoms" => t.atoms = true,
            "cartoons" | "cartoon" | "ribbons" => t.cartoons = true,
            "target" => {
                let v = a
                    .take()
                    .ok_or_else(|| CmdError::Usage("missing value for target".into()))?;
                for c in v.chars() {
                    match c {
                        'a' => t.atoms = true,
                        'c' | 'r' => t.cartoons = true,
                        _ => return Err(CmdError::Usage(format!("unknown target letter '{c}'"))),
                    }
                }
            }
            _ => return Err(CmdError::Usage(format!("unexpected \"{tok}\""))),
        }
    }
    if !any {
        t = Targets {
            atoms: true,
            cartoons: true,
        };
    }
    Ok(t)
}

/// Apply per-atom and per-residue colors to every selected model.
/// `atom_fn(structure, atom)` / `res_fn(structure, residue)` return the color.
fn paint(
    s: &mut Session,
    sel: &Selection,
    t: Targets,
    atom_fn: &dyn Fn(&Structure, usize) -> Option<Rgba>,
    res_fn: &dyn Fn(&Structure, usize) -> Option<Rgba>,
) {
    for (id, mask) in sel.iter() {
        let Some(m) = s.scene.get_mut(id) else {
            continue;
        };
        let st = &mut m.structure;
        if t.atoms {
            for (a, _) in mask.iter().enumerate().filter(|(_, sel)| **sel) {
                if let Some(c) = atom_fn(st, a) {
                    st.display.atom_color[a] = c;
                }
            }
        }
        if t.cartoons {
            // Residue colors take over surfaces colored per vertex.
            if let Some(x) = m.surface.as_mut() {
                x.vertex_colors = None;
                x.residue_colors = None;
            }
            let st = &mut m.structure;
            for r in 0..st.residues.len() {
                let p = st.residues.principal[r];
                if p != NONE && mask[p as usize] {
                    if let Some(c) = res_fn(st, r) {
                        st.display.ribbon_color[r] = c;
                    }
                }
            }
        }
    }
}

pub fn color(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let sub = a.peek().map(str::to_ascii_lowercase);
    match sub.as_deref() {
        Some("bfactor") => {
            a.take();
            return bfactor(s, a);
        }
        Some("byhydrophobicity" | "byhydro") => {
            a.take();
            return by_hydrophobicity(s, a);
        }
        Some("bychain") => {
            a.take();
            let sel = resolve(s, a.spec()?.as_ref());
            let t = targets(a)?;
            let chain = |st: &Structure, r: usize| {
                Some(chain_color(
                    st.chains.id[st.residues.chain[r] as usize].as_str(),
                ))
            };
            paint(
                s,
                &sel,
                t,
                &|st, at| chain(st, st.atoms.residue[at] as usize),
                &chain,
            );
            return Ok(());
        }
        Some("byelement" | "byelem" | "byhetero" | "byhet") => {
            a.take();
            let het_only = sub.as_deref().is_some_and(|x| x.starts_with("byhet"));
            let sel = resolve(s, a.spec()?.as_ref());
            a.finish()?;
            let t = Targets {
                atoms: true,
                cartoons: false,
            };
            paint(
                s,
                &sel,
                t,
                &|st, at| {
                    let el = st.atoms.element[at];
                    (!het_only || el != Element::C).then(|| element_color(el))
                },
                &|_, _| None,
            );
            return Ok(());
        }
        _ => {}
    }

    // `#808080` is also a valid model spec; as the last word it is the color.
    let is_hex = |t: &str| {
        t.strip_prefix('#').is_some_and(|h| {
            matches!(h.len(), 3 | 6 | 8) && h.chars().all(|c| c.is_ascii_hexdigit())
        })
    };
    let spec = a.spec_before_value(is_hex)?;
    let name = a
        .take()
        .ok_or_else(|| CmdError::Usage("no color given".into()))?;
    let c =
        parse_color(&name).ok_or_else(|| CmdError::Usage(format!("unknown color \"{name}\"")))?;
    let t = targets(a)?;
    let sel = resolve(s, spec.as_ref());
    require_models(&sel)?;
    paint(s, &sel, t, &|_, _| Some(c), &|_, _| Some(c));
    super::volume::color_maps(s, &sel.models(), c);
    Ok(())
}

/// `color bfactor [spec] [palette p] [range lo,hi|full] [atoms|cartoons]`.
/// Cartoons use each residue's average B-factor. The default palette is
/// blue-white-red over the full range of the specified atoms; palettes with
/// their own values (e.g. `alphafold`) ignore the range.
fn bfactor(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let spec = a.spec()?;
    let mut palette = Palette::builtin("bluered").expect("builtin");
    let mut range: Option<(f32, f32)> = None;
    let mut rest = Vec::new();
    while let Some(tok) = a.take() {
        match tok.to_ascii_lowercase().as_str() {
            "palette" => {
                let v = a
                    .take()
                    .ok_or_else(|| CmdError::Usage("missing palette".into()))?;
                palette = Palette::parse(&v)
                    .ok_or_else(|| CmdError::Usage(format!("unknown palette \"{v}\"")))?;
            }
            "range" => {
                let v = a
                    .take()
                    .ok_or_else(|| CmdError::Usage("missing range".into()))?;
                if !v.eq_ignore_ascii_case("full") {
                    let (lo, hi) = v
                        .split_once(',')
                        .and_then(|(l, h)| Some((l.trim().parse().ok()?, h.trim().parse().ok()?)))
                        .ok_or_else(|| CmdError::Usage(format!("bad range \"{v}\"")))?;
                    range = Some((lo, hi));
                }
            }
            _ => rest.push(tok),
        }
    }
    let t = targets(&mut Args::new(rest))?;
    let sel = resolve(s, spec.as_ref());
    require_models(&sel)?;

    let (mut lo, mut hi, mut n_atoms, mut n_res) = (f32::INFINITY, f32::NEG_INFINITY, 0, 0);
    for (id, mask) in sel.iter() {
        let st = &s.scene.get(id).expect("resolved model exists").structure;
        for (i, &b) in st.atoms.bfactor.iter().enumerate() {
            if mask[i] {
                lo = lo.min(b);
                hi = hi.max(b);
                n_atoms += 1;
            }
        }
        n_res += (0..st.residues.len())
            .filter(|&r| st.residues.atoms(r).any(|i| mask[i]))
            .count();
    }
    let stops = palette.stops(range.unwrap_or((lo, hi)));
    let res_avg = |st: &Structure, r: usize| {
        let atoms = st.residues.atoms(r);
        let n = atoms.len().max(1) as f32;
        st.atoms.bfactor[atoms].iter().sum::<f32>() / n
    };
    paint(
        s,
        &sel,
        t,
        &|st, at| Some(Palette::map(&stops, st.atoms.bfactor[at])),
        &|st, r| Some(Palette::map(&stops, res_avg(st, r))),
    );
    s.log.info(format!(
        "{}, {}, atom bfactor range {lo:.3} to {hi:.3}",
        plural(n_atoms, "atom"),
        plural(n_res, "residue")
    ));
    Ok(())
}

/// Color each polymer chain along its sequence (default palette `rainbow`,
/// blue at the N-terminus to red at the C-terminus).
pub fn rainbow(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let spec = a.spec()?;
    let kw = a.keywords(&["palette"])?;
    let palette = match kw.str("palette") {
        Some(p) => {
            Palette::parse(p).ok_or_else(|| CmdError::Usage(format!("unknown palette \"{p}\"")))?
        }
        None => Palette::builtin("rainbow").expect("builtin"),
    };
    let stops = palette.stops((0.0, 1.0));
    let sel = resolve(s, spec.as_ref());
    require_models(&sel)?;
    for (id, mask) in sel.iter() {
        let Some(m) = s.scene.get_mut(id) else {
            continue;
        };
        let st = &mut m.structure;
        for c in 0..st.chains.len() {
            let res: Vec<usize> = st
                .chains
                .residues(c)
                .filter(|&r| {
                    let p = st.residues.principal[r];
                    p != NONE && mask[p as usize]
                })
                .collect();
            let denom = (res.len().max(2) - 1) as f32;
            for (i, &r) in res.iter().enumerate() {
                let color = Palette::map(&stops, i as f32 / denom);
                st.display.ribbon_color[r] = color;
                for at in st.residues.atoms(r) {
                    if mask[at] {
                        st.display.atom_color[at] = color;
                    }
                }
            }
        }
    }
    Ok(())
}

/// `color byhydrophobicity [spec] [palette lipophilicity] [range -4.5,4.5]
/// [atoms|cartoons]`: amino acids by Kyte–Doolittle hydropathy (ChimeraX:
/// `color byattribute kdHydrophobicity palette lipophilicity`). Molecular
/// surfaces follow the residue colors.
fn by_hydrophobicity(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    use flexview_core::coulombic::kd_hydrophobicity;
    let spec = a.spec()?;
    // palette / range keywords; the remaining words are targets.
    let (mut palette_name, mut range_text) = (None, None);
    let mut rest = Vec::new();
    while let Some(tok) = a.take() {
        match tok.to_ascii_lowercase().as_str() {
            "palette" => palette_name = a.take(),
            "range" => range_text = a.take(),
            _ => rest.push(tok),
        }
    }
    let t = targets(&mut Args::new(rest))?;
    let name = palette_name.as_deref().unwrap_or("lipophilicity");
    let palette = Palette::builtin(name)
        .ok_or_else(|| CmdError::Usage(format!("unknown palette \"{name}\"")))?;
    let range = match range_text.as_deref() {
        None => (-4.5, 4.5),
        Some(r) => {
            let v: Vec<f32> = r.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            match v.as_slice() {
                [lo, hi] if lo < hi => (*lo, *hi),
                _ => return Err(CmdError::Usage("range is low,high".into())),
            }
        }
    };
    let stops = palette.stops(range);
    let sel = resolve(s, spec.as_ref());
    require_models(&sel)?;
    let of_residue = |st: &Structure, r: usize| {
        kd_hydrophobicity(st.residues.name[r].as_str()).map(|v| Palette::map(&stops, v))
    };
    paint(
        s,
        &sel,
        t,
        &|st, at| of_residue(st, st.atoms.residue[at] as usize),
        &of_residue,
    );
    Ok(())
}
