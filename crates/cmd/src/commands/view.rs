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
    let columns: usize = match kw.parse::<usize>("columns")? {
        Some(0) => return Err(CmdError::Usage("columns must be at least 1".into())),
        Some(c) => c,
        None => (ids.len() as f32).sqrt().ceil() as usize,
    };

    let bounds: Vec<Sphere> = ids
        .iter()
        .map(|&id| s.scene.get(id).and_then(|m| m.bounds()))
        .collect::<Option<_>>()
        .ok_or_else(|| CmdError::Failed("cannot tile empty models".into()))?;
    let spacing = bounds.iter().map(|b| b.radius).fold(0.0f32, f32::max) * spacing_factor;
    let anchor = bounds[0].center;
    let (right, up) = (s.scene.camera.right(), s.scene.camera.up());

    for (i, (&id, b)) in ids.iter().zip(&bounds).enumerate().skip(1) {
        let (row, col) = (i / columns, i % columns);
        let target = anchor + right * (col as f32 * spacing) - up * (row as f32 * spacing);
        let pos = s.scene.get(id).map(|m| m.position).unwrap_or_default();
        s.scene
            .set_position(id, Affine3A::from_translation(target - b.center) * pos);
    }
    s.scene.independent_rotation = kw
        .str("independentRotation")
        .map(crate::args::parse_bool)
        .transpose()?
        .unwrap_or(true);
    s.log.info(format!(
        "Tiled {} in {} columns",
        plural(ids.len(), "model"),
        columns.min(ids.len())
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
