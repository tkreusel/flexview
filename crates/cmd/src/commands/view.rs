//! view, turn, tile

use flexview_core::atomspec::Spec;
use flexview_core::glam::{Affine3A, Vec3};
use flexview_core::motion::{Motion, MotionKind};
use flexview_core::scene::union_spheres;
use flexview_core::{ModelId, Sphere};

use super::{plural, require_models, resolve};
use crate::args::Args;
use crate::{CmdError, Session};

/// Margin so fitted models do not touch the window edge.
const VIEW_PAD: f32 = 1.05;

pub fn view(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    // `view orient` (ChimeraX): look down the scene z axis, x to the
    // right, and fit everything shown; undoes rotating the view.
    if a.eat("orient") {
        a.finish()?;
        s.scene.camera.rotation = flexview_core::glam::Quat::IDENTITY;
        if let Some(sp) = s.scene.bounds(None) {
            s.scene.camera.fit(Sphere {
                radius: sp.radius * VIEW_PAD,
                ..sp
            });
        }
        return Ok(());
    }
    let spec = a.spec()?;
    a.finish()?;
    let sphere = match spec {
        None => s.scene.bounds(None),
        Some(spec) => {
            let sel = resolve(s, Some(&spec));
            require_models(&sel)?;
            let spheres: Vec<Sphere> = sel
                .iter()
                .filter_map(|(id, mask)| {
                    let m = s.scene.get(id)?;
                    if m.volume.is_some() {
                        return m.bounds();
                    }
                    m.structure.bounds(&m.position, Some(mask))
                })
                .collect();
            union_spheres(&spheres)
        }
    };
    if let Some(sp) = sphere {
        s.scene.camera.fit(Sphere {
            radius: sp.radius * VIEW_PAD,
            ..sp
        });
    }
    Ok(())
}

/// Optional positional `[axis] [amount] [frames]`, then keywords `models`
/// and `center`, shared by turn, move and roll.
struct MotionArgs {
    axis: Vec3,
    amount: f32,
    frames: Option<u32>,
    models: Option<Vec<ModelId>>,
    center: Option<Vec3>,
}

fn motion_args(
    s: &Session,
    a: &mut Args,
    default_amount: f32,
    default_frames: Option<u32>,
) -> Result<MotionArgs, CmdError> {
    let axis = match a.peek().and_then(parse_axis) {
        Some(axis) => {
            a.take();
            axis
        }
        None => Vec3::Y,
    };
    let number = |a: &mut Args| -> Option<f32> {
        let v = a.peek()?.parse::<f32>().ok()?;
        a.take();
        Some(v)
    };
    let amount = number(a).unwrap_or(default_amount);
    let frames = match number(a) {
        Some(f) if f >= 1.0 && f.fract() == 0.0 => Some(f as u32),
        Some(f) => {
            return Err(CmdError::Usage(format!(
                "frames must be a whole number ≥ 1, got {f}"
            )));
        }
        None => default_frames,
    };
    let kw = a.keywords(&["models", "center", "coordinateSystem"])?;
    let models = match kw.str("models") {
        None => None,
        Some(spec) => {
            let spec = flexview_core::atomspec::parse(spec)?;
            Some(require_models(&resolve(s, Some(&spec)))?)
        }
    };
    let center = match kw.str("center") {
        None => None,
        Some(c) => Some(match parse_point(c) {
            Some(p) => p,
            None => {
                let spec = flexview_core::atomspec::parse(c)?;
                spec_bounds(s, &spec)?
                    .ok_or_else(|| CmdError::Failed("center spec has no atoms".into()))?
                    .center
            }
        }),
    };
    Ok(MotionArgs {
        axis,
        amount,
        frames,
        models,
        center,
    })
}

fn parse_point(t: &str) -> Option<Vec3> {
    let v: Vec<f32> = t
        .split(',')
        .map(|c| c.parse().ok())
        .collect::<Option<_>>()?;
    match v.as_slice() {
        [x, y, z] => Some(Vec3::new(*x, *y, *z)),
        _ => None,
    }
}

fn spec_bounds(s: &Session, spec: &Spec) -> Result<Option<Sphere>, CmdError> {
    let sel = resolve(s, Some(spec));
    require_models(&sel)?;
    let spheres: Vec<Sphere> = sel
        .iter()
        .filter_map(|(id, mask)| {
            let m = s.scene.get(id)?;
            m.structure.bounds(&m.position, Some(mask))
        })
        .collect();
    Ok(union_spheres(&spheres))
}

/// Apply now (one frame) or queue for the app to run over `frames` frames.
fn start(s: &mut Session, kind: MotionKind, m: MotionArgs) {
    let motion = Motion {
        kind,
        frames: m.frames,
        models: m.models,
        center: m.center,
    };
    if motion.frames == Some(1) {
        s.scene.apply_motion(&motion);
    } else {
        s.scene.motions.push(motion);
    }
}

/// `turn [axis] [angle] [frames] [models spec] [center x,y,z|spec]`:
/// rotate by `angle` degrees per frame about a screen axis (x right, y up,
/// z toward the viewer; default y 90, one frame), as in ChimeraX.
pub fn turn(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let m = motion_args(s, a, 90.0, Some(1))?;
    let angle = m.amount.to_radians();
    start(
        s,
        MotionKind::Turn {
            axis: m.axis,
            angle,
        },
        m,
    );
    Ok(())
}

/// `roll [axis] [angle] [frames] [models spec] [center …]`: like `turn`
/// with 1.5° per frame, until `stop` unless frames are given.
pub fn roll(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let m = motion_args(s, a, 1.5, None)?;
    let angle = m.amount.to_radians();
    start(
        s,
        MotionKind::Turn {
            axis: m.axis,
            angle,
        },
        m,
    );
    Ok(())
}

/// `move axis distance [frames] [models spec]`: shift by `distance` Å per
/// frame along a screen axis (positive x moves the scene right).
pub fn move_(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if a.is_empty() {
        return Err(CmdError::Usage("expected an axis and a distance".into()));
    }
    let m = motion_args(s, a, 0.0, Some(1))?;
    start(
        s,
        MotionKind::Move {
            axis: m.axis,
            distance: m.amount,
        },
        m,
    );
    Ok(())
}

/// `stop`: end all turn/move/roll motions.
pub fn stop(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    a.finish()?;
    s.scene.motions.clear();
    Ok(())
}

/// `wait [frames]`: advance running motions by `frames` frames right away
/// (default: until all motions with a frame count have finished).
pub fn wait(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let frames: Option<u32> = match a.take() {
        Some(t) => Some(
            t.parse()
                .map_err(|_| CmdError::Usage(format!("bad frame count \"{t}\"")))?,
        ),
        None => None,
    };
    a.finish()?;
    match frames {
        Some(n) => {
            for _ in 0..n {
                s.scene.step_motions();
            }
        }
        None => {
            // Until only open-ended motions (roll) are left.
            let mut guard = 0;
            while s.scene.motions.iter().any(|m| m.frames.is_some()) && guard < 1_000_000 {
                s.scene.step_motions();
                guard += 1;
            }
        }
    }
    Ok(())
}

fn parse_axis(t: &str) -> Option<Vec3> {
    match t.to_ascii_lowercase().as_str() {
        "x" => Some(Vec3::X),
        "y" => Some(Vec3::Y),
        "z" => Some(Vec3::Z),
        _ => {
            let v: Vec<f32> = t
                .split(',')
                .map(|c| c.parse().ok())
                .collect::<Option<_>>()?;
            match v.as_slice() {
                [x, y, z] => Vec3::new(*x, *y, *z).try_normalize(),
                _ => None,
            }
        }
    }
}

/// ChimeraX `tile`: the first model stays put; the others are moved onto a
/// grid in the screen plane, spaced by the largest model radius times
/// `spacingFactor`. Turns on independent rotation (mouse rotation turns each
/// model about its own center) unless `independentRotation false`.
pub fn tile(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if a.eat("off") {
        return untile(s, a);
    }
    let spec = a.spec()?;
    let kw = a.keywords(&["columns", "spacingFactor", "independentRotation"])?;
    let ids: Vec<ModelId> = match spec {
        None => s
            .scene
            .models()
            .iter()
            .filter(|m| m.shown)
            .map(|m| m.id)
            .collect(),
        Some(spec) => require_models(&resolve(s, Some(&spec)))?,
    };
    if ids.is_empty() {
        return Err(CmdError::Failed("no models to tile".into()));
    }
    let spacing_factor: f32 = kw.parse("spacingFactor")?.unwrap_or(1.3);
    if kw.parse::<usize>("columns")? == Some(0) {
        return Err(CmdError::Usage("columns must be at least 1".into()));
    }

    // A map tiles with the structure it surrounds, as one unit.
    let groups = tile_groups(s, &ids);
    let columns = match kw.parse::<usize>("columns")? {
        Some(c) => c,
        None => (groups.len() as f32).sqrt().ceil() as usize,
    };
    let bounds: Vec<Sphere> = groups
        .iter()
        .map(|g| s.scene.get(g[0]).and_then(|m| m.bounds()))
        .collect::<Option<_>>()
        .ok_or_else(|| CmdError::Failed("cannot tile empty models".into()))?;
    let spacing = groups
        .iter()
        .filter_map(|g| s.scene.bounds(Some(g)))
        .map(|b| b.radius)
        .fold(0.0f32, f32::max)
        * spacing_factor;
    let anchor = bounds[0].center;
    let (right, up) = (s.scene.camera.right(), s.scene.camera.up());
    let forward = right_cross(right, up);
    let rows = groups.len().div_ceil(columns);

    // Remember where everything was (kept across repeated tiles).
    let mut tiling = s.scene.tiling.take().unwrap_or_default();
    for &id in &ids {
        if !tiling.saved.iter().any(|(m, _)| *m == id) {
            let pos = s.scene.get(id).map(|m| m.position).unwrap_or_default();
            tiling.saved.push((id, pos));
        }
    }
    for (i, (group, b)) in groups.iter().zip(&bounds).enumerate().skip(1) {
        let (row, col) = (i / columns, i % columns);
        let mut target = anchor + right * (col as f32 * spacing) - up * (row as f32 * spacing);
        // Models that overlap the first one (superposed on it) keep their
        // place relative to it across the layout: along the row (or column)
        // they are laid out in only the spacing changes, so a superposition
        // stays at the height and depth it was made at.
        let off = b.center - anchor;
        if off.length() < 0.5 * spacing {
            target += forward * off.dot(forward);
            if rows == 1 {
                target += up * off.dot(up);
            }
            if columns == 1 {
                target += right * off.dot(right);
            }
        }
        let shift = Affine3A::from_translation(target - b.center);
        for &id in group {
            let pos = s.scene.get(id).map(|m| m.position).unwrap_or_default();
            s.scene.set_position(id, shift * pos);
        }
    }
    tiling.groups = groups.iter().filter(|g| g.len() > 1).cloned().collect();
    s.scene.tiling = Some(tiling);
    s.scene.independent_rotation = kw
        .str("independentRotation")
        .map(crate::args::parse_bool)
        .transpose()?
        .unwrap_or(true);
    s.log.info(format!(
        "Tiled {} in {} columns",
        plural(ids.len(), "model"),
        columns.min(groups.len())
    ));
    let sphere = s.scene.bounds(Some(&ids));
    if let Some(sp) = sphere {
        s.scene.camera.fit(Sphere {
            radius: sp.radius * VIEW_PAD,
            ..sp
        });
    }
    Ok(())
}

fn right_cross(right: Vec3, up: Vec3) -> Vec3 {
    right.cross(up)
}

/// Tile units: each structure, with the maps whose box contains its center
/// (nearest such structure); other maps tile on their own.
fn tile_groups(s: &Session, ids: &[ModelId]) -> Vec<Vec<ModelId>> {
    let structures: Vec<ModelId> = ids
        .iter()
        .copied()
        .filter(|id| s.scene.get(*id).is_some_and(|m| m.volume.is_none()))
        .collect();
    let mut groups: Vec<Vec<ModelId>> = structures.iter().map(|&id| vec![id]).collect();
    for &id in ids {
        let Some(map) = s.scene.get(id) else { continue };
        let Some(v) = &map.volume else { continue };
        let g = &v.grid;
        let inv = map.position.inverse();
        let far = g.point(Vec3::new(
            (g.size[0] - 1) as f32,
            (g.size[1] - 1) as f32,
            (g.size[2] - 1) as f32,
        ));
        let inside = |p: Vec3| {
            let q = inv.transform_point3(p);
            q.cmpge(g.origin.min(far)).all() && q.cmple(g.origin.max(far)).all()
        };
        let map_center = map.bounds().map_or(Vec3::ZERO, |b| b.center);
        let host = structures
            .iter()
            .enumerate()
            .filter_map(|(k, sid)| Some((k, s.scene.get(*sid)?.bounds()?.center)))
            .filter(|(_, c)| inside(*c))
            .min_by(|a, b| {
                a.1.distance(map_center)
                    .total_cmp(&b.1.distance(map_center))
            })
            .map(|(k, _)| k);
        match host {
            Some(k) => groups[k].push(id),
            None => groups.push(vec![id]),
        }
    }
    groups.sort_by_key(|g| g[0]);
    groups
}

/// `tile off [spec]`, `~tile` (ChimeraX): put tiled models back. **Δ**
/// flexview restores the exact positions from before `tile` (so
/// superpositions survive); ChimeraX moves all models onto the first.
pub fn untile(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let spec = a.spec()?;
    a.finish()?;
    let only: Option<Vec<ModelId>> = match spec {
        Some(spec) => Some(require_models(&resolve(s, Some(&spec)))?),
        None => None,
    };
    let Some(mut tiling) = s.scene.tiling.take() else {
        s.scene.independent_rotation = false;
        s.log.info("Models are not tiled");
        return Ok(());
    };
    let mut restored = 0;
    tiling.saved.retain(|(id, pos)| {
        let wanted = only.as_ref().is_none_or(|o| o.contains(id));
        if wanted && s.scene.get(*id).is_some() {
            s.scene.set_position(*id, *pos);
            restored += 1;
        }
        !wanted
    });
    if tiling.saved.is_empty() {
        s.scene.independent_rotation = false;
    } else {
        s.scene.tiling = Some(tiling);
    }
    s.log.info(format!("Untiled {}", plural(restored, "model")));
    if let Some(sp) = s.scene.bounds(None) {
        s.scene.camera.fit(Sphere {
            radius: sp.radius * VIEW_PAD,
            ..sp
        });
    }
    Ok(())
}
