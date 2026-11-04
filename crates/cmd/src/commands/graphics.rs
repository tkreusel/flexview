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
    let kw = a.keywords(&["bgColor", "imageDir"])?;
    if kw.str("bgColor").is_none() && kw.str("imageDir").is_none() {
        return Err(CmdError::Usage("nothing to set".into()));
    }
    if let Some(c) = kw.str("bgColor") {
        s.scene.graphics.background = color_arg(c)?;
    }
    if let Some(d) = kw.str("imageDir") {
        set_image_dir(s, d)?;
    }
    Ok(())
}

/// `set imageDir path|none`: folder for relative image paths in `save`,
/// kept across runs (`~/.flexview/settings.json`).
fn set_image_dir(s: &mut Session, dir: &str) -> Result<(), CmdError> {
    let mut settings = s.settings.clone();
    if dir.eq_ignore_ascii_case("none") {
        settings.image_dir = None;
    } else {
        let path = s.resolve_path(dir);
        std::fs::create_dir_all(&path)
            .map_err(|e| CmdError::Failed(format!("cannot use {}: {e}", path.display())))?;
        settings.image_dir = Some(path);
    }
    crate::settings::store(&s.config_dir, &settings)
        .map_err(|e| CmdError::Failed(format!("cannot save settings: {e}")))?;
    s.log.info(match &settings.image_dir {
        Some(d) => format!("Images are saved to {} (relative paths)", d.display()),
        None => "Images are saved relative to the working directory".to_string(),
    });
    s.settings = settings;
    Ok(())
}

/// `graphics silhouettes [true|false] [width w] [color c] [depthJump f]`
pub fn graphics(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if a.eat("quality") {
        return quality(s, a);
    }
    if !a.eat("silhouettes") {
        return Err(CmdError::Usage(
            "expected \"silhouettes\" or \"quality\"".into(),
        ));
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

/// `graphics quality [antialias 1|4] [renderScale f] [ribbonDivisions n|auto]`
fn quality(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let kw = a.keywords(&["antialias", "renderScale", "ribbonDivisions"])?;
    let q = &mut s.scene.graphics.quality;
    let mut changed = false;
    if let Some(n) = kw.parse::<u32>("antialias")? {
        if n != 1 && n != 4 {
            return Err(CmdError::Usage("antialias must be 1 or 4".into()));
        }
        q.antialias = n;
        changed = true;
    }
    if let Some(f) = kw.parse::<f32>("renderScale")? {
        if !(0.25..=1.0).contains(&f) {
            return Err(CmdError::Usage(
                "renderScale must be between 0.25 and 1".into(),
            ));
        }
        q.render_scale = f;
        changed = true;
    }
    if let Some(d) = kw.str("ribbonDivisions") {
        q.ribbon_divisions = if d.eq_ignore_ascii_case("auto") {
            None
        } else {
            match d.parse::<u32>() {
                Ok(n) if (1..=20).contains(&n) => Some(n),
                _ => {
                    return Err(CmdError::Usage(
                        "ribbonDivisions must be 1 to 20 or auto".into(),
                    ));
                }
            }
        };
        changed = true;
    }
    if !changed {
        let q = *q;
        s.log.info(format!(
            "Antialias {}, render scale {}, ribbon divisions {}",
            q.antialias,
            q.render_scale,
            q.ribbon_divisions
                .map_or_else(|| "auto".to_string(), |d| d.to_string())
        ));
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
        "shadows",
        "depthCue",
        "bands",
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
    if let Some(n) = kw.parse::<u32>("bands")? {
        if n == 1 || n > 8 {
            return Err(CmdError::Usage("bands is 0 (smooth) or 2 to 8".into()));
        }
        l.toon_bands = n;
        changed = true;
    }
    if let Some(v) = kw.str("shadows") {
        l.shadows = parse_bool(v)?;
        changed = true;
    }
    if let Some(v) = kw.str("depthCue") {
        l.depth_cue = parse_bool(v)?;
        changed = true;
    }
    if !changed {
        let text = format!(
            "Intensity {}, fill intensity {}, ambient intensity {}, ambient occlusion {}, shadows {}, depth cue {}",
            l.key_intensity,
            l.fill_intensity,
            l.ambient_intensity,
            l.ambient_occlusion,
            l.shadows,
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
