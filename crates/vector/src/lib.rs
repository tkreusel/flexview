//! flexview-vector: turn a label image into vector regions.
//!
//! Used by `save x.svg`. The renderer draws an image in which every pixel
//! holds a label (which residue / atom, which shade band); this crate traces
//! it into a planar map:
//!
//! * [`trace`] finds the boundary *chains* between labels. Each chain
//!   separates exactly two labels and ends at nodes (where three or more
//!   labels meet, or where the outline class changes), so neighboring
//!   regions share their boundary curve exactly: no gaps, no overlaps.
//! * Each chain is smoothed and fitted with cubic Béziers once
//!   ([`fit`]), then every label's region is a set of loops of chains.
//! * [`path`] writes SVG path data.
//!
//! Visibility is never computed here: the GPU depth test already decided
//! what each pixel shows. Output size grows with the visible boundary
//! length, not with triangle counts.

pub mod fit;
pub mod path;
pub mod trace;

pub use fit::{FitOptions, Seg};
pub use trace::{Chain, Labels, Loop, OUTSIDE, Trace, trace};

/// A point in trace pixels (x right, y down).
pub type P = [f32; 2];
