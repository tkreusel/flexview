//! morph: a trajectory between conformations, as submodels played with
//! `mseries`.

use std::collections::HashMap;

use flexview_core::glam::Vec3;
use flexview_core::{ModelId, Structure};

use super::{id_list, plural, resolve};
use crate::args::{Args, parse_bool};
use crate::{CmdError, Session};

/// Atom identity across conformations: chain, residue number, insertion
/// code, atom name.
type AtomKey = (String, i32, u8, String);

fn keys(st: &Structure) -> Vec<AtomKey> {
    (0..st.atoms.len())
        .map(|a| {
            let r = st.atoms.residue[a] as usize;
            (
                st.chains.id[st.residues.chain[r] as usize]
                    .as_str()
                    .trim()
                    .to_string(),
                st.residues.number[r],
                st.residues.insertion[r],
                st.atoms.name[a].as_str().to_string(),
            )
        })
        .collect()
}

/// `morph spec [frames 20] [play true] [pauseFrames 2]` (ChimeraX): frames
/// interpolated between the specified models in order (scene coordinates,
/// so superpose them first), over the atoms all of them have (matched by
/// chain, residue number and atom name). Adds the frames as submodels
/// `#n.1`, `#n.2`, … with the first model's display, hides the inputs and
/// plays the frames as a model series. **Δ** linear interpolation of
/// atom positions (ChimeraX moves rigid segments along screw paths).
pub fn morph(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let spec = a.spec()?;
    let kw = a.keywords(&["frames", "play", "pauseFrames"])?;
    let frames: usize = kw.parse("frames")?.unwrap_or(20);
    let pause: u32 = kw.parse("pauseFrames")?.unwrap_or(2);
    let play = kw.str("play").map(parse_bool).transpose()?.unwrap_or(true);
    if frames == 0 || pause == 0 {
        return Err(CmdError::Usage(
            "frames and pauseFrames must be at least 1".into(),
        ));
    }
    let ids: Vec<ModelId> = resolve(s, spec.as_ref())
        .models()
        .into_iter()
        .filter(|id| {
            s.scene
                .get(*id)
                .is_some_and(|m| m.volume.is_none() && !m.structure.atoms.is_empty())
        })
        .collect();
    if ids.len() < 2 {
        return Err(CmdError::Failed("morph needs at least 2 structures".into()));
    }
    // Atoms every model has, in the first model's order.
    let models: Vec<&flexview_core::Model> = ids.iter().filter_map(|id| s.scene.get(*id)).collect();
    let first = &models[0].structure;
    let first_keys = keys(first);
    let first_atoms = first.atoms.len();
    let maps: Vec<HashMap<AtomKey, usize>> = models[1..]
        .iter()
        .map(|m| {
            keys(&m.structure)
                .into_iter()
                .enumerate()
                .map(|(i, k)| (k, i))
                .collect()
        })
        .collect();
    let mask: Vec<bool> = first_keys
        .iter()
        .map(|k| maps.iter().all(|m| m.contains_key(k)))
        .collect();
    let common: Vec<usize> = (0..mask.len()).filter(|&i| mask[i]).collect();
    if common.len() < 3 {
        return Err(CmdError::Failed(
            "the models have fewer than 3 atoms in common (same chain, residue number and atom name)"
                .into(),
        ));
    }
    // Scene coordinates of the common atoms in each model.
    let coords: Vec<Vec<Vec3>> = models
        .iter()
        .enumerate()
        .map(|(k, m)| {
            common
                .iter()
                .map(|&i| {
                    let a = if k == 0 {
                        i
                    } else {
                        maps[k - 1][&first_keys[i]]
                    };
                    m.scene_coord(a)
                })
                .collect()
        })
        .collect();
    let mut template = first.subset(&mask);
    template.name = format!("morph {}", id_list(&ids));
    let display = template.display.clone();
    let mut structures = Vec::new();
    for seg in 0..ids.len() - 1 {
        let last = seg == ids.len() - 2;
        for f in 0..frames + usize::from(last) {
            let t = f as f32 / frames as f32;
            let mut st = template.clone();
            for (k, c) in st.atoms.coord.iter_mut().enumerate() {
                *c = coords[seg][k].lerp(coords[seg + 1][k], t);
            }
            structures.push(st);
        }
    }
    let total = structures.len();
    let new_ids = s.scene.add_models(structures);
    for (k, &id) in new_ids.iter().enumerate() {
        if let Some(m) = s.scene.get_mut(id) {
            m.structure.display = display.clone();
        }
        s.scene.set_shown(id, k == 0);
    }
    for &id in &ids {
        s.scene.set_shown(id, false);
    }
    let mut line = format!(
        "Morph {} in {} as {} ({} of {} atoms in common)",
        id_list(&ids),
        plural(total, "frame"),
        id_list(&new_ids),
        common.len(),
        first_atoms
    );
    if common.len() * 2 < first_atoms {
        line.push_str("; fewer than half the atoms match: are these the same molecule?");
    }
    s.log.info(line);
    if play {
        crate::run(
            s,
            &format!("mseries {} pauseFrames {pause}", id_list(&new_ids)),
        )?;
    }
    Ok(())
}
