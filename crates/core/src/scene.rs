//! The scene: open models, their placement, the camera and the selection.

use std::fmt;
use std::sync::OnceLock;

use glam::{Affine3A, Vec3};

use crate::camera::Camera;
use crate::color::{Rgba, model_color};
use crate::selection::Selection;
use crate::structure::{Sphere, Structure};

/// Top-level model number as shown to the user (`#3`). Hierarchical IDs
/// (`#1.2`) are not supported yet.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct ModelId(pub u32);

impl fmt::Display for ModelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

pub struct Model {
    pub id: ModelId,
    pub structure: Structure,
    /// Structure coordinates → scene coordinates. Moving models (align,
    /// tile, independent rotation) only changes this.
    pub position: Affine3A,
    pub shown: bool,
    pub color: Rgba,
    /// Bumped whenever the structure or its display changes, so renderers
    /// know to rebuild this model's GPU buffers. Position changes do not bump it.
    pub revision: u64,
    /// Bounding sphere in the structure's own frame; reset by
    /// `Scene::get_mut` in case coordinates change.
    local_bounds: OnceLock<Option<Sphere>>,
}

impl Model {
    /// Bounding sphere in scene coordinates (cached; cheap per frame).
    pub fn bounds(&self) -> Option<Sphere> {
        let local = self
            .local_bounds
            .get_or_init(|| self.structure.bounds(&Affine3A::IDENTITY, None))
            .as_ref()?;
        Some(Sphere {
            center: self.position.transform_point3(local.center),
            radius: local.radius,
        })
    }

    pub fn scene_coord(&self, atom: usize) -> Vec3 {
        self.position
            .transform_point3(self.structure.atoms.coord[atom])
    }
}

/// How the 3D view looks, independent of any model: set by `set bgColor`,
/// `graphics silhouettes`, `lighting` and `material`. Renderers only read it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Graphics {
    pub background: Rgba,
    /// Dark outlines where depth jumps (ChimeraX `graphics silhouettes`).
    pub silhouettes: bool,
    /// In pixels at 100% UI scale.
    pub silhouette_width: f32,
    pub silhouette_color: Rgba,
    /// Minimum depth step, as a fraction of the scene depth, that draws an edge.
    pub silhouette_depth_jump: f32,
    pub lighting: Lighting,
    pub material: Material,
}

impl Default for Graphics {
    fn default() -> Self {
        Graphics {
            background: [0, 0, 0, 255],
            // ChimeraX starts with silhouettes off; flexview turns them on
            // (docs/COMMANDS.md).
            silhouettes: true,
            silhouette_width: 1.0,
            silhouette_color: [0, 0, 0, 255],
            silhouette_depth_jump: 0.03,
            lighting: Lighting::preset(LightingPreset::Default),
            material: Material::preset(MaterialPreset::Default),
        }
    }
}

/// Lights fixed to the camera, as in ChimeraX: a key light, a fill light,
/// ambient light and, instead of ChimeraX's multishadow, screen-space
/// ambient occlusion that darkens buried parts and crevices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lighting {
    pub key_intensity: f32,
    pub fill_intensity: f32,
    pub ambient_intensity: f32,
    pub ambient_occlusion: bool,
    /// Fade distant parts toward the background color.
    pub depth_cue: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightingPreset {
    /// flexview's default: soft key and fill light plus ambient occlusion.
    Default,
    /// ChimeraX `default`/`simple`: brighter directional light, no occlusion.
    Simple,
    /// Ambient light with occlusion only (ChimeraX `soft`).
    Soft,
    /// Ambient only, no occlusion (ChimeraX `flat`).
    Flat,
}

impl LightingPreset {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "default" | "full" => LightingPreset::Default,
            "simple" => LightingPreset::Simple,
            "soft" | "gentle" => LightingPreset::Soft,
            "flat" => LightingPreset::Flat,
            _ => return None,
        })
    }
}

impl Lighting {
    pub fn preset(p: LightingPreset) -> Lighting {
        let (key, fill, ambient, ao) = match p {
            LightingPreset::Default => (0.7, 0.3, 0.95, true),
            LightingPreset::Simple => (1.0, 0.5, 0.4, false),
            LightingPreset::Soft => (0.0, 0.0, 1.5, true),
            LightingPreset::Flat => (0.0, 0.0, 1.45, false),
        };
        Lighting {
            key_intensity: key,
            fill_intensity: fill,
            ambient_intensity: ambient,
            ambient_occlusion: ao,
            depth_cue: true,
        }
    }
}

/// Surface reflection (ChimeraX `material`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    /// Fraction of the key light reflected as a highlight.
    pub specular: f32,
    /// Highlight sharpness (larger = smaller, sharper highlight).
    pub exponent: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialPreset {
    /// flexview's default: nearly matte (ChimeraX uses 0.3).
    Default,
    Dull,
    Shiny,
}

impl MaterialPreset {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "default" => MaterialPreset::Default,
            "dull" => MaterialPreset::Dull,
            "shiny" => MaterialPreset::Shiny,
            _ => return None,
        })
    }
}

impl Material {
    pub fn preset(p: MaterialPreset) -> Material {
        match p {
            MaterialPreset::Default => Material {
                specular: 0.06,
                exponent: 20.0,
            },
            MaterialPreset::Dull => Material {
                specular: 0.0,
                exponent: 30.0,
            },
            MaterialPreset::Shiny => Material {
                specular: 1.0,
                exponent: 30.0,
            },
        }
    }
}

#[derive(Default)]
pub struct Scene {
    /// Kept sorted by id.
    models: Vec<Model>,
    pub camera: Camera,
    pub selection: Selection,
    /// When true, mouse rotation turns each model about its own center
    /// (set by `tile`, as in ChimeraX).
    pub independent_rotation: bool,
    pub graphics: Graphics,
    revision: u64,
    added: usize,
}

impl Scene {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a structure with the lowest free model id ≥ 1 (as ChimeraX does).
    /// Applies the default display with the next model color.
    pub fn add(&mut self, mut structure: Structure) -> ModelId {
        let mut id = 1;
        for m in &self.models {
            if m.id.0 == id {
                id += 1;
            } else if m.id.0 > id {
                break;
            }
        }
        let color = model_color(self.added);
        self.added += 1;
        structure.apply_default_display(color);
        let id = ModelId(id);
        self.revision += 1;
        let model = Model {
            id,
            structure,
            position: Affine3A::IDENTITY,
            shown: true,
            color,
            revision: self.revision,
            local_bounds: OnceLock::new(),
        };
        let at = self.models.partition_point(|m| m.id < id);
        self.models.insert(at, model);
        id
    }

    pub fn remove(&mut self, id: ModelId) -> Option<Model> {
        let i = self.models.iter().position(|m| m.id == id)?;
        self.revision += 1;
        self.selection.remove_model(id);
        Some(self.models.remove(i))
    }

    pub fn models(&self) -> &[Model] {
        &self.models
    }

    pub fn ids(&self) -> Vec<ModelId> {
        self.models.iter().map(|m| m.id).collect()
    }

    pub fn get(&self, id: ModelId) -> Option<&Model> {
        self.models
            .binary_search_by_key(&id, |m| m.id)
            .ok()
            .map(|i| &self.models[i])
    }

    /// Mutable access for display/structure changes; bumps the revision.
    pub fn get_mut(&mut self, id: ModelId) -> Option<&mut Model> {
        let i = self.models.binary_search_by_key(&id, |m| m.id).ok()?;
        self.revision += 1;
        let m = &mut self.models[i];
        m.revision = self.revision;
        m.local_bounds = OnceLock::new();
        Some(m)
    }

    /// Change only a model's placement (does not trigger buffer rebuilds).
    pub fn set_position(&mut self, id: ModelId, position: Affine3A) {
        if let Ok(i) = self.models.binary_search_by_key(&id, |m| m.id) {
            self.models[i].position = position;
        }
    }

    /// Monotonic counter of structural/display changes across the scene.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    /// Bounding sphere of the shown models (or of the given ones).
    pub fn bounds(&self, ids: Option<&[ModelId]>) -> Option<Sphere> {
        let spheres: Vec<Sphere> = self
            .models
            .iter()
            .filter(|m| ids.map_or(m.shown, |ids| ids.contains(&m.id)))
            .filter_map(Model::bounds)
            .collect();
        union_spheres(&spheres)
    }

    /// Fit the camera to the shown models.
    pub fn view_all(&mut self) {
        if let Some(s) = self.bounds(None) {
            self.camera.fit(s);
        }
    }
}

pub fn union_spheres(spheres: &[Sphere]) -> Option<Sphere> {
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for s in spheres {
        lo = lo.min(s.center - Vec3::splat(s.radius));
        hi = hi.max(s.center + Vec3::splat(s.radius));
    }
    if spheres.is_empty() {
        return None;
    }
    let center = (lo + hi) * 0.5;
    let radius = spheres
        .iter()
        .map(|s| s.center.distance(center) + s.radius)
        .fold(0.0f32, f32::max);
    Some(Sphere { center, radius })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_fill_gaps() {
        let mut scene = Scene::new();
        let a = scene.add(Structure::default());
        let b = scene.add(Structure::default());
        let c = scene.add(Structure::default());
        assert_eq!((a.0, b.0, c.0), (1, 2, 3));
        scene.remove(b);
        assert_eq!(scene.add(Structure::default()), ModelId(2));
        assert_eq!(scene.add(Structure::default()), ModelId(4));
        assert_eq!(
            scene.ids(),
            vec![ModelId(1), ModelId(2), ModelId(3), ModelId(4)]
        );
    }
}
