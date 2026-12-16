//! The scene: open models, their placement, the camera and the selection.

use std::fmt;
use std::sync::OnceLock;

use glam::{Affine3A, Vec3};

use crate::camera::Camera;
use crate::color::{Rgba, model_color};
use crate::selection::Selection;
use crate::structure::{Sphere, Structure};

/// Model number as shown to the user: `#3` (top-level, `sub == 0`) or
/// `#1.2` (submodel 2 of model 1, e.g. one model of an NMR ensemble).
/// Orders as #1, #1.1, #1.2, #2.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct ModelId {
    pub top: u32,
    pub sub: u32,
}

impl ModelId {
    pub const fn new(top: u32) -> ModelId {
        ModelId { top, sub: 0 }
    }

    pub const fn sub(top: u32, sub: u32) -> ModelId {
        ModelId { top, sub }
    }
}

impl fmt::Display for ModelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.sub == 0 {
            write!(f, "#{}", self.top)
        } else {
            write!(f, "#{}.{}", self.top, self.sub)
        }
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
    /// Pruned RMSD (Å) of the last `matchmaker`/`align` that moved this
    /// model, and the reference model.
    pub rmsd: Option<(ModelId, f32)>,
    /// File the model was read from, for sessions (`None` if built in code).
    pub source: Option<ModelSource>,
    /// Predicted aligned error (`alphafold pae`).
    pub pae: Option<std::sync::Arc<crate::pae::Pae>>,
    /// A density map (the structure is then empty).
    pub volume: Option<crate::volume::Volume>,
    /// Molecular surface (`surface`).
    pub surface: Option<crate::molsurf::MolSurface>,
    /// Numeric model attributes, e.g. design scores (`defattr`, score
    /// tables, AlphaFold confidence files): `##iptm>0.8`, table columns.
    pub scores: std::collections::BTreeMap<String, f32>,
    /// Bounding sphere in the structure's own frame; reset by
    /// `Scene::get_mut` in case coordinates change.
    local_bounds: OnceLock<Option<Sphere>>,
}

/// Where a model came from: a file and the model's index within it
/// (0 for single-model files; NMR models count from 0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelSource {
    pub path: std::path::PathBuf,
    pub index: usize,
    /// Only these chains (copies made by `sym`; see `Structure::chain_mask`).
    pub chains: Option<Vec<String>>,
}

impl Model {
    /// Bounding sphere in scene coordinates (cached; cheap per frame).
    pub fn bounds(&self) -> Option<Sphere> {
        let local = self
            .local_bounds
            .get_or_init(|| match &self.volume {
                // What the contour shows, as ChimeraX fits the view.
                Some(v) => Some(v.grid.bounds_above(v.display.level)),
                None => self.structure.bounds(&Affine3A::IDENTITY, None),
            })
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
    pub quality: Quality,
}

/// Speed/quality trade-offs (`graphics quality`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quality {
    /// MSAA samples of the interactive view: 4, or 1 for slow GPUs.
    pub antialias: u32,
    /// Render the view at this fraction of the window resolution (≤ 1,
    /// upscaled for display), for 4K screens on integrated GPUs.
    pub render_scale: f32,
    /// Fixed ribbon segments per residue; `None` adapts to on-screen size.
    pub ribbon_divisions: Option<u32>,
}

impl Default for Quality {
    fn default() -> Self {
        Quality {
            antialias: 4,
            render_scale: 1.0,
            ribbon_divisions: None,
        }
    }
}

impl Default for Graphics {
    fn default() -> Self {
        Graphics {
            background: [255, 255, 255, 255],
            // ChimeraX starts with silhouettes off; flexview turns them on
            // (docs/COMMANDS.md).
            silhouettes: true,
            silhouette_width: 1.0,
            silhouette_color: [0, 0, 0, 255],
            silhouette_depth_jump: 0.03,
            lighting: Lighting::preset(LightingPreset::Default),
            material: Material::preset(MaterialPreset::Default),
            quality: Quality::default(),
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
    /// Shadows cast from the key light (shadow map).
    pub shadows: bool,
    /// Fade distant parts toward the background color.
    pub depth_cue: bool,
    /// Flat shade bands (`lighting toon`, a preview of the SVG banded
    /// style); 0 = smooth shading.
    pub toon_bands: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightingPreset {
    /// flexview's default: soft key and fill light plus ambient occlusion.
    Default,
    /// ChimeraX `default`/`simple`: brighter directional light, no occlusion.
    Simple,
    /// Default plus shadows cast by the key light (ChimeraX `full`).
    Full,
    /// Ambient light with occlusion only (ChimeraX `soft`).
    Soft,
    /// Ambient only, no occlusion (ChimeraX `flat`).
    Flat,
    /// Default lighting in 3 flat bands, no highlights: how `save x.svg`
    /// (banded) will look.
    Toon,
}

impl LightingPreset {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "default" => LightingPreset::Default,
            "full" => LightingPreset::Full,
            "simple" => LightingPreset::Simple,
            "soft" | "gentle" => LightingPreset::Soft,
            "flat" => LightingPreset::Flat,
            "toon" | "banded" => LightingPreset::Toon,
            _ => return None,
        })
    }
}

impl Lighting {
    pub fn preset(p: LightingPreset) -> Lighting {
        let (key, fill, ambient, ao, shadows) = match p {
            LightingPreset::Default | LightingPreset::Toon => (0.7, 0.3, 0.95, true, false),
            LightingPreset::Full => (1.0, 0.2, 0.6, true, true),
            LightingPreset::Simple => (1.0, 0.5, 0.4, false, false),
            LightingPreset::Soft => (0.0, 0.0, 1.5, true, false),
            LightingPreset::Flat => (0.0, 0.0, 1.45, false, false),
        };
        Lighting {
            key_intensity: key,
            fill_intensity: fill,
            ambient_intensity: ambient,
            ambient_occlusion: ao,
            shadows,
            depth_cue: true,
            toon_bands: if p == LightingPreset::Toon { 3 } else { 0 },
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

/// Dashed lines between atoms, possibly in different models (ChimeraX
/// pseudobonds: `distance`, `contacts`, `clashes`, `hbonds`).
#[derive(Clone, Debug, PartialEq)]
pub struct PseudobondGroup {
    pub name: String,
    pub color: Rgba,
    pub radius: f32,
    /// Dashes per bond (0 = solid).
    pub dashes: u32,
    /// Label each bond with its length (distances).
    pub show_distance: bool,
    pub bonds: Vec<(crate::contacts::AtomRef, crate::contacts::AtomRef)>,
}

/// What `tile` changed, so `tile off` can undo it.
#[derive(Clone, Debug, Default)]
pub struct Tiling {
    /// Positions before tiling.
    pub saved: Vec<(ModelId, Affine3A)>,
    /// Models tiled together; the first is the anchor (rotation center).
    pub groups: Vec<Vec<ModelId>>,
}

/// Identifies a scene for as long as it lives (the renderer keeps GPU buffers per
/// scene, since two scenes both have a model #1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SceneUid(u64);

impl Default for SceneUid {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        SceneUid(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

#[derive(Default)]
pub struct Scene {
    uid: SceneUid,
    /// Kept sorted by id.
    models: Vec<Model>,
    pub camera: Camera,
    pub selection: Selection,
    /// When true, mouse rotation turns each model about its own center
    /// (set by `tile`, as in ChimeraX).
    pub independent_rotation: bool,
    /// Set by `tile`: positions to restore (`tile off`) and the models
    /// that move and rotate as one (a map with its structure).
    pub tiling: Option<Tiling>,
    /// Pseudobond groups by name, drawn in scene coordinates.
    pub pseudobonds: Vec<PseudobondGroup>,
    pub graphics: Graphics,
    /// Running `turn`/`move`/`roll` motions, advanced once per frame.
    pub motions: Vec<crate::motion::Motion>,
    /// Color key of the last palette coloring (`key`, `color ... key true`).
    pub color_key: Option<crate::attributes::ColorKey>,
    /// Model series being flipped through (`mseries`), with what was shown
    /// before it started (`mseries off` restores that).
    pub series: Option<crate::motion::SeriesState>,
    revision: u64,
    added: usize,
    maps_added: usize,
}

impl Scene {
    pub fn new() -> Self {
        Self::default()
    }

    /// Unique per scene; see [`SceneUid`].
    pub fn uid(&self) -> SceneUid {
        self.uid
    }

    /// Lowest top-level model number ≥ 1 not in use (as ChimeraX does).
    fn free_top(&self) -> u32 {
        let mut id = 1;
        for m in &self.models {
            if m.id.top == id {
                id += 1;
            } else if m.id.top > id {
                break;
            }
        }
        id
    }

    /// Add a structure with the lowest free model id. Applies the default
    /// display with the next model color.
    pub fn add(&mut self, structure: Structure) -> ModelId {
        let id = ModelId::new(self.free_top());
        let color = model_color(self.added);
        self.added += 1;
        self.insert(id, structure, color);
        id
    }

    /// Add a density map with the lowest free model id, in the next map
    /// color (ChimeraX's map color cycle).
    pub fn add_volume(&mut self, name: &str, grid: crate::volume::Grid) -> ModelId {
        let id = ModelId::new(self.free_top());
        self.add_volume_with_id(id, name, grid);
        id
    }

    /// Add a map under a given id (sessions). Returns false if it is taken.
    pub fn add_volume_with_id(
        &mut self,
        id: ModelId,
        name: &str,
        grid: crate::volume::Grid,
    ) -> bool {
        use crate::volume::{MAP_COLORS, Volume};
        if self.get(id).is_some() {
            return false;
        }
        let color = MAP_COLORS[self.maps_added % MAP_COLORS.len()];
        self.maps_added += 1;
        let structure = crate::structure::StructureBuilder::new(name).finish();
        self.insert(id, structure, color);
        let m = self.get_mut(id).expect("just added");
        m.volume = Some(Volume::new(grid, color));
        m.local_bounds = OnceLock::new();
        true
    }

    /// Add several structures as submodels `#n.1`, `#n.2`, … of one new
    /// model number `n` (multi-model files), all in the same model color.
    /// A single structure is added as a plain model.
    pub fn add_models(&mut self, structures: Vec<Structure>) -> Vec<ModelId> {
        if structures.len() == 1 {
            let s = structures.into_iter().next().expect("one structure");
            return vec![self.add(s)];
        }
        let top = self.free_top();
        let color = model_color(self.added);
        self.added += 1;
        structures
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                let id = ModelId::sub(top, i as u32 + 1);
                self.insert(id, s, color);
                id
            })
            .collect()
    }

    /// Add a structure under a given id (restoring a session). Returns
    /// false, adding nothing, if the id is taken.
    pub fn add_with_id(&mut self, id: ModelId, structure: Structure, color: Rgba) -> bool {
        if self.get(id).is_some() {
            return false;
        }
        self.added += 1;
        self.insert(id, structure, color);
        true
    }

    fn insert(&mut self, id: ModelId, mut structure: Structure, color: Rgba) {
        structure.apply_default_display(color);
        self.revision += 1;
        let model = Model {
            id,
            structure,
            position: Affine3A::IDENTITY,
            shown: true,
            color,
            revision: self.revision,
            rmsd: None,
            source: None,
            pae: None,
            volume: None,
            surface: None,
            scores: Default::default(),
            local_bounds: OnceLock::new(),
        };
        let at = self.models.partition_point(|m| m.id < id);
        self.models.insert(at, model);
    }

    /// Replace (or add) the pseudobond group of this name; an empty group
    /// is removed.
    pub fn set_pseudobonds(&mut self, group: PseudobondGroup) {
        self.pseudobonds.retain(|g| g.name != group.name);
        if !group.bonds.is_empty() {
            self.pseudobonds.push(group);
        }
    }

    pub fn remove(&mut self, id: ModelId) -> Option<Model> {
        let i = self.models.iter().position(|m| m.id == id)?;
        for g in &mut self.pseudobonds {
            g.bonds.retain(|(a, b)| a.0 != id && b.0 != id);
        }
        self.pseudobonds.retain(|g| !g.bonds.is_empty());
        self.revision += 1;
        self.selection.remove_model(id);
        if let Some(series) = self.series.as_mut() {
            series.ids.retain(|x| *x != id);
            series.before.retain(|x| x.0 != id);
            if series.ids.len() < 2 {
                self.series = None;
            }
        }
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

    /// Rotate each shown model by `q` (world frame) about its own center,
    /// or each tile group about its anchor's center (independent rotation
    /// after `tile`).
    pub fn rotate_independently(&mut self, q: glam::Quat) {
        let group_of = |id: ModelId| -> Option<&Vec<ModelId>> {
            self.tiling
                .as_ref()
                .and_then(|t| t.groups.iter().find(|g| g.contains(&id)))
        };
        let updates: Vec<(ModelId, Affine3A)> = self
            .models
            .iter()
            .filter(|m| m.shown)
            .filter_map(|m| {
                let anchor = group_of(m.id).map_or(m.id, |g| g[0]);
                let c = self
                    .get(anchor)
                    .and_then(Model::bounds)
                    .or_else(|| m.bounds())?
                    .center;
                let about = Affine3A::from_translation(c)
                    * Affine3A::from_quat(q)
                    * Affine3A::from_translation(-c);
                Some((m.id, about * m.position))
            })
            .collect();
        for (id, pos) in updates {
            self.set_position(id, pos);
        }
    }

    /// Show or hide a model (no buffer rebuild needed).
    pub fn set_shown(&mut self, id: ModelId, shown: bool) {
        if let Ok(i) = self.models.binary_search_by_key(&id, |m| m.id) {
            self.models[i].shown = shown;
        }
    }

    /// Attach or remove predicted aligned error (no buffer rebuild needed).
    pub fn set_pae(&mut self, id: ModelId, pae: Option<std::sync::Arc<crate::pae::Pae>>) {
        if let Ok(i) = self.models.binary_search_by_key(&id, |m| m.id) {
            self.models[i].pae = pae;
        }
    }

    /// Record the RMSD of a superposition onto `reference`.
    pub fn set_rmsd(&mut self, id: ModelId, reference: ModelId, rmsd: f32) {
        if let Ok(i) = self.models.binary_search_by_key(&id, |m| m.id) {
            self.models[i].rmsd = Some((reference, rmsd));
        }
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
    fn submodels_share_a_number_and_color() {
        let mut scene = Scene::new();
        scene.add(Structure::default());
        let ids = scene.add_models(vec![Structure::default(); 3]);
        assert_eq!(
            ids,
            vec![ModelId::sub(2, 1), ModelId::sub(2, 2), ModelId::sub(2, 3)]
        );
        assert_eq!(ids[1].to_string(), "#2.2");
        let colors: Vec<_> = ids.iter().map(|&i| scene.get(i).unwrap().color).collect();
        assert!(colors.iter().all(|&c| c == colors[0]));
        assert_eq!(scene.add(Structure::default()), ModelId::new(3));
        // Sorted: #1, #2.1, #2.2, #2.3, #3.
        assert_eq!(scene.ids()[1], ModelId::sub(2, 1));
        assert_eq!(scene.ids()[4], ModelId::new(3));
    }

    #[test]
    fn ids_fill_gaps() {
        let mut scene = Scene::new();
        let a = scene.add(Structure::default());
        let b = scene.add(Structure::default());
        let c = scene.add(Structure::default());
        assert_eq!((a.top, b.top, c.top), (1, 2, 3));
        scene.remove(b);
        assert_eq!(scene.add(Structure::default()), ModelId::new(2));
        assert_eq!(scene.add(Structure::default()), ModelId::new(4));
        assert_eq!(scene.ids(), [1, 2, 3, 4].map(ModelId::new).to_vec());
    }
}
