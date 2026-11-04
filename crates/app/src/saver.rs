//! `save image.png` implementations: one sharing the window's renderer,
//! one with its own headless GPU device for `--nogui`.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

use flexview_cmd::{ImageRequest, ImageSaver, SvgRequest, SvgStyle};
use flexview_core::Scene;
use flexview_gfx::{Renderer, SvgOptions};

/// Image size in `--nogui` mode when `save` gives none.
pub const HEADLESS_SIZE: [u32; 2] = [1200, 900];

/// Width and height for a request: missing values keep the aspect ratio of
/// `view` (the window's 3D view, in pixels), as in ChimeraX.
pub fn image_size(req: &ImageRequest, view: [u32; 2]) -> [u32; 2] {
    let [vw, vh] = [view[0].max(1) as f32, view[1].max(1) as f32];
    match (req.width, req.height) {
        (Some(w), Some(h)) => [w, h],
        (Some(w), None) => [w, ((w as f32 * vh / vw).round() as u32).max(1)],
        (None, Some(h)) => [((h as f32 * vw / vh).round() as u32).max(1), h],
        (None, None) => view,
    }
}

/// `save x.svg` with `renderer`; `view` is the default size.
fn save_svg(
    renderer: &mut Renderer,
    scene: &Scene,
    path: &Path,
    req: &SvgRequest,
    view: [u32; 2],
) -> Result<String, String> {
    let [width, height] = image_size(&req.image, view);
    let opts = SvgOptions {
        width,
        height,
        trace_scale: req.trace_scale,
        bands: req.bands,
        style: match req.style {
            SvgStyle::Banded => flexview_gfx::SvgStyle::Banded,
            SvgStyle::Flat => flexview_gfx::SvgStyle::Flat,
            SvgStyle::Raster => flexview_gfx::SvgStyle::Raster,
        },
        supersample: req.image.supersample,
        transparent_background: req.transparent_background,
    };
    let start = std::time::Instant::now();
    let sum = renderer
        .save_svg(scene, path, &opts)
        .map_err(|e| e.to_string())?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut msg = format!(
        "Saved {name}: {width}×{height}, {} paths, {:.0} KB, {:.1} s",
        sum.paths,
        sum.bytes as f64 / 1024.0,
        start.elapsed().as_secs_f32()
    );
    for note in &sum.notes {
        msg.push_str("; ");
        msg.push_str(note);
    }
    if sum.trace_scale < req.trace_scale {
        msg.push_str(&format!(
            " (traced at {}× to limit memory)",
            sum.trace_scale
        ));
    }
    Ok(msg)
}

pub struct WindowSaver {
    pub renderer: Rc<RefCell<Renderer>>,
    /// Size of the 3D view in pixels, updated every frame.
    pub view_size: Rc<Cell<[u32; 2]>>,
}

impl ImageSaver for WindowSaver {
    fn save_image(&mut self, scene: &Scene, path: &Path, req: &ImageRequest) -> Result<(), String> {
        let [w, h] = image_size(req, self.view_size.get());
        self.renderer
            .borrow_mut()
            .save_png(scene, path, w, h, req.supersample)
            .map_err(|e| e.to_string())
    }

    fn save_svg(&mut self, scene: &Scene, path: &Path, req: &SvgRequest) -> Result<String, String> {
        save_svg(
            &mut self.renderer.borrow_mut(),
            scene,
            path,
            req,
            self.view_size.get(),
        )
    }
}

/// Creates its GPU device on the first `save`.
#[derive(Default)]
pub struct HeadlessSaver {
    renderer: Option<Renderer>,
}

impl HeadlessSaver {
    fn renderer(&mut self) -> Result<&mut Renderer, String> {
        if self.renderer.is_none() {
            self.renderer = Some(Renderer::headless().map_err(|e| e.to_string())?);
        }
        Ok(self.renderer.as_mut().expect("renderer"))
    }
}

impl ImageSaver for HeadlessSaver {
    fn save_image(&mut self, scene: &Scene, path: &Path, req: &ImageRequest) -> Result<(), String> {
        let [w, h] = image_size(req, HEADLESS_SIZE);
        self.renderer()?
            .save_png(scene, path, w, h, req.supersample)
            .map_err(|e| e.to_string())
    }

    fn save_svg(&mut self, scene: &Scene, path: &Path, req: &SvgRequest) -> Result<String, String> {
        save_svg(self.renderer()?, scene, path, req, HEADLESS_SIZE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_keep_aspect() {
        let req = |w, h| ImageRequest {
            width: w,
            height: h,
            supersample: 3,
        };
        assert_eq!(image_size(&req(None, None), [800, 600]), [800, 600]);
        assert_eq!(image_size(&req(Some(400), None), [800, 600]), [400, 300]);
        assert_eq!(image_size(&req(None, Some(300)), [800, 600]), [400, 300]);
        assert_eq!(image_size(&req(Some(5), Some(7)), [800, 600]), [5, 7]);
    }
}
