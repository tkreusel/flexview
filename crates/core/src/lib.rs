//! flexview-core: the data model shared by every other crate.
//!
//! No GUI, GPU or file-format code lives here. Everything is plain data plus
//! the operations on it that are needed by more than one crate.

pub mod atomspec;
pub mod attributes;
pub mod camera;
pub mod color;
pub mod connectivity;
pub mod contacts;
pub mod coulombic;
pub mod dssp;
pub mod element;
pub mod fit;
pub mod gaussian;
mod grid;
pub mod isosurface;
pub mod metrics;
pub mod molsurf;
pub mod motion;
pub mod name;
pub mod nucleic;
pub mod pae;
pub mod residue;
pub mod sasa;
pub mod scene;
pub mod selection;
pub mod sequence;
pub mod structure;
pub mod symmetry;
pub mod templates;
pub mod volume;

pub use camera::Camera;
pub use color::{Palette, Rgba};
pub use element::Element;
pub use name::Name;
pub use residue::{ResidueKind, SecStruct};
pub use scene::{
    Graphics, Lighting, LightingPreset, Material, MaterialPreset, Model, ModelId, ModelSource,
    PseudobondGroup, Quality, Scene, SceneUid, Tiling,
};
pub use selection::Selection;
pub use structure::{
    AtomRecord, AtomStyle, HelixMode, Label, LabelTarget, RibbonStyle, Sphere, SsStyle, Structure,
    StructureBuilder, XSection,
};

pub use glam;
