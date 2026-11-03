//! view, turn, tile

use flexview_core::glam::{Affine3A, Vec3};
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

/// `turn [x|y|z|ax,ay,az] [angle]`: rotate the view about an axis in
/// screen coordinates (x right, y up, z toward the viewer), right-handed,
/// in degrees. Defaults as in ChimeraX: axis y, 90°.
pub fn turn(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let axis = match a.peek() {
        Some(t) if parse_axis(t).is_some() => {
            let axis = parse_axis(t);
            a.take();
            axis
        }
        _ => None,
    }
    .unwrap_or(Vec3::Y);
    let angle: f32 = match a.take() {
        Some(t) => t
            .parse()
            .map_err(|_| CmdError::Usage(format!("bad angle \"{t}\"")))?,
        None => 90.0,
    };
    a.finish()?;
    s.scene.camera.rotate(axis, angle.to_radians());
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
