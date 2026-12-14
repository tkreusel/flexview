//! The renderer: per-model GPU buffers cached by revision, the scene pass,
//! the post pass, picking and offscreen images.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

use flexview_core::glam::camera::rh as glam_camera;
use flexview_core::glam::{Affine3A, Mat4, Vec3};
use flexview_core::scene::union_spheres;
use flexview_core::{Model, ModelId, Rgba, Scene, Sphere};
use rayon::prelude::*;
use wgpu::util::DeviceExt;

use crate::gpu::{
    FrameUniform, LabelPipeline, Layouts, ModelUniform, PassMode, PickTarget, Pipelines,
    PostUniform, SHADOW_SIZE, ScenePipelines, SsaoUniform, Target,
};
use crate::instances::{
    CylinderInstance, SphereInstance, build_atoms, residue_colors, ribbon_fingerprint,
};
use crate::labels::{ATLAS_SIZE, LabelInstance, TextAtlas};
use crate::ribbon::{self, Lod, RibbonMesh, RibbonVertex};
use crate::{GfxError, Hit, HitKind};

/// MSAA sample count of offscreen images without supersampling.
const VIEW_SAMPLES: u32 = 4;
/// How much ambient occlusion darkens (0..1) and over what distance (Å).
const AO_STRENGTH: f32 = 0.75;
const AO_RADIUS: f32 = 12.0;
const AO_BIAS: f32 = 0.3;
/// ChimeraX selection outline color.
const SELECTION_COLOR: [f32; 4] = [0.0, 1.0, 0.0, 1.0];

/// What was drawn last frame, for the status bar.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    pub models: usize,
    pub atoms: usize,
    pub bonds: usize,
    pub triangles: usize,
    /// CPU time spent rebuilding buffers this frame.
    pub rebuild_ms: f32,
    /// CPU time to encode and submit the frame (not GPU time).
    pub encode_ms: f32,
}

struct GpuModel {
    revision: u64,
    selection_rev: u64,
    ribbon_key: u64,
    lod: Lod,
    /// Bounding sphere in the structure's own frame.
    local_bounds: Option<Sphere>,
    uniform: wgpu::Buffer,
    residues: wgpu::Buffer,
    residue_count: usize,
    bind_group: wgpu::BindGroup,
    spheres: Option<(wgpu::Buffer, u32)>,
    cylinders: Option<(wgpu::Buffer, u32)>,
    ribbon: Option<(wgpu::Buffer, wgpu::Buffer, u32)>,
    /// Map or molecular surface, kept across rebuilds (made by a job).
    surface: Option<GpuSurface>,
    surface_draw: SurfaceDraw,
}

/// A contour surface on the GPU: shared vertices, triangles and lines.
struct GpuSurface {
    key: u64,
    vertices: wgpu::Buffer,
    /// Per-vertex colors (RGBA8; alpha 0 = use the residue color).
    colors: wgpu::Buffer,
    triangles: Option<(wgpu::Buffer, u32)>,
    lines: Option<(wgpu::Buffer, u32)>,
}

/// How a model's surface is drawn this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SurfaceDraw {
    Hidden,
    Opaque,
    Transparent,
    Mesh,
}

/// A surface being computed on another thread.
struct SurfaceJob {
    key: u64,
    result: std::sync::mpsc::Receiver<flexview_core::isosurface::SurfaceMesh>,
}

/// The pseudobond lines of the scene (distances, contacts, H-bonds), drawn
/// as one internal model in scene coordinates.
const OVERLAY: ModelId = ModelId::sub(u32::MAX, 0);

/// A model to rebuild: previous (ribbon key, LOD) if any, and the target LOD.
type RebuildJob<'a> = (&'a Model, Option<(u64, Lod)>, Lod);

/// CPU-side result of rebuilding one model (made in parallel).
struct Built {
    id: ModelId,
    revision: u64,
    spheres: Vec<SphereInstance>,
    cylinders: Vec<CylinderInstance>,
    colors: Vec<[u32; 2]>,
    /// None: geometry unchanged, keep the old mesh.
    ribbon: Option<(u64, Lod, RibbonMesh)>,
    local_bounds: Option<Sphere>,
    surface_draw: SurfaceDraw,
}

/// Interactive views the renderer keeps a target for (side-by-side viewers).
pub const VIEWS: usize = 2;

const PICK_IDLE: u8 = 0;
const PICK_PENDING: u8 = 1;
const PICK_READY: u8 = 2;
const PICK_FAILED: u8 = 3;

struct PickReadback {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    pos: [u32; 2],
    /// The view (see [`VIEWS`]) the pick was requested in.
    view: usize,
    /// Model per pick slot (slot - 1) when the pick was requested.
    models: Vec<ModelId>,
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layouts: Layouts,
    pipelines: HashMap<u32, Pipelines>,
    frame_buffer: wgpu::Buffer,
    frame_bind_group: wgpu::BindGroup,
    /// Frame uniform of the pick pass (projection zoomed onto one pixel).
    pick_frame_buffer: wgpu::Buffer,
    pick_frame_bind_group: wgpu::BindGroup,
    pick_pipelines: Option<(ScenePipelines, PickTarget)>,
    labels: LabelResources,
    shadow: ShadowResources,
    shadow_frame_buffer: wgpu::Buffer,
    shadow_frame_bind_group: wgpu::BindGroup,
    models: HashMap<ModelId, GpuModel>,
    views: [Option<Target>; VIEWS],
    view_generations: [u64; VIEWS],
    pick: PickReadback,
    /// Models drawn this frame, by pick slot (slot - 1).
    slots: Vec<ModelId>,
    stats: FrameStats,
    adapter_info: String,
    surface_jobs: HashMap<ModelId, SurfaceJob>,
    /// The scene `models` and `surface_jobs` belong to, and the caches of the
    /// other scenes that were drawn (viewer tabs), kept so switching is instant.
    current_scene: Option<flexview_core::SceneUid>,
    parked: HashMap<flexview_core::SceneUid, SceneCaches>,
    /// Draw only part of a larger frame (SVG tiles): the full frame size
    /// and this part's top-left corner, in pixels.
    pub(crate) frame_region: Option<([u32; 2], [u32; 2])>,
    /// Compute surfaces on this thread (images: the result must be in the
    /// picture) or in the background (the window: keep drawing the old one).
    blocking_surfaces: bool,
}

/// GPU buffers and surface jobs of one scene.
type SceneCaches = (HashMap<ModelId, GpuModel>, HashMap<ModelId, SurfaceJob>);

/// Shadow map of the key light, its depth-only pipelines (created on first
/// use), a comparison sampler and a 1×1 stand-in texture.
struct ShadowResources {
    map_view: wgpu::TextureView,
    dummy: wgpu::TextureView,
    sampler: wgpu::Sampler,
    pipelines: Option<ScenePipelines>,
}

impl ShadowResources {
    fn new(device: &wgpu::Device) -> ShadowResources {
        let depth = |label, size| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: crate::gpu::DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let map = depth("shadow map", SHADOW_SIZE);
        let dummy = depth("no shadow map", 1).create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        ShadowResources {
            map_view: map.create_view(&Default::default()),
            dummy,
            sampler,
            pipelines: None,
        }
    }
}

/// Label pipeline, text atlas and its texture.
struct LabelResources {
    pipeline: LabelPipeline,
    atlas: TextAtlas,
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

impl LabelResources {
    fn new(device: &wgpu::Device, layouts: &Layouts) -> LabelResources {
        let pipeline = LabelPipeline::new(device, layouts);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("label atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("label atlas"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let view = texture.create_view(&Default::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("label atlas"),
            layout: &pipeline.atlas_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        LabelResources {
            pipeline,
            atlas: TextAtlas::default(),
            texture,
            bind_group,
        }
    }
}

/// What a scene pass draws besides the plain scene.
#[derive(Clone, Copy)]
pub(crate) struct PassOptions {
    /// Lighting only: every surface mid gray, no specular, no depth cue,
    /// no labels (SVG shade bands).
    pub white: bool,
    /// Silhouettes and the selection outline.
    pub outlines: bool,
    /// Text labels (off for the SVG raster style: they become `<text>`).
    pub labels: bool,
}

impl PassOptions {
    pub const NORMAL: PassOptions = PassOptions {
        white: false,
        outlines: true,
        labels: true,
    };
}

/// Images of one frame for SVG tracing, all `size` pixels, row-major.
pub(crate) struct TraceImages {
    pub size: [u32; 2],
    /// Pick IDs: model slot, flags, item low, item high (slot 0 = background).
    pub ids: Vec<[u16; 4]>,
    /// Model of each pick slot (slot n is `slots[n - 1]`).
    pub slots: Vec<ModelId>,
    /// View depth (distance in front of the camera); `far` for background.
    pub depth: Vec<f32>,
    /// Lighting only (gray, RGBA8), if requested.
    pub light: Option<Vec<u8>>,
    /// Transparent surfaces in front of the opaque scene (pick IDs; slot 0
    /// where there are none), if any are shown.
    pub overlay: Option<Vec<[u16; 4]>>,
    /// Mesh-style maps shown (not exported).
    pub meshes: usize,
    /// Depth of the transparent surfaces where they are drawn.
    pub overlay_depth: Option<Vec<f32>>,
    /// Depth cue as on screen: (start, end) view depth and fog color.
    pub depth_cue: Option<([f32; 2], [f32; 3])>,
    pub near: f32,
    pub far: f32,
}

struct Readback {
    buffer: wgpu::Buffer,
    row: usize,
    padded: usize,
    rows: usize,
}

/// Label instances of one model for this frame.
struct ModelLabels {
    id: ModelId,
    instances: Vec<LabelInstance>,
}

/// Camera-derived values for one frame.
struct FrameSetup {
    view: Mat4,
    uniform: FrameUniform,
    near: f32,
    far: f32,
    /// Bounds of the shown models in view space (for the shadow map).
    bounds_view: Option<Sphere>,
}

impl Renderer {
    /// Use an existing device (eframe's), so the 3D view and the UI share it.
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, adapter_info: String) -> Renderer {
        let layouts = Layouts::new(&device);
        let labels = LabelResources::new(&device, &layouts);
        let shadow = ShadowResources::new(&device);
        // The main pass samples the shadow map; passes that may render
        // into it (shadow) or do not need it (pick) bind a 1×1 stand-in.
        let frame_uniform = |label, shadow_view: &wgpu::TextureView| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size_of::<FrameUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &layouts.frame,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(shadow_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&shadow.sampler),
                    },
                ],
            });
            (buffer, group)
        };
        let (frame_buffer, frame_bind_group) = frame_uniform("frame", &shadow.map_view);
        let (pick_frame_buffer, pick_frame_bind_group) = frame_uniform("pick frame", &shadow.dummy);
        let (shadow_frame_buffer, shadow_frame_bind_group) =
            frame_uniform("shadow frame", &shadow.dummy);
        let pick = PickReadback {
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("pick readback"),
                size: 256,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            state: Arc::new(AtomicU8::new(PICK_IDLE)),
            pos: [0, 0],
            view: 0,
            models: Vec::new(),
        };
        Renderer {
            device,
            queue,
            layouts,
            pipelines: HashMap::new(),
            frame_buffer,
            frame_bind_group,
            pick_frame_buffer,
            pick_frame_bind_group,
            pick_pipelines: None,
            labels,
            shadow,
            shadow_frame_buffer,
            shadow_frame_bind_group,
            models: HashMap::new(),
            views: [None, None],
            view_generations: [0; VIEWS],
            pick,
            slots: Vec::new(),
            stats: FrameStats::default(),
            adapter_info,
            surface_jobs: HashMap::new(),
            current_scene: None,
            parked: HashMap::new(),
            frame_region: None,
            blocking_surfaces: true,
        }
    }

    /// Surfaces are being computed in the background: draw again soon.
    pub fn busy(&self) -> bool {
        !self.surface_jobs.is_empty()
    }

    /// A renderer with its own device and no window (`--nogui`, tests,
    /// benchmarks).
    pub fn headless() -> Result<Renderer, GfxError> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| GfxError::NoAdapter(e.to_string()))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("flexview headless"),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let info = adapter.get_info();
        Ok(Renderer::new(
            device,
            queue,
            format!("{} ({:?})", info.name, info.backend),
        ))
    }

    pub fn adapter_info(&self) -> &str {
        &self.adapter_info
    }

    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    /// Changes whenever the view texture is recreated (window resize), so
    /// the app knows to re-register it with egui.
    pub fn view_generation(&self) -> u64 {
        self.view_generations[0]
    }

    /// [`Self::view_generation`] of view `view`.
    pub fn view_generation_in(&self, view: usize) -> u64 {
        self.view_generations[view]
    }

    /// The texture written by the last [`Self::render`].
    pub fn view_texture(&self) -> Option<&wgpu::TextureView> {
        self.view_texture_in(0)
    }

    /// The texture written by the last render into view `view`.
    pub fn view_texture_in(&self, view: usize) -> Option<&wgpu::TextureView> {
        self.views[view].as_ref().map(|t| &t.out_color_view)
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    fn pipelines(&mut self, samples: u32) -> &Pipelines {
        let (device, layouts) = (&self.device, &self.layouts);
        self.pipelines
            .entry(samples)
            .or_insert_with(|| Pipelines::new(device, layouts, samples))
    }

    /// Make the GPU caches those of `scene`: the caches of the scene drawn
    /// before are parked (not dropped), so going back and forth between
    /// scenes rebuilds nothing.
    fn activate(&mut self, scene: &Scene) {
        let uid = scene.uid();
        if self.current_scene == Some(uid) {
            return;
        }
        if let Some(old) = self.current_scene {
            let caches = (
                std::mem::take(&mut self.models),
                std::mem::take(&mut self.surface_jobs),
            );
            self.parked.insert(old, caches);
        }
        let (models, jobs) = self.parked.remove(&uid).unwrap_or_default();
        self.models = models;
        self.surface_jobs = jobs;
        self.current_scene = Some(uid);
    }

    /// Drop the GPU caches of a scene that is gone (a closed viewer tab).
    pub fn forget_scene(&mut self, uid: flexview_core::SceneUid) {
        self.parked.remove(&uid);
        if self.current_scene == Some(uid) {
            self.models.clear();
            self.surface_jobs.clear();
            self.current_scene = None;
        }
    }

    /// Render the scene into the interactive view texture of `size` pixels
    /// and return its view (an sRGB texture). `scale` is the UI scale
    /// (pixels per point), used for line widths. If `pick` is a pixel
    /// position, its pick ID is read back; collect it with [`Self::poll_pick`].
    pub fn render(
        &mut self,
        scene: &Scene,
        size: [u32; 2],
        scale: f32,
        pick: Option<[u32; 2]>,
    ) -> &wgpu::TextureView {
        self.render_in(0, scene, size, scale, pick)
    }

    /// [`Self::render`] into view `view`: each of the [`VIEWS`] has its own
    /// texture, so two viewers can be drawn in one frame.
    pub fn render_in(
        &mut self,
        view: usize,
        scene: &Scene,
        size: [u32; 2],
        scale: f32,
        pick: Option<[u32; 2]>,
    ) -> &wgpu::TextureView {
        self.activate(scene);
        self.blocking_surfaces = false;
        let size = [size[0].max(1), size[1].max(1)];
        let samples = if scene.graphics.quality.antialias > 1 {
            4
        } else {
            1
        };
        if self.views[view]
            .as_ref()
            .is_none_or(|t| t.size != size || t.samples != samples)
        {
            self.pipelines(samples);
            let target = Target::new(&self.device, &self.pipelines[&samples], size);
            self.views[view] = Some(target);
            self.view_generations[view] += 1;
        }
        let target = self.views[view].take().expect("view target");
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("view"),
            });
        let frame = self.encode(&mut encoder, &target, scene, scale, PassOptions::NORMAL);

        let pick = pick.filter(|p| {
            p[0] < size[0] && p[1] < size[1] && self.pick.state.load(Ordering::Acquire) == PICK_IDLE
        });
        if let Some(p) = pick {
            self.encode_pick(&mut encoder, scene, frame, size, p);
            let (_, pick_target) = self.pick_pipelines.as_ref().expect("pick pipelines");
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &pick_target.id,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &self.pick.buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(256),
                        rows_per_image: Some(1),
                    },
                },
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.queue.submit([encoder.finish()]);
        if let Some(p) = pick {
            self.pick.pos = p;
            self.pick.view = view;
            self.pick.models.clone_from(&self.slots);
            self.pick.state.store(PICK_PENDING, Ordering::Release);
            let state = self.pick.state.clone();
            self.pick
                .buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |r| {
                    state.store(
                        if r.is_ok() { PICK_READY } else { PICK_FAILED },
                        Ordering::Release,
                    );
                });
        }
        self.views[view] = Some(target);
        &self.views[view]
            .as_ref()
            .expect("view target")
            .out_color_view
    }

    /// The result of the last pick request, once the GPU has delivered it:
    /// `Some((pixel, hit))`, where `hit` is None over the background.
    pub fn poll_pick(&mut self) -> Option<([u32; 2], Option<Hit>)> {
        self.poll_pick_in(0)
    }

    /// [`Self::poll_pick`] for a pick requested in view `view`; a result that
    /// belongs to another view stays for that view to collect.
    pub fn poll_pick_in(&mut self, view: usize) -> Option<([u32; 2], Option<Hit>)> {
        let _ = self.device.poll(wgpu::PollType::Poll);
        if self.pick.view != view && self.pick.state.load(Ordering::Acquire) == PICK_READY {
            return None;
        }
        match self.pick.state.load(Ordering::Acquire) {
            PICK_READY => {
                let raw: Option<[u16; 4]> = {
                    let data = self.pick.buffer.slice(..8).get_mapped_range().ok();
                    data.map(|data| {
                        let mut raw = [0u16; 4];
                        for (i, v) in raw.iter_mut().enumerate() {
                            *v = u16::from_le_bytes([data[2 * i], data[2 * i + 1]]);
                        }
                        raw
                    })
                };
                self.pick.buffer.unmap();
                self.pick.state.store(PICK_IDLE, Ordering::Release);
                raw.map(|raw| (self.pick.pos, decode_pick(raw, &self.pick.models)))
            }
            PICK_FAILED => {
                self.pick.state.store(PICK_IDLE, Ordering::Release);
                None
            }
            _ => None,
        }
    }

    /// True while a pick readback is in flight (keep repainting to collect it).
    pub fn pick_pending(&self) -> bool {
        self.pick.state.load(Ordering::Acquire) != PICK_IDLE
    }

    /// Block until the GPU has finished all submitted work (benchmarks).
    pub fn wait_idle(&self) {
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }

    /// Render an image offscreen: `width`×`height` pixels of RGBA8 (sRGB),
    /// supersampled `supersample`× in each direction.
    pub fn render_image(
        &mut self,
        scene: &Scene,
        width: u32,
        height: u32,
        supersample: u32,
    ) -> Result<Vec<u8>, GfxError> {
        self.render_image_with(scene, width, height, supersample, PassOptions::NORMAL)
    }

    pub(crate) fn render_image_with(
        &mut self,
        scene: &Scene,
        width: u32,
        height: u32,
        supersample: u32,
        opts: PassOptions,
    ) -> Result<Vec<u8>, GfxError> {
        self.activate(scene);
        self.blocking_surfaces = true;
        if width == 0 || height == 0 {
            return Err(GfxError::Size(width, height));
        }
        let max = self.device.limits().max_texture_dimension_2d;
        if width > max || height > max {
            return Err(GfxError::Size(width, height));
        }
        let mut ss = supersample.max(1);
        while ss > 1 && (width * ss > max || height * ss > max) {
            ss -= 1;
        }
        // Supersampling already antialiases; skip MSAA then to save memory.
        let samples = if ss > 1 { 1 } else { VIEW_SAMPLES };
        let size = [width * ss, height * ss];
        self.pipelines(samples);
        let target = Target::new(&self.device, &self.pipelines[&samples], size);

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("image"),
            });
        self.encode(&mut encoder, &target, scene, ss as f32, opts);
        let readback = self.copy_out(
            &mut encoder,
            &target.out_color,
            wgpu::TextureAspect::All,
            size,
            4,
        );
        self.queue.submit([encoder.finish()]);
        let big = self.read_back(readback)?;
        Ok(downsample(&big, size[0], size[1], ss))
    }

    /// Copy a texture into a new mappable buffer (rows padded to 256 bytes).
    fn copy_out(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        aspect: wgpu::TextureAspect,
        size: [u32; 2],
        bytes_per_pixel: u32,
    ) -> Readback {
        let row = size[0] as u64 * bytes_per_pixel as u64;
        let padded = row.div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: padded * size[1] as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(size[1]),
                },
            },
            wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
        );
        Readback {
            buffer,
            row: row as usize,
            padded: padded as usize,
            rows: size[1] as usize,
        }
    }

    /// Wait for a submitted [`Self::copy_out`] and return the unpadded bytes.
    fn read_back(&self, rb: Readback) -> Result<Vec<u8>, GfxError> {
        let state = Arc::new(AtomicU8::new(PICK_PENDING));
        let s2 = state.clone();
        rb.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| {
                s2.store(
                    if r.is_ok() { PICK_READY } else { PICK_FAILED },
                    Ordering::Release,
                );
            });
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        if state.load(Ordering::Acquire) != PICK_READY {
            return Err(GfxError::Readback);
        }
        let out = {
            let data = rb
                .buffer
                .slice(..)
                .get_mapped_range()
                .map_err(|_| GfxError::Readback)?;
            let mut out = Vec::with_capacity(rb.row * rb.rows);
            for y in 0..rb.rows {
                let start = y * rb.padded;
                out.extend_from_slice(&data[start..start + rb.row]);
            }
            out
        };
        rb.buffer.unmap();
        Ok(out)
    }

    /// Render the images SVG export traces, at `size` pixels: pick IDs and
    /// depth, plus the lighting-only image if `want_light`. `scale` is
    /// trace pixels per output pixel.
    pub(crate) fn render_trace(
        &mut self,
        scene: &Scene,
        size: [u32; 2],
        scale: f32,
        want_light: bool,
    ) -> Result<TraceImages, GfxError> {
        self.activate(scene);
        self.blocking_surfaces = true;
        let light = if want_light {
            self.pipelines(1);
            let target = Target::new(&self.device, &self.pipelines[&1], size);
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("trace light"),
                });
            let opts = PassOptions {
                white: true,
                outlines: false,
                labels: false,
            };
            self.encode(&mut encoder, &target, scene, scale, opts);
            let rb = self.copy_out(
                &mut encoder,
                &target.out_color,
                wgpu::TextureAspect::All,
                size,
                4,
            );
            // Submitted before the ID pass rewrites the frame uniform.
            self.queue.submit([encoder.finish()]);
            Some(self.read_back(rb)?)
        } else {
            None
        };

        // Pick IDs for the whole frame with the normal projection.
        self.sync(scene, size);
        let setup = self.setup_frame(scene, size, false);
        self.write_model_uniforms(scene, setup.view);
        self.queue.write_buffer(
            &self.pick_frame_buffer,
            0,
            bytemuck::bytes_of(&setup.uniform),
        );
        if self.pick_pipelines.is_none() {
            self.pick_pipelines = Some((
                ScenePipelines::new(&self.device, &self.layouts, 1, PassMode::Pick),
                PickTarget::new(&self.device, [1, 1]),
            ));
        }
        let pick_target = PickTarget::new(&self.device, size);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("trace ids"),
            });
        {
            let (pipes, _) = self.pick_pipelines.as_ref().expect("pick pipelines");
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("trace ids"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &pick_target.id_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &pick_target.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.pick_frame_bind_group, &[]);
            let drawn = self.drawn(scene, false);
            draw_models(&mut pass, pipes, &drawn, None);
        }
        let ids_rb = self.copy_out(
            &mut encoder,
            &pick_target.id,
            wgpu::TextureAspect::All,
            size,
            8,
        );
        let depth_rb = self.copy_out(
            &mut encoder,
            &pick_target.depth_texture,
            wgpu::TextureAspect::DepthOnly,
            size,
            4,
        );
        // Transparent surfaces: their IDs where they are in front of the
        // opaque scene (its depth kept, IDs cleared).
        let drawn_draws: Vec<SurfaceDraw> = scene
            .models()
            .iter()
            .filter(|m| m.shown)
            .filter_map(|m| self.models.get(&m.id).map(|g| g.surface_draw))
            .collect();
        let meshes = drawn_draws
            .iter()
            .filter(|d| **d == SurfaceDraw::Mesh)
            .count();
        let overlay_rb = drawn_draws.contains(&SurfaceDraw::Transparent).then(|| {
            let (pipes, _) = self.pick_pipelines.as_ref().expect("pick pipelines");
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("trace transparent"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &pick_target.id_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &pick_target.depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(0, &self.pick_frame_bind_group, &[]);
                pass.set_pipeline(&pipes.surface);
                for m in scene.models().iter().filter(|m| m.shown) {
                    let Some(gm) = self.models.get(&m.id) else {
                        continue;
                    };
                    if gm.surface_draw != SurfaceDraw::Transparent {
                        continue;
                    }
                    if let Some(s) = &gm.surface {
                        if let Some((ib, n)) = &s.triangles {
                            pass.set_bind_group(1, &gm.bind_group, &[]);
                            pass.set_vertex_buffer(0, s.vertices.slice(..));
                            pass.set_vertex_buffer(1, s.colors.slice(..));
                            pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                            pass.draw_indexed(0..*n, 0, 0..1);
                        }
                    }
                }
            }
            (
                self.copy_out(
                    &mut encoder,
                    &pick_target.id,
                    wgpu::TextureAspect::All,
                    size,
                    8,
                ),
                self.copy_out(
                    &mut encoder,
                    &pick_target.depth_texture,
                    wgpu::TextureAspect::DepthOnly,
                    size,
                    4,
                ),
            )
        });
        self.queue.submit([encoder.finish()]);
        let ids_raw = self.read_back(ids_rb)?;
        let depth_raw = self.read_back(depth_rb)?;
        let decode = |raw: &[u8]| -> Vec<[u16; 4]> {
            raw.par_chunks_exact(8)
                .map(|c| {
                    [
                        u16::from_le_bytes([c[0], c[1]]),
                        u16::from_le_bytes([c[2], c[3]]),
                        u16::from_le_bytes([c[4], c[5]]),
                        u16::from_le_bytes([c[6], c[7]]),
                    ]
                })
                .collect()
        };
        let ids = decode(&ids_raw);
        let (near, far) = (setup.near, setup.far);
        // Same linearization as the post pass.
        let linear = |raw: &[u8]| -> Vec<f32> {
            raw.par_chunks_exact(4)
                .map(|c| {
                    let d = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                    near * far / (far - d * (far - near))
                })
                .collect()
        };
        let (overlay, overlay_depth) = match overlay_rb {
            Some((ids, depth)) => (
                Some(decode(&self.read_back(ids)?)),
                Some(linear(&self.read_back(depth)?)),
            ),
            None => (None, None),
        };
        let u = &setup.uniform;
        let depth_cue = (u.shade[3] > 0.5).then(|| {
            (
                [u.shade[1], u.shade[2]],
                [u.fog_color[0], u.fog_color[1], u.fog_color[2]],
            )
        });
        let depth = linear(&depth_raw);
        Ok(TraceImages {
            size,
            ids,
            slots: self.slots.clone(),
            depth,
            light,
            overlay,
            meshes,
            overlay_depth,
            depth_cue,
            near,
            far,
        })
    }

    /// [`Self::render_image`] and write it as PNG.
    pub fn save_png(
        &mut self,
        scene: &Scene,
        path: &Path,
        width: u32,
        height: u32,
        supersample: u32,
    ) -> Result<(), GfxError> {
        let mut pixels = self.render_image(scene, width, height, supersample)?;
        crate::key::draw_png(scene, &mut pixels, width, height);
        write_png(path, width, height, &pixels)
    }

    /// Bring GPU buffers up to date with the scene (shown models only).
    /// Ribbon detail per shown model: from its size on screen, limited by a
    /// segment budget over the models in view, or fixed by
    /// `graphics quality ribbonDivisions`. `None` for models out of view.
    fn target_lods(scene: &Scene, size: [u32; 2]) -> Vec<(ModelId, Option<Lod>)> {
        let mut cam = scene.camera;
        cam.aspect = size[0] as f32 / size[1].max(1) as f32;
        let view = cam.view_matrix();
        let tan = (cam.fov_y * 0.5).tan();
        let mut out = Vec::new();
        let mut visible_residues = 0;
        let mut px_per_residue = Vec::new();
        for m in scene.models().iter().filter(|m| m.shown) {
            let Some(b) = m.bounds() else {
                out.push((m.id, None));
                px_per_residue.push(0.0);
                continue;
            };
            let c = view.transform_point3(b.center);
            let depth = -c.z;
            // Beyond the edges of the view (with the sphere's margin)?
            let half_h = depth.max(1e-3) * tan;
            let half_w = half_h * cam.aspect;
            let visible = depth + b.radius > 0.0
                && c.x.abs() <= half_w + b.radius
                && c.y.abs() <= half_h + b.radius;
            let pixel = 2.0 * depth.max(b.radius * 0.5).max(1.0) * tan / size[1].max(1) as f32;
            px_per_residue.push(3.8 / pixel);
            if visible {
                visible_residues += m.structure.residues.len();
                out.push((m.id, Some(Lod::for_total_residues(0))));
            } else {
                out.push((m.id, None));
            }
        }
        let budget = Lod::for_total_residues(visible_residues);
        let fixed = scene.graphics.quality.ribbon_divisions;
        for ((_, lod), px) in out.iter_mut().zip(px_per_residue) {
            if let Some(l) = lod {
                *l = match fixed {
                    Some(d) => Lod {
                        divisions: d.clamp(1, 20),
                        sides: 12,
                    },
                    None => Lod::for_screen(px).min(budget),
                };
            }
        }
        out
    }

    fn sync(&mut self, scene: &Scene, size: [u32; 2]) {
        self.activate(scene);
        let start = Instant::now();
        self.models
            .retain(|id, _| *id == OVERLAY || scene.get(*id).is_some());
        let sel_rev = scene.selection.revision();
        let targets = Self::target_lods(scene, size);
        let total: usize = scene
            .models()
            .iter()
            .filter(|m| m.shown)
            .map(|m| m.structure.residues.len())
            .sum();
        // Models never built and out of view start at the overall budget.
        let fallback = Lod::for_total_residues(total);
        let jobs: Vec<RebuildJob<'_>> = scene
            .models()
            .iter()
            .filter(|m| m.shown)
            .zip(targets.iter().map(|t| t.1))
            .filter_map(|(m, target)| match self.models.get(&m.id) {
                None => Some((m, None, target.unwrap_or(fallback))),
                Some(g) => {
                    let lod = target.unwrap_or(g.lod);
                    let changed = g.revision != m.revision || g.selection_rev != sel_rev;
                    if changed || lod.differs_from(g.lod) {
                        // A new LOD forces the mesh rebuild (key 0 never matches).
                        let key = if lod.differs_from(g.lod) {
                            0
                        } else {
                            g.ribbon_key
                        };
                        Some((m, Some((key, g.lod)), lod))
                    } else {
                        None
                    }
                }
            })
            .collect();
        if !jobs.is_empty() {
            let built: Vec<Built> = jobs
                .par_iter()
                .map(|(m, prev, lod)| build_model(m, scene.selection.mask(m.id), *prev, *lod))
                .collect();
            for b in built {
                self.upload(b, sel_rev);
            }
        }
        self.sync_surfaces(scene);
        self.sync_overlay(scene, sel_rev);
        self.stats.rebuild_ms = if jobs.is_empty() {
            0.0
        } else {
            start.elapsed().as_secs_f32() * 1000.0
        };
    }

    /// Models to draw this frame; `overlay`: with the pseudobond lines.
    fn drawn(&self, scene: &Scene, overlay: bool) -> Vec<&GpuModel> {
        let mut drawn: Vec<&GpuModel> = scene
            .models()
            .iter()
            .filter(|m| m.shown)
            .filter_map(|m| self.models.get(&m.id))
            .collect();
        if overlay && !scene.pseudobonds.is_empty() {
            drawn.extend(self.models.get(&OVERLAY));
        }
        drawn
    }

    /// Dashed cylinders for every pseudobond whose atoms' models are shown,
    /// in scene coordinates (rebuilt each frame: they follow moving models).
    fn sync_overlay(&mut self, scene: &Scene, sel_rev: u64) {
        if scene.pseudobonds.is_empty() {
            self.models.remove(&OVERLAY);
            return;
        }
        let mut cylinders = Vec::new();
        for g in &scene.pseudobonds {
            for &(a, b) in &g.bonds {
                let (Some(ma), Some(mb)) = (scene.get(a.0), scene.get(b.0)) else {
                    continue;
                };
                let n = (ma.structure.atoms.len(), mb.structure.atoms.len());
                if !ma.shown || !mb.shown || a.1 as usize >= n.0 || b.1 as usize >= n.1 {
                    continue;
                }
                let (p, q) = (ma.scene_coord(a.1 as usize), mb.scene_coord(b.1 as usize));
                let mut dash = |t0: f32, t1: f32| {
                    cylinders.push(CylinderInstance {
                        p0: p.lerp(q, t0).to_array(),
                        radius: g.radius,
                        p1: p.lerp(q, t1).to_array(),
                        flags: 0,
                        color0: g.color,
                        color1: g.color,
                        atom0: 0,
                        atom1: 0,
                    });
                };
                if g.dashes == 0 {
                    dash(0.0, 1.0);
                } else {
                    let seg = 1.0 / (2 * g.dashes - 1) as f32;
                    for k in 0..g.dashes {
                        let t0 = 2.0 * k as f32 * seg;
                        dash(t0, t0 + seg);
                    }
                }
            }
        }
        self.upload(
            Built {
                id: OVERLAY,
                revision: 0,
                spheres: Vec::new(),
                cylinders,
                colors: Vec::new(),
                ribbon: Some((0, Lod::for_total_residues(1), RibbonMesh::default())),
                local_bounds: None,
                surface_draw: SurfaceDraw::Hidden,
            },
            sel_rev,
        );
    }

    /// Bring each shown map's surface up to date: compute it here when
    /// blocking, else in the background (one job per model at a time; a
    /// finished job is shown even if the level moved on, then the next
    /// starts), keeping the previous surface on screen meanwhile.
    fn sync_surfaces(&mut self, scene: &Scene) {
        use flexview_core::isosurface::contour;
        self.surface_jobs.retain(|id, _| scene.get(*id).is_some());
        for m in scene.models().iter().filter(|m| m.shown) {
            if let Some(ms) = &m.surface {
                // Computed by the `surface` command: just upload new meshes
                // (or new per-vertex colors).
                let key = {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    (Arc::as_ptr(&ms.mesh) as usize).hash(&mut h);
                    ms.vertex_colors
                        .as_ref()
                        .map(|c| Arc::as_ptr(c) as usize)
                        .hash(&mut h);
                    h.finish() | 1
                };
                let have = self
                    .models
                    .get(&m.id)
                    .and_then(|g| g.surface.as_ref())
                    .map(|s| s.key);
                if ms.shown && have != Some(key) {
                    let (mesh, residues) = (ms.mesh.clone(), ms.vertex_residue.clone());
                    let colors = ms.vertex_colors.clone();
                    self.upload_surface(
                        m.id,
                        key,
                        &mesh,
                        Some(&residues),
                        colors.as_deref().map(|v| &v[..]),
                    );
                }
                continue;
            }
            let Some(v) = &m.volume else { continue };
            if !v.display.surface_shown {
                continue;
            }
            let key = surface_key(v);
            let have = self
                .models
                .get(&m.id)
                .and_then(|g| g.surface.as_ref())
                .map(|s| s.key);
            if have == Some(key) {
                self.surface_jobs.remove(&m.id);
                continue;
            }
            if let Some(job) = self.surface_jobs.get(&m.id) {
                match job.result.try_recv() {
                    Ok(mesh) => {
                        let done = job.key;
                        self.surface_jobs.remove(&m.id);
                        self.upload_surface(m.id, done, &mesh, None, None);
                        if done == key {
                            continue;
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) if !self.blocking_surfaces => {
                        continue;
                    }
                    Err(_) => {
                        self.surface_jobs.remove(&m.id);
                    }
                }
            }
            let (grid, level, step) = (v.grid.clone(), v.display.level, v.display.step);
            // Meshes follow the map's own grid; surfaces may be refined.
            let refine = v.display.style == flexview_core::volume::VolumeStyle::Surface;
            if self.blocking_surfaces {
                let mesh = contour(&grid, level, step, refine);
                self.upload_surface(m.id, key, &mesh, None, None);
            } else {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(contour(&grid, level, step, refine));
                });
                self.surface_jobs
                    .insert(m.id, SurfaceJob { key, result: rx });
            }
        }
    }

    fn upload_surface(
        &mut self,
        id: ModelId,
        key: u64,
        mesh: &flexview_core::isosurface::SurfaceMesh,
        residues: Option<&[u32]>,
        vertex_colors: Option<&[Rgba]>,
    ) {
        let Some(gm) = self.models.get_mut(&id) else {
            return;
        };
        let device = &self.device;
        let vertices: Vec<RibbonVertex> = mesh
            .positions
            .iter()
            .zip(&mesh.normals)
            .enumerate()
            .map(|(i, (p, n))| RibbonVertex {
                pos: *p,
                normal: ribbon::pack_normal(Vec3::from(*n)),
                residue: residues.and_then(|r| r.get(i).copied()).unwrap_or(0),
            })
            .collect();
        let buffer = |label: &str, data: &[u8], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: data,
                usage,
            })
        };
        let indices = |label: &str, idx: &[u32]| {
            (!idx.is_empty()).then(|| {
                (
                    buffer(label, bytemuck::cast_slice(idx), wgpu::BufferUsages::INDEX),
                    idx.len() as u32,
                )
            })
        };
        let n = mesh.positions.len().max(1);
        let colors: Vec<Rgba> = match vertex_colors {
            Some(c) if c.len() == mesh.positions.len() => c.to_vec(),
            _ => vec![[0; 4]; n],
        };
        let colors = buffer(
            "surface colors",
            bytemuck::cast_slice(&colors),
            wgpu::BufferUsages::VERTEX,
        );
        gm.surface = Some(GpuSurface {
            key,
            colors,
            vertices: buffer(
                "surface vertices",
                bytemuck::cast_slice(if vertices.is_empty() {
                    &[RibbonVertex {
                        pos: [0.0; 3],
                        normal: [0; 4],
                        residue: 0,
                    }]
                } else {
                    &vertices[..]
                }),
                wgpu::BufferUsages::VERTEX,
            ),
            triangles: indices("surface triangles", &mesh.triangles),
            lines: indices("surface lines", &mesh.lines),
        });
    }

    fn upload(&mut self, b: Built, sel_rev: u64) {
        let device = &self.device;
        let instance_buffer = |label: &str, data: &[u8], count: usize| {
            (count > 0).then(|| {
                let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents: data,
                    usage: wgpu::BufferUsages::VERTEX,
                });
                (buf, count as u32)
            })
        };
        let spheres = instance_buffer("spheres", bytemuck::cast_slice(&b.spheres), b.spheres.len());
        let cylinders = instance_buffer(
            "cylinders",
            bytemuck::cast_slice(&b.cylinders),
            b.cylinders.len(),
        );
        let mut colors = b.colors;
        if colors.is_empty() {
            colors.push([0, 0]); // storage buffers cannot be empty
        }

        let mut existing = self.models.remove(&b.id);
        let surface = existing.as_mut().and_then(|g| g.surface.take());
        let (uniform, residues, bind_group) = match existing.as_ref() {
            Some(g) if g.residue_count == colors.len() => {
                self.queue
                    .write_buffer(&g.residues, 0, bytemuck::cast_slice(&colors));
                (g.uniform.clone(), g.residues.clone(), g.bind_group.clone())
            }
            _ => {
                let uniform = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("model"),
                    size: size_of::<ModelUniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let residues = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("residue colors"),
                    contents: bytemuck::cast_slice(&colors),
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                });
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("model"),
                    layout: &self.layouts.model,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: uniform.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: residues.as_entire_binding(),
                        },
                    ],
                });
                (uniform, residues, bind_group)
            }
        };

        let (ribbon_key, lod, ribbon) = match (b.ribbon, existing) {
            (Some((key, lod, mesh)), _) => {
                let gpu = (!mesh.indices.is_empty()).then(|| {
                    let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("ribbon vertices"),
                        contents: bytemuck::cast_slice(&mesh.vertices),
                        usage: wgpu::BufferUsages::VERTEX,
                    });
                    let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("ribbon indices"),
                        contents: bytemuck::cast_slice(&mesh.indices),
                        usage: wgpu::BufferUsages::INDEX,
                    });
                    (vb, ib, mesh.indices.len() as u32)
                });
                (key, lod, gpu)
            }
            (None, Some(old)) => (old.ribbon_key, old.lod, old.ribbon),
            (None, None) => unreachable!("new models always build a ribbon"),
        };

        self.models.insert(
            b.id,
            GpuModel {
                revision: b.revision,
                selection_rev: sel_rev,
                ribbon_key,
                lod,
                local_bounds: b.local_bounds,
                uniform,
                residues,
                residue_count: colors.len(),
                bind_group,
                spheres,
                cylinders,
                ribbon,
                surface,
                surface_draw: b.surface_draw,
            },
        );
    }

    fn setup_frame(&self, scene: &Scene, size: [u32; 2], white: bool) -> FrameSetup {
        let mut cam = scene.camera;
        cam.aspect = match self.frame_region {
            Some((full, _)) => full[0] as f32 / full[1] as f32,
            None => size[0] as f32 / size[1] as f32,
        };
        let spheres: Vec<Sphere> = scene
            .models()
            .iter()
            .filter(|m| m.shown)
            .filter_map(|m| {
                let b = self.models.get(&m.id)?.local_bounds?;
                Some(Sphere {
                    center: m.position.transform_point3(b.center),
                    radius: b.radius,
                })
            })
            .collect();
        let bounds = union_spheres(&spheres);
        let (near, far) = cam.near_far(bounds);
        let view = cam.view_matrix();
        let mut proj = cam.projection(near, far);
        if let Some((full, [x0, y0])) = self.frame_region {
            // Map this part of the full frame onto the whole viewport.
            let (sx, sy) = (
                full[0] as f32 / size[0] as f32,
                full[1] as f32 / size[1] as f32,
            );
            let bx = sx - 1.0 - 2.0 * x0 as f32 / size[0] as f32;
            let by = 1.0 - sy + 2.0 * y0 as f32 / size[1] as f32;
            let crop = Mat4::from_cols(
                flexview_core::glam::Vec4::new(sx, 0.0, 0.0, 0.0),
                flexview_core::glam::Vec4::new(0.0, sy, 0.0, 0.0),
                flexview_core::glam::Vec4::new(0.0, 0.0, 1.0, 0.0),
                flexview_core::glam::Vec4::new(bx, by, 0.0, 1.0),
            );
            proj = crop * proj;
        }
        let g = &scene.graphics;
        let bg = rgba_f32(g.background);
        let key = Vec3::new(0.577, -0.577, -0.577).normalize();
        let fill = Vec3::new(-0.2, -0.2, -0.959).normalize();
        let uniform = FrameUniform {
            proj: proj.to_cols_array_2d(),
            viewport: [
                size[0] as f32,
                size[1] as f32,
                1.0 / size[0] as f32,
                1.0 / size[1] as f32,
            ],
            key_dir: key.extend(0.0).to_array(),
            fill_dir: fill.extend(0.0).to_array(),
            // Light intensities times ChimeraX's reflectivity 0.8.
            light: [
                0.8 * g.lighting.key_intensity,
                0.8 * g.lighting.fill_intensity,
                0.8 * g.lighting.ambient_intensity,
                if white { 0.0 } else { g.material.specular },
            ],
            shade: [
                g.material.exponent,
                near + 0.5 * (far - near),
                far,
                if g.lighting.depth_cue && !white {
                    1.0
                } else {
                    0.0
                },
            ],
            fog_color: bg,
            shadow_mat: Mat4::IDENTITY.to_cols_array_2d(),
            shadow: [0.0; 4],
            ray: [0.0; 4],
            // y: toon bands (not in the SVG lighting pass, which bands itself).
            mode: [
                if white { 1.0 } else { 0.0 },
                if white {
                    0.0
                } else {
                    g.lighting.toon_bands as f32
                },
                0.0,
                0.0,
            ],
        };
        let bounds_view = bounds.map(|b| Sphere {
            center: view.transform_point3(b.center),
            radius: b.radius,
        });
        FrameSetup {
            view,
            uniform,
            near,
            far,
            bounds_view,
        }
    }

    /// Render the pick IDs of pixel `p` into the 1x1 pick target, using the
    /// frame's projection zoomed so that this pixel fills the viewport.
    fn encode_pick(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        frame: FrameUniform,
        size: [u32; 2],
        p: [u32; 2],
    ) {
        if self.pick_pipelines.is_none() {
            self.pick_pipelines = Some((
                ScenePipelines::new(&self.device, &self.layouts, 1, PassMode::Pick),
                PickTarget::new(&self.device, [1, 1]),
            ));
        }
        let (w, h) = (size[0] as f32, size[1] as f32);
        // Pixel center in normalized device coordinates (y up).
        let cx = (p[0] as f32 + 0.5) / w * 2.0 - 1.0;
        let cy = 1.0 - (p[1] as f32 + 0.5) / h * 2.0;
        let zoom = Mat4::from_cols_array_2d(&[
            [w, 0.0, 0.0, 0.0],
            [0.0, h, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [-cx * w, -cy * h, 0.0, 1.0],
        ]);
        let mut u = frame;
        u.proj = (zoom * Mat4::from_cols_array_2d(&frame.proj)).to_cols_array_2d();
        u.viewport = [1.0, 1.0, 1.0, 1.0];
        self.queue
            .write_buffer(&self.pick_frame_buffer, 0, bytemuck::bytes_of(&u));

        let (pipes, target) = self.pick_pipelines.as_ref().expect("pick pipelines");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("pick"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.id_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &target.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.pick_frame_bind_group, &[]);
        let drawn = self.drawn(scene, false);
        draw_models(&mut pass, pipes, &drawn, None);
    }

    /// Label instances for the shown models; rasterizes new texts into the
    /// atlas and uploads them.
    fn prepare_labels(&mut self, scene: &Scene, scale: f32) -> Vec<ModelLabels> {
        let bg = scene.graphics.background;
        let luminance =
            (0.299 * bg[0] as f32 + 0.587 * bg[1] as f32 + 0.114 * bg[2] as f32) / 255.0;
        let auto = if luminance < 0.5 {
            [255, 255, 255, 255]
        } else {
            [0, 0, 0, 255]
        };
        let mut out = Vec::new();
        for m in scene.models().iter().filter(|m| m.shown) {
            let st = &m.structure;
            if st.display.labels.is_empty() {
                continue;
            }
            let mut instances = Vec::with_capacity(st.display.labels.len());
            for l in st
                .display
                .labels
                .iter()
                .filter(|l| st.label_visible(l.target))
            {
                let px = (l.size * scale).round() as u32;
                let Some(r) = self.labels.atlas.get(&l.text, px) else {
                    continue;
                };
                let color = l.color.unwrap_or(auto);
                let light =
                    0.299 * color[0] as f32 + 0.587 * color[1] as f32 + 0.114 * color[2] as f32
                        > 140.0;
                let halo = if light {
                    [0, 0, 0, 170]
                } else {
                    [255, 255, 255, 190]
                };
                let a = ATLAS_SIZE as f32;
                // Lower-left of the text a little right of and above the anchor.
                let gap = 4.0 * scale;
                instances.push(LabelInstance {
                    anchor: st.label_anchor(l.target).to_array(),
                    offset: [gap, gap],
                    size: [r.w as f32, r.h as f32],
                    uv: [
                        r.x as f32 / a,
                        r.y as f32 / a,
                        (r.x + r.w) as f32 / a,
                        (r.y + r.h) as f32 / a,
                    ],
                    color,
                    halo,
                });
            }
            out.push(ModelLabels {
                id: m.id,
                instances,
            });
        }
        // Distance labels at the middle of each line (scene coordinates).
        let mut instances = Vec::new();
        for g in scene.pseudobonds.iter().filter(|g| g.show_distance) {
            for &(a, b) in &g.bonds {
                let (Some(ma), Some(mb)) = (scene.get(a.0), scene.get(b.0)) else {
                    continue;
                };
                if !ma.shown || !mb.shown {
                    continue;
                }
                let (p, q) = (ma.scene_coord(a.1 as usize), mb.scene_coord(b.1 as usize));
                let text = format!("{:.3}Å", p.distance(q));
                let px = (18.0 * scale).round() as u32;
                let Some(r) = self.labels.atlas.get(&text, px) else {
                    continue;
                };
                let at = ATLAS_SIZE as f32;
                let halo = if auto[0] > 128 {
                    [0, 0, 0, 170]
                } else {
                    [255, 255, 255, 190]
                };
                instances.push(LabelInstance {
                    anchor: p.lerp(q, 0.5).to_array(),
                    offset: [4.0 * scale, 4.0 * scale],
                    size: [r.w as f32, r.h as f32],
                    uv: [
                        r.x as f32 / at,
                        r.y as f32 / at,
                        (r.x + r.w) as f32 / at,
                        (r.y + r.h) as f32 / at,
                    ],
                    color: auto,
                    halo,
                });
            }
        }
        if !instances.is_empty() {
            out.push(ModelLabels {
                id: OVERLAY,
                instances,
            });
        }
        // A reset atlas re-rasterized everything still in use into `pending`.
        self.labels.atlas.cleared = false;
        for (r, pixels) in self.labels.atlas.take_pending() {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.labels.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: r.x,
                        y: r.y,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(r.w),
                    rows_per_image: Some(r.h),
                },
                wgpu::Extent3d {
                    width: r.w,
                    height: r.h,
                    depth_or_array_layers: 1,
                },
            );
        }
        out
    }

    /// Labels on top of the finished image.
    fn draw_labels(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
        labels: &[ModelLabels],
    ) {
        let all: Vec<LabelInstance> = labels
            .iter()
            .flat_map(|l| l.instances.iter().copied())
            .collect();
        if all.is_empty() {
            return;
        }
        let buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("labels"),
                contents: bytemuck::cast_slice(&all),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("labels"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.out_color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.labels.pipeline.pipeline);
        pass.set_bind_group(0, &self.frame_bind_group, &[]);
        pass.set_bind_group(2, &self.labels.bind_group, &[]);
        pass.set_vertex_buffer(0, buffer.slice(..));
        let mut first = 0u32;
        for l in labels {
            let n = l.instances.len() as u32;
            if let Some(gm) = self.models.get(&l.id) {
                pass.set_bind_group(1, &gm.bind_group, &[]);
                pass.draw(0..4, first..first + n);
            }
            first += n;
        }
    }

    /// Orthographic view of the shown models from the key light, as a
    /// view-space → shadow-clip matrix.
    fn light_matrix(&self, setup: &FrameSetup) -> Option<Mat4> {
        let b = setup.bounds_view?;
        let d = Vec3::from_slice(&setup.uniform.key_dir[..3]).normalize();
        let r = b.radius.max(1.0);
        let eye = b.center - d * (2.0 * r);
        let up = if d.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        let look = glam_camera::view::look_to_mat4(eye, d, up);
        let proj = glam_camera::proj::directx::orthographic(-r, r, -r, r, 0.0, 4.0 * r);
        Some(proj * look)
    }

    /// Depth of the shown models seen from the key light.
    fn encode_shadow(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        setup: &FrameSetup,
        light: Mat4,
        drawn: &[&GpuModel],
    ) {
        let Some(pipes) = self.shadow.pipelines.as_ref() else {
            return;
        };
        let mut u = setup.uniform;
        u.proj = light.to_cols_array_2d();
        u.viewport = [SHADOW_SIZE as f32, SHADOW_SIZE as f32, 0.0, 0.0];
        u.shadow = [0.0; 4];
        u.ray = Vec3::from_slice(&setup.uniform.key_dir[..3])
            .normalize()
            .extend(1.0)
            .to_array();
        self.queue
            .write_buffer(&self.shadow_frame_buffer, 0, bytemuck::bytes_of(&u));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow.map_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.shadow_frame_bind_group, &[]);
        draw_models(&mut pass, pipes, drawn, None);
    }

    /// Per-model uniforms for this frame, and the pick slot of each drawn
    /// model (pick IDs store a 16-bit slot, mapped back through `slots`).
    fn write_model_uniforms(&mut self, scene: &Scene, view: Mat4) {
        self.slots.clear();
        for m in scene.models().iter().filter(|m| m.shown) {
            let Some(gm) = self.models.get(&m.id) else {
                continue;
            };
            self.slots.push(m.id);
            let slot = (self.slots.len() as u32).min(u16::MAX as u32);
            let model_view = view * Mat4::from(m.position);
            let u = ModelUniform {
                model_view: model_view.to_cols_array_2d(),
                normal_mat: model_view.inverse().transpose().to_cols_array_2d(),
                // y: surface opacity (molecular surface transparency).
                id: [
                    slot,
                    m.surface
                        .as_ref()
                        .map_or(1.0f32, |s| 1.0 - s.transparency)
                        .to_bits(),
                    0,
                    0,
                ],
            };
            self.queue
                .write_buffer(&gm.uniform, 0, bytemuck::bytes_of(&u));
        }
        // Pseudobonds are in scene coordinates.
        if !scene.pseudobonds.is_empty() {
            if let Some(gm) = self.models.get(&OVERLAY) {
                self.slots.push(OVERLAY);
                let slot = (self.slots.len() as u32).min(u16::MAX as u32);
                let u = ModelUniform {
                    model_view: view.to_cols_array_2d(),
                    normal_mat: view.inverse().transpose().to_cols_array_2d(),
                    id: [slot, 1.0f32.to_bits(), 0, 0],
                };
                self.queue
                    .write_buffer(&gm.uniform, 0, bytemuck::bytes_of(&u));
            }
        }
    }

    /// Scene pass and post pass into `target`. Returns the frame uniform.
    fn encode(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
        scene: &Scene,
        scale: f32,
        opts: PassOptions,
    ) -> FrameUniform {
        self.sync(scene, target.size);
        if scene.graphics.lighting.shadows && self.shadow.pipelines.is_none() {
            self.shadow.pipelines = Some(ScenePipelines::new(
                &self.device,
                &self.layouts,
                1,
                PassMode::Shadow,
            ));
        }
        let labels = if opts.white || !opts.labels {
            Vec::new()
        } else {
            self.prepare_labels(scene, scale)
        };
        let start = Instant::now();
        let mut setup = self.setup_frame(scene, target.size, opts.white);
        let shadow_mat = if scene.graphics.lighting.shadows {
            self.light_matrix(&setup)
        } else {
            None
        };
        if let Some(m) = shadow_mat {
            setup.uniform.shadow_mat = m.to_cols_array_2d();
            // Bias in shadow-map depth units (the map spans 4 radii).
            setup.uniform.shadow = [1.0, 0.0015, 1.0 / SHADOW_SIZE as f32, 0.0];
        }
        self.queue
            .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&setup.uniform));
        let g = &scene.graphics;
        let post = PostUniform {
            extra: [
                if opts.white {
                    0.0
                } else {
                    g.lighting.toon_bands as f32
                },
                0.0,
                0.0,
                0.0,
            ],
            params: [
                setup.near,
                setup.far,
                g.silhouette_width * scale,
                g.silhouette_depth_jump * (setup.far - setup.near),
            ],
            sil_color: rgba_f32(g.silhouette_color),
            sel_color: SELECTION_COLOR,
            flags: [
                if g.silhouettes && opts.outlines {
                    1.0
                } else {
                    0.0
                },
                (2.0 * scale).round(),
                if scene.selection.is_empty() || !opts.outlines {
                    0.0
                } else {
                    1.0
                },
                if g.lighting.ambient_occlusion {
                    AO_STRENGTH
                } else {
                    0.0
                },
            ],
        };
        self.queue
            .write_buffer(&target.post_buffer, 0, bytemuck::bytes_of(&post));

        self.write_model_uniforms(scene, setup.view);
        let drawn = self.drawn(scene, true);

        if let Some(m) = shadow_mat {
            self.encode_shadow(encoder, &setup, m, &drawn);
        }
        let mut stats = FrameStats {
            models: drawn.len(),
            rebuild_ms: self.stats.rebuild_ms,
            ..Default::default()
        };
        let pipelines = &self.pipelines[&target.samples];
        let bg = g.background;
        {
            let (color_view, resolve) = match &target.color_ms {
                Some(ms) => (ms, Some(&target.color)),
                None => (&target.color, None),
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: color_view,
                        depth_slice: None,
                        resolve_target: resolve,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: bg[0] as f64 / 255.0,
                                g: bg[1] as f64 / 255.0,
                                b: bg[2] as f64 / 255.0,
                                a: 1.0,
                            }),
                            // Only the resolved color is read afterwards.
                            store: if resolve.is_some() {
                                wgpu::StoreOp::Discard
                            } else {
                                wgpu::StoreOp::Store
                            },
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &target.selection,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            draw_models(&mut pass, &pipelines.scene, &drawn, Some(&mut stats));
        }
        if g.lighting.ambient_occlusion && !drawn.is_empty() {
            let u = SsaoUniform {
                proj: setup.uniform.proj,
                size: [
                    target.size[0] as f32,
                    target.size[1] as f32,
                    target.size[0].div_ceil(2) as f32,
                    target.size[1].div_ceil(2) as f32,
                ],
                params: [setup.near, setup.far, AO_RADIUS, AO_BIAS],
            };
            self.queue
                .write_buffer(&target.ssao_buffer, 0, bytemuck::bytes_of(&u));
            for (label, view, pipeline, group) in [
                (
                    "ssao depth",
                    &target.half_depth,
                    &pipelines.ssao_depth,
                    &target.ssao_depth_bind_group,
                ),
                ("ssao", &target.ao, &pipelines.ssao, &target.ssao_bind_group),
            ] {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(label),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, group, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.out_color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipelines.post);
            pass.set_bind_group(0, &target.post_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.draw_labels(encoder, target, &labels);
        stats.encode_ms = start.elapsed().as_secs_f32() * 1000.0;
        self.stats = stats;
        setup.uniform
    }
}

/// Ribbons first (plain depth lets them reject hidden fragments early),
/// then atoms, then bonds.
fn draw_models(
    pass: &mut wgpu::RenderPass<'_>,
    pipes: &ScenePipelines,
    drawn: &[&GpuModel],
    mut stats: Option<&mut FrameStats>,
) {
    let surfaces = |draw: SurfaceDraw| {
        drawn
            .iter()
            .filter(move |gm| gm.surface_draw == draw)
            .filter_map(|gm| Some((gm, gm.surface.as_ref()?)))
    };
    pass.set_pipeline(&pipes.surface);
    for (gm, s) in surfaces(SurfaceDraw::Opaque) {
        if let Some((ib, n)) = &s.triangles {
            pass.set_bind_group(1, &gm.bind_group, &[]);
            pass.set_vertex_buffer(0, s.vertices.slice(..));
            pass.set_vertex_buffer(1, s.colors.slice(..));
            pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..*n, 0, 0..1);
            if let Some(st) = stats.as_deref_mut() {
                st.triangles += *n as usize / 3;
            }
        }
    }
    pass.set_pipeline(&pipes.ribbon);
    for gm in drawn {
        if let Some((vb, ib, n)) = &gm.ribbon {
            pass.set_bind_group(1, &gm.bind_group, &[]);
            pass.set_vertex_buffer(0, vb.slice(..));
            pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..*n, 0, 0..1);
            if let Some(s) = stats.as_deref_mut() {
                s.triangles += *n as usize / 3;
            }
        }
    }
    pass.set_pipeline(&pipes.sphere);
    for gm in drawn {
        if let Some((buf, n)) = &gm.spheres {
            pass.set_bind_group(1, &gm.bind_group, &[]);
            pass.set_vertex_buffer(0, buf.slice(..));
            pass.draw(0..4, 0..*n);
            if let Some(s) = stats.as_deref_mut() {
                s.atoms += *n as usize;
            }
        }
    }
    pass.set_pipeline(&pipes.cylinder);
    for gm in drawn {
        if let Some((buf, n)) = &gm.cylinders {
            pass.set_bind_group(1, &gm.bind_group, &[]);
            pass.set_vertex_buffer(0, buf.slice(..));
            pass.draw(0..36, 0..*n);
            if let Some(s) = stats.as_deref_mut() {
                s.bonds += *n as usize;
            }
        }
    }
    // Transparent surfaces last, over everything opaque (scene pass only;
    // picks and shadows go through them).
    if let Some(tp) = &pipes.transparent {
        // Mesh lines after all opaque geometry (they write no depth).
        pass.set_pipeline(&pipes.mesh);
        for (gm, s) in surfaces(SurfaceDraw::Mesh) {
            if let Some((ib, n)) = &s.lines {
                pass.set_bind_group(1, &gm.bind_group, &[]);
                pass.set_vertex_buffer(0, s.vertices.slice(..));
                pass.set_vertex_buffer(1, s.colors.slice(..));
                pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..*n, 0, 0..1);
            }
        }
        pass.set_pipeline(tp);
        for (gm, s) in surfaces(SurfaceDraw::Transparent) {
            if let Some((ib, n)) = &s.triangles {
                pass.set_bind_group(1, &gm.bind_group, &[]);
                pass.set_vertex_buffer(0, s.vertices.slice(..));
                pass.set_vertex_buffer(1, s.colors.slice(..));
                pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..*n, 0, 0..1);
                if let Some(st) = stats.as_deref_mut() {
                    st.triangles += *n as usize / 3;
                }
            }
        }
    }
}

/// Identity of a map surface: grid, level and step.
fn surface_key(v: &flexview_core::volume::Volume) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (Arc::as_ptr(&v.grid) as usize).hash(&mut h);
    v.display.level.to_bits().hash(&mut h);
    v.display.step.hash(&mut h);
    (v.display.style == flexview_core::volume::VolumeStyle::Surface).hash(&mut h);
    h.finish() | 1
}

fn surface_draw(m: &Model) -> SurfaceDraw {
    use flexview_core::volume::VolumeStyle;
    if let Some(s) = &m.surface {
        return match (s.shown, s.transparency > 0.0) {
            (false, _) => SurfaceDraw::Hidden,
            (true, true) => SurfaceDraw::Transparent,
            (true, false) => SurfaceDraw::Opaque,
        };
    }
    match &m.volume {
        Some(v) if v.display.surface_shown => match v.display.style {
            VolumeStyle::Mesh => SurfaceDraw::Mesh,
            VolumeStyle::Surface if v.display.color[3] < 255 => SurfaceDraw::Transparent,
            VolumeStyle::Surface => SurfaceDraw::Opaque,
        },
        _ => SurfaceDraw::Hidden,
    }
}

fn build_model(m: &Model, selected: Option<&[bool]>, prev: Option<(u64, Lod)>, lod: Lod) -> Built {
    let st = &m.structure;
    let (spheres, cylinders) = build_atoms(st, selected);
    let key = ribbon_fingerprint(st);
    let ribbon = match prev {
        Some((k, _)) if k == key => None,
        _ => Some((key, lod, ribbon::build(st, lod))),
    };
    // A map's surface color (with its alpha) is its one "residue" color.
    let colors = match &m.volume {
        Some(v) => vec![[
            u32::from_le_bytes(v.display.color),
            if selected.is_some() {
                crate::instances::FLAG_SELECTED
            } else {
                0
            },
        ]],
        None => residue_colors(st, selected),
    };
    Built {
        id: m.id,
        revision: m.revision,
        spheres,
        cylinders,
        colors,
        ribbon,
        local_bounds: match &m.volume {
            Some(v) => Some(v.grid.bounds()),
            None => st.bounds(&Affine3A::IDENTITY, None),
        },
        surface_draw: surface_draw(m),
    }
}

fn decode_pick(raw: [u16; 4], slots: &[ModelId]) -> Option<Hit> {
    let [model, flags, lo, hi] = raw;
    if model == 0 {
        return None;
    }
    let kind = match flags >> 1 {
        1 => HitKind::Atom,
        2 => HitKind::Bond,
        // Ribbons and surfaces (a molecular surface patch's residue).
        3 | 4 => HitKind::Residue,
        _ => return None,
    };
    Some(Hit {
        model: *slots.get(model as usize - 1)?,
        kind,
        index: lo as u32 | (hi as u32) << 16,
    })
}

fn rgba_f32(c: Rgba) -> [f32; 4] {
    c.map(|v| v as f32 / 255.0)
}

/// Box-filter an RGBA8 image by an integer factor (sRGB values averaged
/// directly, like ChimeraX's supersampling).
fn downsample(src: &[u8], w: u32, h: u32, f: u32) -> Vec<u8> {
    if f == 1 {
        return src.to_vec();
    }
    let (ow, oh) = (w / f, h / f);
    let mut out = vec![0u8; (ow * oh * 4) as usize];
    out.par_chunks_mut((ow * 4) as usize)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..ow as usize {
                let mut acc = [0u32; 4];
                for dy in 0..f as usize {
                    let sy = y * f as usize + dy;
                    for dx in 0..f as usize {
                        let sx = x * f as usize + dx;
                        let i = (sy * w as usize + sx) * 4;
                        for c in 0..4 {
                            acc[c] += src[i + c] as u32;
                        }
                    }
                }
                let n = f * f;
                for c in 0..4 {
                    row[x * 4 + c] = ((acc[c] + n / 2) / n) as u8;
                }
            }
        });
    out
}

pub fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), GfxError> {
    let file = std::fs::File::create(path)?;
    encode_png(std::io::BufWriter::new(file), width, height, rgba)
}

pub(crate) fn encode_png<W: std::io::Write>(
    out: W,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), GfxError> {
    let mut enc = png::Encoder::new(out, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = enc
        .write_header()
        .map_err(|e| GfxError::Png(e.to_string()))?;
    writer
        .write_image_data(rgba)
        .map_err(|e| GfxError::Png(e.to_string()))?;
    writer.finish().map_err(|e| GfxError::Png(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_decoding() {
        let slots = [ModelId::new(1), ModelId::sub(2, 1), ModelId::sub(2, 7)];
        assert_eq!(decode_pick([0, 0, 0, 0], &slots), None);
        assert_eq!(decode_pick([9, 2, 0, 0], &slots), None); // stale slot
        let h = decode_pick([3, 1 | (3 << 1), 5, 1], &slots).unwrap();
        assert_eq!(h.model, ModelId::sub(2, 7));
        assert_eq!(h.kind, HitKind::Residue);
        assert_eq!(h.index, 5 + 65536);
    }

    #[test]
    fn downsample_averages() {
        let src: Vec<u8> = [0u8, 0, 0, 255, 255, 255, 255, 255].repeat(2);
        let out = downsample(&src, 2, 2, 2);
        assert_eq!(out, vec![128, 128, 128, 255]);
    }
}
