//! morph: a trajectory between conformations, as submodels played with
//! `mseries`.

use std::collections::HashMap;

use flexview_core::glam::{Quat, Vec3};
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

/// `morph spec [frames 20] [method corkscrew|linear] [play true]
/// [pauseFrames 2]` (ChimeraX): frames
/// interpolated between the specified models in order, over the atoms all of them have (matched by
/// chain, residue number and atom name). Adds the frames as submodels
/// `#n.1`, `#n.2`, … with the first model's display, hides the inputs and
/// plays the frames as a model series. `corkscrew` (default): each chain's
/// core moves rigidly along a screw path (rotation about its center plus a
/// shift), the rest linearly in the chain's frame; `linear`: straight
/// lines. **Δ** chains are the rigid units (ChimeraX finds rigid segments
/// within chains).
pub fn morph(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let spec = a.spec()?;
    let kw = a.keywords(&["frames", "play", "pauseFrames", "method"])?;
    let corkscrew = match kw.str("method").map(str::to_ascii_lowercase).as_deref() {
        None | Some("corkscrew") => true,
        Some("linear") => false,
        Some(m) => {
            return Err(CmdError::Usage(format!(
                "method is corkscrew or linear, not \"{m}\""
            )));
        }
    };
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
    // Corkscrew: per chain, the rigid motion of its core between frames
    // (rotation about its center, translation), and the rest linearly in
    // the chain's moving frame.
    let chain_of: Vec<usize> = (0..template.atoms.len())
        .map(|a| template.chain_of_atom(a))
        .collect();
    let screws: Option<Vec<(Vec<Screw>, Vec<Vec3>)>> = corkscrew.then(|| {
        (0..ids.len() - 1)
            .map(|seg| {
                segment_screws(
                    &coords[seg],
                    &coords[seg + 1],
                    &chain_of,
                    template.chains.len(),
                )
            })
            .collect()
    });
    let mut structures = Vec::new();
    for seg in 0..ids.len() - 1 {
        let last = seg == ids.len() - 2;
        for f in 0..frames + usize::from(last) {
            let t = f as f32 / frames as f32;
            let mut st = template.clone();
            match &screws {
                Some(screws) => {
                    for (k, c) in st.atoms.coord.iter_mut().enumerate() {
                        let (screw, local) = &screws[seg];
                        *c = screw[chain_of[k]].at(t, coords[seg][k] + local[k] * t);
                    }
                }
                None => {
                    for (k, c) in st.atoms.coord.iter_mut().enumerate() {
                        *c = coords[seg][k].lerp(coords[seg + 1][k], t);
                    }
                }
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

/// Rigid motion of one chain over a morph segment: rotation `q` about
/// `center` (the chain's position at the start), then a shift.
#[derive(Clone, Copy)]
struct Screw {
    center: Vec3,
    q: Quat,
    shift: Vec3,
}

impl Screw {
    const IDENTITY: Screw = Screw {
        center: Vec3::ZERO,
        q: Quat::IDENTITY,
        shift: Vec3::ZERO,
    };

    /// The motion at fraction `t` applied to `p`.
    fn at(&self, t: f32, p: Vec3) -> Vec3 {
        let r = Quat::IDENTITY.slerp(self.q, t);
        self.center + self.shift * t + r * (p - self.center)
    }

    /// The whole motion's inverse applied to `p`.
    fn inverse(&self, p: Vec3) -> Vec3 {
        self.center + self.q.inverse() * (p - self.center - self.shift)
    }
}

/// Per chain, the core superposition from `a` to `b` as a screw, and per
/// atom the remaining displacement in the chain's frame (so frame t is
/// `screw.at(t, a + t * local)`, exactly `b` at t = 1).
fn segment_screws(
    a: &[Vec3],
    b: &[Vec3],
    chain_of: &[usize],
    chains: usize,
) -> (Vec<Screw>, Vec<Vec3>) {
    let mut screws = vec![Screw::IDENTITY; chains];
    for (c, screw) in screws.iter_mut().enumerate() {
        let idx: Vec<usize> = (0..a.len()).filter(|&k| chain_of[k] == c).collect();
        if idx.len() < 3 {
            continue;
        }
        let pa: Vec<Vec3> = idx.iter().map(|&k| a[k]).collect();
        let pb: Vec<Vec3> = idx.iter().map(|&k| b[k]).collect();
        // The core (pairs within 2 Å after fitting) moves rigidly.
        let t = flexview_align::superpose::superpose_pruned(&pa, &pb, 2.0)
            .map(|p| p.transform)
            .or_else(|| flexview_align::superpose::superpose(&pa, &pb).map(|x| x.0));
        let Some(t) = t else { continue };
        let center = pa.iter().copied().sum::<Vec3>() / pa.len() as f32;
        let q = Quat::from_mat3a(&t.matrix3).normalize();
        *screw = Screw {
            center,
            q,
            shift: t.transform_point3(center) - center,
        };
    }
    let local = (0..a.len())
        .map(|k| screws[chain_of[k]].inverse(b[k]) - a[k])
        .collect();
    (screws, local)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corkscrew_keeps_a_rotating_chain_rigid() {
        // A rod turned 90° about z: linear interpolation shrinks it at
        // the midpoint, the screw keeps its length.
        let a: Vec<Vec3> = (0..10)
            .map(|i| Vec3::new(i as f32 * 1.5, 0.0, 0.0))
            .collect();
        let rot = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let b: Vec<Vec3> = a
            .iter()
            .map(|&p| rot * p + Vec3::new(5.0, 2.0, 0.0))
            .collect();
        let chain = vec![0; a.len()];
        let (screws, local) = segment_screws(&a, &b, &chain, 1);
        let frame = |t: f32| -> Vec<Vec3> {
            a.iter()
                .zip(&local)
                .map(|(&p, &d)| screws[0].at(t, p + d * t))
                .collect()
        };
        let len = |v: &[Vec3]| v[0].distance(v[9]);
        assert!((len(&frame(0.5)) - len(&a)).abs() < 1e-3);
        for (p, q) in frame(1.0).iter().zip(&b) {
            assert!(p.distance(*q) < 1e-3);
        }
        for (p, q) in frame(0.0).iter().zip(&a) {
            assert!(p.distance(*q) < 1e-4);
        }
        let linear_mid: Vec<Vec3> = a.iter().zip(&b).map(|(p, q)| p.lerp(*q, 0.5)).collect();
        assert!(len(&linear_mid) < len(&a) * 0.8);
    }
}
