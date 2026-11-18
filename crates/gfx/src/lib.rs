//! flexview-gfx: GPU renderer for a `flexview_core::Scene`.
//!
//! Design (docs/ARCHITECTURE.md § Renderer):
//! * The app hands over eframe's wgpu device; the scene is rendered into
//!   our own textures (4× MSAA color + pick IDs + depth), then a post pass
//!   adds silhouettes and the selection outline and writes an sRGB texture
//!   that egui shows. The same path renders offscreen images (`save`), with
//!   a headless device in `--nogui`.
//! * Atoms and bonds are ray-cast impostors (sphere quads, cylinder boxes)
//!   with exact per-pixel depth; ribbons are CPU-built meshes.
//! * Per-model buffers are rebuilt only when `Model::revision` or the
//!   selection changes, in parallel across models; ribbon meshes only when
//!   their geometry inputs change (recoloring just rewrites a per-residue
//!   color buffer). Moving models (`Model::position`) costs one small
//!   uniform write per model per frame.
//! * Picking: the pick-ID texture (model id, kind, atom/residue index) is
//!   read back one pixel at a time, asynchronously.

mod gpu;
pub mod instances;
mod key;
pub mod labels;
mod renderer;
pub mod ribbon;
mod svg;

use flexview_core::ModelId;
use thiserror::Error;

pub use renderer::{FrameStats, Renderer, write_png};
pub use svg::{SvgDocument, SvgOptions, SvgStyle, SvgSummary};
pub use wgpu;

/// What is under a pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub model: ModelId,
    pub kind: HitKind,
    /// Atom index for `Atom`/`Bond` (the nearer atom of the bond), residue
    /// index for `Residue`.
    pub index: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitKind {
    Atom,
    Bond,
    /// A ribbon segment.
    Residue,
}

#[derive(Debug, Error)]
pub enum GfxError {
    #[error("no suitable graphics adapter: {0}")]
    NoAdapter(String),
    #[error("cannot create graphics device: {0}")]
    Device(String),
    #[error("image size {0}x{1} is not supported")]
    Size(u32, u32),
    #[error("reading the image back from the GPU failed")]
    Readback,
    #[error("PNG encoding failed: {0}")]
    Png(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
