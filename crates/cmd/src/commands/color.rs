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
        Some("byattribute" | "byattr") => {
            a.take();
            return by_attribute(s, a);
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

/// `color bfactor [spec] [palette p] [range lo,hi|full] [atoms|cartoons]
/// [key true]`: `color byattribute bfactor`. Cartoons use each residue's
/// average B-factor. The default palette is blue-white-red over the full
/// range of the specified atoms; palettes with their own values (e.g.
/// `alphafold`) ignore the range.
fn bfactor(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    color_by_values(s, a, "bfactor")
}

/// `color byattribute name [spec] [palette p] [range lo,hi|full]
/// [noValueColor c] [atoms|cartoons] [key true]` (ChimeraX): color by a
/// residue attribute (loaded with `defattr` or built in: `bfactor`,
/// `occupancy`, `number`, `kdHydrophobicity`, …) or a model attribute
/// (scores such as `iptm`, or `plddt`, `rmsd`). `r:` / `m:` before the
/// name picks the level.
fn by_attribute(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let name = a
        .take()
        .ok_or_else(|| CmdError::Usage("no attribute name given".into()))?;
    color_by_values(s, a, &name)
}

/// Where values for `color byattribute` come from.
#[derive(Clone, Copy, PartialEq)]
enum Level {
    /// Per atom (`bfactor`, `occupancy`); cartoons use residue means.
    Atom,
    Residue,
    Model,
}

fn color_by_values(s: &mut Session, a: &mut Args, attr: &str) -> Result<(), CmdError> {
    use flexview_core::attributes::{has_residue_attr, model_value, residue_value};
    let (forced, name) = match attr.split_once(':') {
        Some(("r", n)) => (Some(Level::Residue), n),
        Some(("m", n)) => (Some(Level::Model), n),
        Some(("a", n)) => (Some(Level::Atom), n),
        _ => (None, attr),
    };
    let spec = a.spec()?;
    let mut palette = Palette::builtin("bluered").expect("builtin");
    let mut palette_name = "bluered".to_string();
    let mut range: Option<(f32, f32)> = None;
    let mut no_value: Option<Rgba> = None;
    let mut key: Option<bool> = None;
    let mut rest = Vec::new();
    while let Some(tok) = a.take() {
        let mut value = |what: &str| {
            a.take()
                .ok_or_else(|| CmdError::Usage(format!("missing {what}")))
        };
        match tok.to_ascii_lowercase().as_str() {
            "palette" => {
                let v = value("palette")?;
                palette = Palette::parse(&v)
                    .ok_or_else(|| CmdError::Usage(format!("unknown palette \"{v}\"")))?;
                palette_name = v;
            }
            "range" => {
                let v = value("range")?;
                if !v.eq_ignore_ascii_case("full") {
                    let (lo, hi) = v
                        .split_once(',')
                        .and_then(|(l, h)| Some((l.trim().parse().ok()?, h.trim().parse().ok()?)))
                        .ok_or_else(|| CmdError::Usage(format!("bad range \"{v}\"")))?;
                    range = Some((lo, hi));
                }
            }
            "novaluecolor" => {
                let v = value("color")?;
                no_value = Some(
                    parse_color(&v)
                        .ok_or_else(|| CmdError::Usage(format!("unknown color \"{v}\"")))?,
                );
            }
            "key" => key = Some(crate::args::parse_bool(&value("true or false")?)?),
            _ => rest.push(tok),
        }
    }
    let t = targets(&mut Args::new(rest))?;
    let sel = resolve(s, spec.as_ref());
    require_models(&sel)?;

    // The level: atom for B-factor/occupancy, else residue if any
    // specified structure has the attribute, else model.
    let lower = name.to_ascii_lowercase();
    let level = forced.unwrap_or_else(|| {
        if matches!(lower.as_str(), "bfactor" | "occupancy")
            && sel.iter().all(|(id, _)| {
                s.scene
                    .get(id)
                    .is_none_or(|m| !m.structure.residue_attrs.contains_key(name))
            })
        {
            Level::Atom
        } else if sel.iter().any(|(id, _)| {
            s.scene
                .get(id)
                .is_some_and(|m| has_residue_attr(&m.structure, name))
        }) {
            Level::Residue
        } else {
            Level::Model
        }
    });
    let atom_value = |st: &Structure, at: usize| -> f32 {
        match lower.as_str() {
            "occupancy" => st.atoms.occupancy[at],
            _ => st.atoms.bfactor[at],
        }
    };

    // Values per specified residue (and atom), and the range.
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut n_atoms, mut n_res, mut n_models, mut missing) = (0, 0, 0, 0);
    let mut values: Vec<(flexview_core::ModelId, Vec<Option<f32>>)> = Vec::new();
    for (id, mask) in sel.iter() {
        let Some(m) = s.scene.get(id) else { continue };
        let st = &m.structure;
        let model = (level == Level::Model)
            .then(|| model_value(m, name))
            .flatten();
        let mut res_values = vec![None; st.residues.len()];
        let mut any = false;
        for (r, slot) in res_values.iter_mut().enumerate() {
            if !st.residues.atoms(r).any(|i| mask[i]) {
                continue;
            }
            n_res += 1;
            let v = match level {
                Level::Atom => residue_value(st, &lower, r),
                Level::Residue => residue_value(st, name, r),
                Level::Model => model,
            };
            match v {
                Some(v) => {
                    *slot = Some(v);
                    any = true;
                    if level != Level::Atom {
                        lo = lo.min(v);
                        hi = hi.max(v);
                    }
                }
                None => missing += 1,
            }
        }
        for (i, &on) in mask.iter().enumerate() {
            if on {
                n_atoms += 1;
                if level == Level::Atom {
                    let v = atom_value(st, i);
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
        }
        if any {
            n_models += 1;
        }
        values.push((id, res_values));
    }
    if !lo.is_finite() {
        let mut known: Vec<String> = flexview_core::attributes::RESIDUE_BUILTINS
            .iter()
            .map(|s| s.to_string())
            .collect();
        for (id, _) in sel.iter() {
            if let Some(m) = s.scene.get(id) {
                known.extend(m.structure.residue_attrs.keys().cloned());
                known.extend(m.scores.keys().cloned());
            }
        }
        known.sort();
        known.dedup();
        return Err(CmdError::Failed(format!(
            "no specified residue or model has attribute \"{name}\" (known: {})",
            known.join(", ")
        )));
    }
    let stops = palette.stops(range.unwrap_or((lo, hi)));
    let lookup = |id: flexview_core::ModelId, r: usize| -> Option<f32> {
        values
            .iter()
            .find(|(m, _)| *m == id)
            .and_then(|(_, v)| v.get(r).copied().flatten())
    };
    // `paint` passes the structure, not the model: color model by model.
    for (id, mask) in sel.iter() {
        let mut one = Selection::new();
        one.set_mask(id, mask.to_vec());
        paint(
            s,
            &one,
            t,
            &|st, at| match level {
                Level::Atom => Some(Palette::map(&stops, atom_value(st, at))),
                _ => lookup(id, st.atoms.residue[at] as usize)
                    .map(|v| Palette::map(&stops, v))
                    .or(no_value),
            },
            &|_, r| lookup(id, r).map(|v| Palette::map(&stops, v)).or(no_value),
        );
    }
    let what = match level {
        Level::Atom => format!("atom {name}"),
        Level::Residue => format!("residue {name}"),
        Level::Model => format!("model {name}"),
    };
    let mut line = format!(
        "{}, {}, {what} range {} to {}",
        plural(n_atoms, "atom"),
        plural(n_res, "residue"),
        g3(lo),
        g3(hi)
    );
    if level == Level::Model {
        line.push_str(&format!(" ({} with a value)", plural(n_models, "model")));
    } else if level == Level::Residue && missing > 0 {
        line.push_str(&format!(", {missing} without a value"));
    }
    s.log.info(line);
    let title = if lower == "bfactor" && palette_name.eq_ignore_ascii_case("alphafold") {
        "pLDDT".to_string()
    } else {
        name.to_string()
    };
    set_key(s, title, stops, key);
    Ok(())
}

/// Remember the palette of a coloring as the color key; `show` changes
/// whether it is drawn (`None` keeps the current state).
pub(crate) fn set_key(s: &mut Session, title: String, stops: Vec<(f32, Rgba)>, show: Option<bool>) {
    let previous = s.scene.color_key.as_ref();
    s.scene.color_key = Some(flexview_core::attributes::ColorKey {
        title,
        stops,
        shown: show.unwrap_or(previous.is_some_and(|k| k.shown)),
        position: previous.map(|k| k.position).unwrap_or_default(),
    });
}

/// Three decimals for small ranges, as ChimeraX logs B-factor ranges.
fn g3(v: f32) -> String {
    format!("{v:.3}")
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
    set_key(s, "kdHydrophobicity".into(), stops, None);
    Ok(())
}
