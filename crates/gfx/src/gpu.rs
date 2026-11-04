//! Pipelines, bind group layouts and render targets.

use std::borrow::Cow;

use crate::instances::{CylinderInstance, SphereInstance};
use crate::ribbon::RibbonVertex;

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Pick IDs (model, flags, item low/high), rendered on demand for one pixel.
pub const ID_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Uint;
/// Selection mask for the outline (1 byte per sample keeps MSAA cheap).
pub const SEL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// The texture shown on screen / saved: sRGB so egui samples it correctly.
pub const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

const COMMON: &str = include_str!("shaders/common.wgsl");
const SPHERE: &str = include_str!("shaders/sphere.wgsl");
const CYLINDER: &str = include_str!("shaders/cylinder.wgsl");
const RIBBON: &str = include_str!("shaders/ribbon.wgsl");
const POST: &str = include_str!("shaders/post.wgsl");
const SSAO: &str = include_str!("shaders/ssao.wgsl");
const LABEL: &str = include_str!("shaders/label.wgsl");
/// Ambient occlusion target: unoccluded fraction, view depth (half size).
pub const AO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
/// Half-resolution view depth read by the occlusion pass.
pub const HALF_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

pub fn scene_shader_source(body: &str) -> String {
    format!("{COMMON}\n{body}")
}

pub fn post_shader_source(samples: u32) -> String {
    let (sel, depth) = if samples > 1 {
        (
            "texture_multisampled_2d<f32>",
            "texture_depth_multisampled_2d",
        )
    } else {
        ("texture_2d<f32>", "texture_depth_2d")
    };
    POST.replace("SEL_TEX", sel)
        .replace("DEPTH_TEX", depth)
        .replace("SAMPLES", &samples.to_string())
}

pub fn ssao_shader_source(samples: u32) -> String {
    let depth = if samples > 1 {
        "texture_depth_multisampled_2d"
    } else {
        "texture_depth_2d"
    };
    SSAO.replace("DEPTH_TEX", depth)
}

/// All shader sources as compiled (for validation tests).
#[cfg(test)]
pub fn all_shader_sources() -> Vec<(&'static str, String)> {
    vec![
        ("sphere", scene_shader_source(SPHERE)),
        ("cylinder", scene_shader_source(CYLINDER)),
        ("ribbon", scene_shader_source(RIBBON)),
        ("post msaa", post_shader_source(4)),
        ("post single", post_shader_source(1)),
        ("label", scene_shader_source(LABEL)),
        ("ssao msaa", ssao_shader_source(4)),
        ("ssao single", ssao_shader_source(1)),
    ]
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct FrameUniform {
    pub proj: [[f32; 4]; 4],
    pub viewport: [f32; 4],
    pub key_dir: [f32; 4],
    pub fill_dir: [f32; 4],
    pub light: [f32; 4],
    pub shade: [f32; 4],
    pub fog_color: [f32; 4],
    pub shadow_mat: [[f32; 4]; 4],
    pub shadow: [f32; 4],
    pub ray: [f32; 4],
    /// x: lighting only (white surfaces).
    pub mode: [f32; 4],
}

/// Shadow map resolution (square).
pub const SHADOW_SIZE: u32 = 2048;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ModelUniform {
    pub model_view: [[f32; 4]; 4],
    pub normal_mat: [[f32; 4]; 4],
    pub id: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct PostUniform {
    pub params: [f32; 4],
    pub sil_color: [f32; 4],
    pub sel_color: [f32; 4],
    pub flags: [f32; 4],
    /// x: toon bands (ambient occlusion in steps too).
    pub extra: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SsaoUniform {
    pub proj: [[f32; 4]; 4],
    pub size: [f32; 4],
    pub params: [f32; 4],
}

pub struct Layouts {
    pub frame: wgpu::BindGroupLayout,
    pub model: wgpu::BindGroupLayout,
}

impl Layouts {
    pub fn new(device: &wgpu::Device) -> Layouts {
        let vf = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
        let uniform = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: vf,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let frame = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &[
                uniform(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let model = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("model"),
            entries: &[
                uniform(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: vf,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        Layouts { frame, model }
    }
}

/// Labels: drawn onto the finished (single-sample, sRGB) image with alpha
/// blending and no depth test.
pub struct LabelPipeline {
    pub pipeline: wgpu::RenderPipeline,
    pub atlas_layout: wgpu::BindGroupLayout,
}

impl LabelPipeline {
    pub fn new(device: &wgpu::Device, layouts: &Layouts) -> LabelPipeline {
        let fs = wgpu::ShaderStages::FRAGMENT;
        let atlas_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("label atlas"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: fs,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: fs,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("label"),
            bind_group_layouts: &[
                Some(&layouts.frame),
                Some(&layouts.model),
                Some(&atlas_layout),
            ],
            immediate_size: 0,
        });
        let m = module(device, "label", scene_shader_source(LABEL));
        let attrs = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x2, 2 => Float32x2, 3 => Float32x4,
            4 => Unorm8x4, 5 => Unorm8x4
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("label"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &m,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<crate::labels::LabelInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attrs,
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &m,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: OUTPUT_FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        LabelPipeline {
            pipeline,
            atlas_layout,
        }
    }
}

/// What a set of scene pipelines draws.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PassMode {
    /// Color + selection mask (the image).
    Scene,
    /// Pick IDs for one pixel.
    Pick,
    /// Depth only, from the key light (shadow map).
    Shadow,
}

/// Sphere, cylinder, ribbon and surface pipelines for one kind of pass.
pub struct ScenePipelines {
    pub sphere: wgpu::RenderPipeline,
    pub cylinder: wgpu::RenderPipeline,
    pub ribbon: wgpu::RenderPipeline,
    /// Map and molecular surfaces: the ribbon shader, two-sided.
    pub surface: wgpu::RenderPipeline,
    /// Mesh-style maps: the surface's quad edges as lines.
    pub mesh: wgpu::RenderPipeline,
    /// Transparent surfaces (scene pass only): blended, no depth write.
    pub transparent: Option<wgpu::RenderPipeline>,
}

/// Pipelines for one MSAA sample count.
pub struct Pipelines {
    pub samples: u32,
    pub scene: ScenePipelines,
    pub post: wgpu::RenderPipeline,
    pub post_layout: wgpu::BindGroupLayout,
    pub ssao_depth: wgpu::RenderPipeline,
    pub ssao_depth_layout: wgpu::BindGroupLayout,
    pub ssao: wgpu::RenderPipeline,
    pub ssao_layout: wgpu::BindGroupLayout,
}

fn module(device: &wgpu::Device, label: &str, src: String) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(Cow::Owned(src)),
    })
}

impl ScenePipelines {
    /// `pick`: single-sample pipelines writing pick IDs (`fs_pick`) instead
    /// of color and selection.
    pub fn new(device: &wgpu::Device, layouts: &Layouts, samples: u32, mode: PassMode) -> Self {
        let pick = mode == PassMode::Pick;
        let shadow = mode == PassMode::Shadow;
        let scene_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene"),
            bind_group_layouts: &[Some(&layouts.frame), Some(&layouts.model)],
            immediate_size: 0,
        });
        let target = |format| {
            Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })
        };
        let targets: Vec<Option<wgpu::ColorTargetState>> = match mode {
            PassMode::Pick => vec![target(ID_FORMAT)],
            PassMode::Shadow => Vec::new(),
            PassMode::Scene => vec![target(COLOR_FORMAT), target(SEL_FORMAT)],
        };
        let fs_entry = match mode {
            PassMode::Pick => "fs_pick",
            PassMode::Shadow => "fs_shadow",
            PassMode::Scene => "fs_main",
        };
        let depth = Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: wgpu::StencilState::default(),
            // Shadow maps need a slope bias against self-shadowing acne.
            bias: if shadow {
                wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 2.0,
                    clamp: 0.0,
                }
            } else {
                wgpu::DepthBiasState::default()
            },
        });
        let multisample = wgpu::MultisampleState {
            count: samples,
            mask: !0,
            alpha_to_coverage_enabled: samples > 1 && !pick && !shadow,
        };
        let scene_pipeline = |label: &str,
                              src: &str,
                              buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
                              topology: wgpu::PrimitiveTopology,
                              cull: Option<wgpu::Face>| {
            let m = module(device, label, scene_shader_source(src));
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&scene_layout),
                vertex: wgpu::VertexState {
                    module: &m,
                    // Surfaces read a second buffer of per-vertex colors.
                    entry_point: Some(if matches!(label, "surface" | "mesh") {
                        "vs_surface"
                    } else {
                        "vs_main"
                    }),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    cull_mode: cull,
                    ..Default::default()
                },
                depth_stencil: depth.clone().map(|mut d| {
                    // Mesh lines are drawn last without depth writes, so they
                    // do not darken what is behind them through ambient
                    // occlusion or add silhouette edges.
                    if label == "mesh" {
                        d.depth_write_enabled = Some(false);
                    }
                    // Depth bias (shadow pass) is only valid for triangles.
                    if !matches!(
                        topology,
                        wgpu::PrimitiveTopology::TriangleList
                            | wgpu::PrimitiveTopology::TriangleStrip
                    ) {
                        d.bias = wgpu::DepthBiasState::default();
                    }
                    d
                }),
                multisample,
                // Meshes need no fragment shader for a depth-only pass.
                fragment: (!(shadow && matches!(label, "ribbon" | "surface" | "mesh"))).then(
                    || wgpu::FragmentState {
                        module: &m,
                        // Surfaces pick as their own kind (SVG export).
                        entry_point: Some(if pick && label == "surface" {
                            "fs_pick_surface"
                        } else {
                            fs_entry
                        }),
                        compilation_options: Default::default(),
                        targets: &targets,
                    },
                ),
                multiview_mask: None,
                cache: None,
            })
        };

        let sphere_attrs = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32, 2 => Unorm8x4, 3 => Uint32, 4 => Uint32
        ];
        let sphere = scene_pipeline(
            "sphere",
            SPHERE,
            &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<SphereInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &sphere_attrs,
            })],
            wgpu::PrimitiveTopology::TriangleStrip,
            None,
        );
        let cyl_attrs = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32, 2 => Float32x3, 3 => Uint32,
            4 => Unorm8x4, 5 => Unorm8x4, 6 => Uint32, 7 => Uint32
        ];
        let cylinder = scene_pipeline(
            "cylinder",
            CYLINDER,
            &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<CylinderInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &cyl_attrs,
            })],
            wgpu::PrimitiveTopology::TriangleList,
            Some(wgpu::Face::Back),
        );
        let ribbon_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm8x4, 2 => Uint32];
        let ribbon = scene_pipeline(
            "ribbon",
            RIBBON,
            &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<RibbonVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &ribbon_attrs,
            })],
            wgpu::PrimitiveTopology::TriangleList,
            Some(wgpu::Face::Back),
        );
        let color_attrs = wgpu::vertex_attr_array![3 => Unorm8x4];
        let surface_layout = || {
            [
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<RibbonVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &ribbon_attrs,
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: 4,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &color_attrs,
                }),
            ]
        };
        let surface = scene_pipeline(
            "surface",
            RIBBON,
            &surface_layout(),
            wgpu::PrimitiveTopology::TriangleList,
            None,
        );
        let mesh = scene_pipeline(
            "mesh",
            RIBBON,
            &surface_layout(),
            wgpu::PrimitiveTopology::LineList,
            None,
        );
        let transparent = (mode == PassMode::Scene).then(|| {
            let m = module(device, "transparent", scene_shader_source(RIBBON));
            let blended = [
                Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                }),
                Some(wgpu::ColorTargetState {
                    format: SEL_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::empty(),
                }),
            ];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("transparent"),
                layout: Some(&scene_layout),
                vertex: wgpu::VertexState {
                    module: &m,
                    entry_point: Some("vs_surface"),
                    compilation_options: Default::default(),
                    buffers: &surface_layout(),
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: samples,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &m,
                    entry_point: Some("fs_transparent"),
                    compilation_options: Default::default(),
                    targets: &blended,
                }),
                multiview_mask: None,
                cache: None,
            })
        });
        ScenePipelines {
            sphere,
            cylinder,
            ribbon,
            surface,
            mesh,
            transparent,
        }
    }
}

impl Pipelines {
    pub fn new(device: &wgpu::Device, layouts: &Layouts, samples: u32) -> Pipelines {
        let scene = ScenePipelines::new(device, layouts, samples, PassMode::Scene);
        let ms = samples > 1;
        let fs = wgpu::ShaderStages::FRAGMENT;
        let post_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: fs,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: fs,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: fs,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: ms,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: fs,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: ms,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: fs,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let post_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post"),
            bind_group_layouts: &[Some(&post_layout)],
            immediate_size: 0,
        });
        let pm = module(device, "post", post_shader_source(samples));
        let post = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("post"),
            layout: Some(&post_pl),
            vertex: wgpu::VertexState {
                module: &pm,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &pm,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: OUTPUT_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let uniform_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: fs,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        // Pass 1 reads the scene depth, pass 2 the half-resolution depth.
        let ssao_depth_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssao depth"),
            entries: &[
                uniform_entry,
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: fs,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: ms,
                    },
                    count: None,
                },
            ],
        });
        let ssao_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssao"),
            entries: &[
                uniform_entry,
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: fs,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let sm = module(device, "ssao", ssao_shader_source(samples));
        let fullscreen = |label: &str,
                          layout: &wgpu::BindGroupLayout,
                          entry: &str,
                          format: wgpu::TextureFormat| {
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &sm,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &sm,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let ssao_depth = fullscreen(
            "ssao depth",
            &ssao_depth_layout,
            "fs_depth",
            HALF_DEPTH_FORMAT,
        );
        let ssao = fullscreen("ssao", &ssao_layout, "fs_main", AO_FORMAT);

        Pipelines {
            samples,
            scene,
            post,
            post_layout,
            ssao_depth,
            ssao_depth_layout,
            ssao,
            ssao_layout,
        }
    }
}

/// Size-dependent textures for one view (the window or an offscreen image).
pub struct Target {
    pub size: [u32; 2],
    pub samples: u32,
    /// Multisampled color, resolved into `color` (None when single-sample).
    pub color_ms: Option<wgpu::TextureView>,
    pub color: wgpu::TextureView,
    pub selection: wgpu::TextureView,
    pub depth: wgpu::TextureView,
    pub out_color: wgpu::Texture,
    pub out_color_view: wgpu::TextureView,
    pub post_buffer: wgpu::Buffer,
    pub post_bind_group: wgpu::BindGroup,
    pub ao: wgpu::TextureView,
    pub half_depth: wgpu::TextureView,
    pub ssao_buffer: wgpu::Buffer,
    pub ssao_depth_bind_group: wgpu::BindGroup,
    pub ssao_bind_group: wgpu::BindGroup,
}

fn texture(
    device: &wgpu::Device,
    label: &str,
    size: [u32; 2],
    samples: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

impl Target {
    pub fn new(device: &wgpu::Device, pipelines: &Pipelines, size: [u32; 2]) -> Target {
        use wgpu::TextureUsages as U;
        let samples = pipelines.samples;
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let color_ms = (samples > 1).then(|| {
            view(&texture(
                device,
                "color msaa",
                size,
                samples,
                COLOR_FORMAT,
                U::RENDER_ATTACHMENT,
            ))
        });
        let color = view(&texture(
            device,
            "color",
            size,
            1,
            COLOR_FORMAT,
            U::RENDER_ATTACHMENT | U::TEXTURE_BINDING,
        ));
        let selection = view(&texture(
            device,
            "selection",
            size,
            samples,
            SEL_FORMAT,
            U::RENDER_ATTACHMENT | U::TEXTURE_BINDING,
        ));
        let depth = view(&texture(
            device,
            "depth",
            size,
            samples,
            DEPTH_FORMAT,
            U::RENDER_ATTACHMENT | U::TEXTURE_BINDING,
        ));
        let out_color = texture(
            device,
            "output",
            size,
            1,
            OUTPUT_FORMAT,
            U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC,
        );
        let ao_size = [size[0].div_ceil(2), size[1].div_ceil(2)];
        let ao = view(&texture(
            device,
            "ambient occlusion",
            ao_size,
            1,
            AO_FORMAT,
            U::RENDER_ATTACHMENT | U::TEXTURE_BINDING,
        ));
        let ssao_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ssao"),
            size: size_of::<SsaoUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let half_depth = view(&texture(
            device,
            "half depth",
            ao_size,
            1,
            HALF_DEPTH_FORMAT,
            U::RENDER_ATTACHMENT | U::TEXTURE_BINDING,
        ));
        let ssao_group = |label, layout, binding, view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: ssao_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                ],
            })
        };
        let ssao_depth_bind_group =
            ssao_group("ssao depth", &pipelines.ssao_depth_layout, 1, &depth);
        let ssao_bind_group = ssao_group("ssao", &pipelines.ssao_layout, 2, &half_depth);
        let post_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post"),
            size: size_of::<PostUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let post_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post"),
            layout: &pipelines.post_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: post_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&color),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&selection),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&depth),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&ao),
                },
            ],
        });
        Target {
            size,
            samples,
            color_ms,
            out_color_view: view(&out_color),
            color,
            selection,
            depth,
            out_color,
            post_buffer,
            post_bind_group,
            ao,
            half_depth,
            ssao_buffer,
            ssao_depth_bind_group,
            ssao_bind_group,
        }
    }
}

/// Targets for the pick pass: 1x1 on demand under the pointer, or the
/// full frame for SVG tracing (then the depth is read back too).
pub struct PickTarget {
    pub id: wgpu::Texture,
    pub id_view: wgpu::TextureView,
    pub depth_texture: wgpu::Texture,
    pub depth: wgpu::TextureView,
}

impl PickTarget {
    pub fn new(device: &wgpu::Device, size: [u32; 2]) -> PickTarget {
        use wgpu::TextureUsages as U;
        let id = texture(
            device,
            "pick id",
            size,
            1,
            ID_FORMAT,
            U::RENDER_ATTACHMENT | U::COPY_SRC,
        );
        let depth_texture = texture(
            device,
            "pick depth",
            size,
            1,
            DEPTH_FORMAT,
            U::RENDER_ATTACHMENT | U::COPY_SRC,
        );
        PickTarget {
            id_view: id.create_view(&Default::default()),
            depth: depth_texture.create_view(&Default::default()),
            id,
            depth_texture,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaders_validate() {
        for (name, src) in all_shader_sources() {
            let module = naga::front::wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(&src)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        }
    }

    #[test]
    fn uniform_sizes_are_16_byte_multiples() {
        assert_eq!(size_of::<FrameUniform>() % 16, 0);
        assert_eq!(size_of::<FrameUniform>(), 64 + 6 * 16 + 64 + 3 * 16);
        assert_eq!(size_of::<ModelUniform>() % 16, 0);
        assert_eq!(size_of::<PostUniform>() % 16, 0);
        assert_eq!(size_of::<SphereInstance>(), 28);
        assert_eq!(size_of::<CylinderInstance>(), 48);
        assert_eq!(size_of::<RibbonVertex>(), 20);
    }
}
