//! set, graphics, lighting: how the view looks (`Scene::graphics`).

use flexview_core::color::parse_color;
use flexview_core::{Lighting, LightingPreset, Material, MaterialPreset};

use crate::args::{Args, parse_bool};
use crate::{CmdError, Session};

fn color_arg(v: &str) -> Result<flexview_core::Rgba, CmdError> {
    parse_color(v).ok_or_else(|| CmdError::Usage(format!("unknown color \"{v}\"")))
}

/// `set bgColor color`
pub fn set(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let kw = a.keywords(&["bgColor"])?;
    let Some(c) = kw.str("bgColor") else {
        return Err(CmdError::Usage("nothing to set".into()));
    };
    s.scene.graphics.background = color_arg(c)?;
    Ok(())
}

/// `graphics silhouettes [true|false] [width w] [color c] [depthJump f]`
pub fn graphics(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if !a.eat("silhouettes") {
        return Err(CmdError::Usage("expected \"silhouettes\"".into()));
    }
    let g = &mut s.scene.graphics;
    let mut changed = false;
    if let Some(v) = a.peek().map(parse_bool).transpose().ok().flatten() {
        a.take();
        g.silhouettes = v;
        changed = true;
    }
    let kw = a.keywords(&["width", "color", "depthJump"])?;
    if let Some(w) = kw.parse::<f32>("width")? {
        if w.is_nan() || w <= 0.0 {
            return Err(CmdError::Usage("width must be positive".into()));
        }
        g.silhouette_width = w;
        changed = true;
    }
    if let Some(c) = kw.str("color") {
        g.silhouette_color = color_arg(c)?;
        changed = true;
    }
    if let Some(j) = kw.parse::<f32>("depthJump")? {
        g.silhouette_depth_jump = j.clamp(0.0, 1.0);
        changed = true;
    }
    if !changed {
        let [r, gg, b, _] = g.silhouette_color;
        let text = format!(
            "Silhouettes: {}, width {}, color {r},{gg},{b}, depth jump {}",
            g.silhouettes, g.silhouette_width, g.silhouette_depth_jump
        );
        s.log.info(text);
    }
    Ok(())
}

/// `lighting [default|simple|soft|flat|full|gentle] [intensity x] [fillIntensity x]
/// [ambientIntensity x] [multiShadow n] [depthCue true|false]`
pub fn lighting(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let preset = match a.peek().map(LightingPreset::parse) {
        Some(Some(p)) => {
            a.take();
            Some(p)
        }
        _ => None,
    };
    let kw = a.keywords(&[
        "intensity",
        "fillIntensity",
        "ambientIntensity",
        "multiShadow",
        "depthCue",
    ])?;
    let l = &mut s.scene.graphics.lighting;
    if let Some(p) = preset {
        let depth_cue = l.depth_cue;
        *l = Lighting::preset(p);
        l.depth_cue = depth_cue;
    }
    let nonneg = |key: &str| -> Result<Option<f32>, CmdError> {
        match kw.parse::<f32>(key)? {
            Some(v) if v.is_nan() || v < 0.0 => {
                Err(CmdError::Usage(format!("{key} must be 0 or more")))
            }
            v => Ok(v),
        }
    };
    let mut changed = preset.is_some();
    if let Some(v) = nonneg("intensity")? {
        l.key_intensity = v;
        changed = true;
    }
    if let Some(v) = nonneg("fillIntensity")? {
        l.fill_intensity = v;
        changed = true;
    }
    if let Some(v) = nonneg("ambientIntensity")? {
        l.ambient_intensity = v;
        changed = true;
    }
    if let Some(n) = kw.parse::<u32>("multiShadow")? {
        // ChimeraX's directional shadow count; any n > 0 turns on occlusion.
        l.ambient_occlusion = n > 0;
        changed = true;
    }
    if let Some(v) = kw.str("depthCue") {
        l.depth_cue = parse_bool(v)?;
        changed = true;
    }
    if !changed {
        let text = format!(
            "Intensity {}, fill intensity {}, ambient intensity {}, ambient occlusion {}, depth cue {}",
            l.key_intensity,
            l.fill_intensity,
            l.ambient_intensity,
            l.ambient_occlusion,
            l.depth_cue
        );
        s.log.info(text);
    }
    Ok(())
}

/// `material [default|dull|shiny] [specular x] [exponent x]`
pub fn material(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let preset = match a.peek().map(MaterialPreset::parse) {
        Some(Some(p)) => {
            a.take();
            Some(p)
        }
        _ => None,
    };
    let kw = a.keywords(&["specular", "exponent"])?;
    let m = &mut s.scene.graphics.material;
    if let Some(p) = preset {
        *m = Material::preset(p);
    }
    let spec = kw.parse::<f32>("specular")?;
    let exp = kw.parse::<f32>("exponent")?;
    if spec.is_some_and(|v| v.is_nan() || v < 0.0) || exp.is_some_and(|v| v.is_nan() || v <= 0.0) {
        return Err(CmdError::Usage(
            "specular must be 0 or more and exponent positive".into(),
        ));
    }
    if let Some(v) = spec {
        m.specular = v;
    }
    if let Some(v) = exp {
        m.exponent = v;
    }
    if preset.is_none() && spec.is_none() && exp.is_none() {
        let text = format!(
            "Specular reflectivity {}, specular exponent {}",
            m.specular, m.exponent
        );
        s.log.info(text);
    }
    Ok(())
}
