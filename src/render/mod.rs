pub mod overlay_ui;

use crate::puppet::controller::{Particle, ParticleKind};
use crate::puppet::mesh_rig::{MeshDrawCall, MeshTextureUpload};
use crate::puppet::{DrawQuad, LoadedTexture};
use crate::render::overlay_ui::{
    CachedPixmap, HUD_RING_R, RectF, ResolvedUiTheme, UiLayoutRects, build_particle_textures,
};
use bytemuck::{Pod, Zeroable};
use std::collections::HashMap;
use std::sync::Arc;
use wgpu::util::DeviceExt;
use winit::window::Window;

const UI_SLOT_HUD: usize = 0;
const UI_SLOT_BUBBLE: usize = 1;
const UI_SLOT_MENU: usize = 2;
const UI_SLOT_PERCH_HINT: usize = 3;
const INITIAL_QUAD_VB_CAP: usize = 128 * 6;
const INITIAL_RING_VB_CAP: usize = 8 * 6;
const INITIAL_MESH_VB_CAP: usize = 8192;
const INITIAL_MESH_IB_CAP: usize = 24576;
const ATLAS_PADDING: u32 = 2;

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct GlobalsUniform {
    viewport: [f32; 2],
    _pad: [f32; 2],
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct QuadVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct RingVertex {
    pos: [f32; 2],
    local_uv: [f32; 2],
    params: [f32; 4],
    color_a: [f32; 4],
    color_b: [f32; 4],
}

struct GpuTexture {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    width: u32,
    height: u32,
    version: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BatchKey {
    CharacterAtlas,
    ParticleAtlas,
    Ui(usize),
    Standalone(usize),
}

struct DrawBatch {
    key: BatchKey,
    start: u32,
    count: u32,
}

#[derive(Debug, Clone)]
struct AtlasPlacement {
    id: String,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

#[derive(Debug)]
struct AtlasPlan {
    atlas_w: u32,
    atlas_h: u32,
    placements: Vec<AtlasPlacement>,
    #[allow(dead_code)]
    overflow: Vec<String>,
}

pub struct FrameOverlayState<'a> {
    pub quads: &'a [DrawQuad],
    pub meshes: &'a [MeshDrawCall],
    pub particles: &'a [Particle],
    pub layout: UiLayoutRects,
    pub show_hud: bool,
    pub hud_alpha: f32,
    pub has_ctx: bool,
    pub ctx_known: bool,
    pub ctx_pct: f32,
    pub cache_hit_pct: f32,
    pub has_quota: bool,
    pub quota_pct: Option<f32>,
    pub pet_opacity: f32,
    pub theme: ResolvedUiTheme,
    pub bubble: Option<(RectF, &'a CachedPixmap, f32)>,
    pub menu: Option<&'a CachedPixmap>,
    pub hud: Option<&'a CachedPixmap>,
    pub perch_hint: Option<(RectF, &'a CachedPixmap, f32)>,
}

pub struct WgpuRenderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    #[allow(dead_code)]
    max_texture_dim: u32,
    quad_pipeline: wgpu::RenderPipeline,
    mesh_pipeline: wgpu::RenderPipeline,
    ring_pipeline: wgpu::RenderPipeline,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    tex_bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,

    character_atlas: Option<GpuTexture>,
    character_uvs: HashMap<String, [f32; 4]>,
    standalone_textures: Vec<GpuTexture>,
    standalone_index: HashMap<String, usize>,
    mesh_textures: HashMap<String, GpuTexture>,

    particle_atlas: GpuTexture,
    particle_uvs: [[f32; 4]; 3],
    ui_textures: [Option<GpuTexture>; 4],

    quad_vb: wgpu::Buffer,
    quad_vb_cap: usize,
    mesh_vb: wgpu::Buffer,
    mesh_vb_cap: usize,
    mesh_ib: wgpu::Buffer,
    mesh_ib_cap: usize,
    ring_vb: wgpu::Buffer,
    ring_vb_cap: usize,
    quad_verts: Vec<QuadVertex>,
    mesh_verts: Vec<QuadVertex>,
    mesh_indices: Vec<u32>,
    mesh_batches: Vec<(String, u32, u32)>,
    ring_verts: Vec<RingVertex>,
    draw_batches: Vec<DrawBatch>,

    logical_size: [f32; 2],
}

impl WgpuRenderer {
    pub fn new(window: Arc<Window>, logical_size: [f32; 2]) -> Result<Self, String> {
        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);

        let mut backend_options = wgpu::BackendOptions::from_env_or_default();
        backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            flags: wgpu::InstanceFlags::default(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            backend_options,
            display: None,
        });

        let surface = instance
            .create_surface(window)
            .map_err(|e| format!("create wgpu surface: {e}"))?;

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("request_adapter failed: {e}"))?;

        let info = adapter.get_info();
        tracing::info!(
            "wgpu adapter: {} ({:?}, {:?})",
            info.name,
            info.device_type,
            info.backend
        );

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("gemini-chan-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                .using_resolution(adapter.limits()),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
            default_queue: wgpu::QueueDescriptor::default(),
        }))
        .map_err(|e| format!("request_device failed: {e}"))?;

        let max_texture_dim = device.limits().max_texture_dimension_2d.clamp(256, 4096);

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| *f == wgpu::TextureFormat::Bgra8Unorm || *f == wgpu::TextureFormat::Rgba8Unorm)
            .unwrap_or(caps.formats[0]);

        let alpha_mode = caps
            .alpha_modes
            .iter()
            .copied()
            .find(|m| *m == wgpu::CompositeAlphaMode::PreMultiplied)
            .or_else(|| {
                caps.alpha_modes
                    .iter()
                    .copied()
                    .find(|m| *m == wgpu::CompositeAlphaMode::PostMultiplied)
            })
            .unwrap_or(caps.alpha_modes[0]);

        tracing::info!("wgpu surface configured: format={format:?}, alpha_mode={alpha_mode:?}");

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 1,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gemini-chan-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders.wgsl").into()),
        });

        let globals = GlobalsUniform {
            viewport: logical_size,
            _pad: [0.0, 0.0],
        };
        let globals_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("globals-ubo"),
            contents: bytemuck::bytes_of(&globals),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let globals_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let globals_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals-bg"),
            layout: &globals_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buffer.as_entire_binding(),
            }],
        });

        let tex_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("tex-bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            multisampled: false,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear-clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let quad_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("quad-layout"),
            bind_group_layouts: &[Some(&globals_bgl), Some(&tex_bind_group_layout)],
            immediate_size: 0,
        });

        let quad_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("quad-pipeline"),
            layout: Some(&quad_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_quad"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<QuadVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2,
                        1 => Float32x2,
                        2 => Float32x4
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_quad"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let mesh_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mesh-pipeline"),
            layout: Some(&quad_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_quad"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<QuadVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2,
                        1 => Float32x2,
                        2 => Float32x4
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_mesh"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let ring_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ring-layout"),
            bind_group_layouts: &[Some(&globals_bgl)],
            immediate_size: 0,
        });

        let ring_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ring-pipeline"),
            layout: Some(&ring_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_ring"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<RingVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2,
                        1 => Float32x2,
                        2 => Float32x4,
                        3 => Float32x4,
                        4 => Float32x4
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_ring"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let particle_specs = build_particle_textures();
        let particle_items: Vec<(String, u32, u32)> = particle_specs
            .iter()
            .map(|(id, pw, ph, _)| ((*id).to_string(), *pw, *ph))
            .collect();
        let particle_plan = pack_shelf_atlas(&particle_items, 256, ATLAS_PADDING);
        let mut particle_buf =
            vec![0u8; (particle_plan.atlas_w * particle_plan.atlas_h * 4) as usize];
        let mut particle_uvs = [[0.0f32; 4]; 3];
        let paw = particle_plan.atlas_w as f32;
        let pah = particle_plan.atlas_h as f32;
        for pl in &particle_plan.placements {
            if let Some(idx) = particle_specs.iter().position(|(id, ..)| *id == pl.id) {
                let (_, pw, ph, premul) = &particle_specs[idx];
                blit_to_premul_atlas(
                    &mut particle_buf,
                    particle_plan.atlas_w,
                    pl.x,
                    pl.y,
                    *pw,
                    *ph,
                    premul,
                    true,
                );
                particle_uvs[idx] = [
                    pl.x as f32 / paw,
                    pl.y as f32 / pah,
                    (pl.x + pl.w) as f32 / paw,
                    (pl.y + pl.h) as f32 / pah,
                ];
            }
        }
        let particle_atlas = create_gpu_texture(
            &device,
            &queue,
            &tex_bind_group_layout,
            &sampler,
            "particle-atlas",
            particle_plan.atlas_w,
            particle_plan.atlas_h,
            &particle_buf,
            1,
        );

        let quad_vb = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("persistent-quad-vb"),
            size: (INITIAL_QUAD_VB_CAP * std::mem::size_of::<QuadVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mesh_vb = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("persistent-mesh-vb"),
            size: (INITIAL_MESH_VB_CAP * std::mem::size_of::<QuadVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mesh_ib = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("persistent-mesh-ib"),
            size: (INITIAL_MESH_IB_CAP * std::mem::size_of::<u32>()) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ring_vb = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("persistent-ring-vb"),
            size: (INITIAL_RING_VB_CAP * std::mem::size_of::<RingVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Ok(Self {
            surface,
            device,
            queue,
            config,
            max_texture_dim,
            quad_pipeline,
            mesh_pipeline,
            ring_pipeline,
            globals_buffer,
            globals_bind_group,
            tex_bind_group_layout,
            sampler,
            character_atlas: None,
            character_uvs: HashMap::new(),
            standalone_textures: Vec::new(),
            standalone_index: HashMap::new(),
            mesh_textures: HashMap::new(),
            particle_atlas,
            particle_uvs,
            ui_textures: [None, None, None, None],
            quad_vb,
            quad_vb_cap: INITIAL_QUAD_VB_CAP,
            mesh_vb,
            mesh_vb_cap: INITIAL_MESH_VB_CAP,
            mesh_ib,
            mesh_ib_cap: INITIAL_MESH_IB_CAP,
            ring_vb,
            ring_vb_cap: INITIAL_RING_VB_CAP,
            quad_verts: Vec::with_capacity(INITIAL_QUAD_VB_CAP),
            mesh_verts: Vec::with_capacity(INITIAL_MESH_VB_CAP),
            mesh_indices: Vec::with_capacity(INITIAL_MESH_IB_CAP),
            mesh_batches: Vec::with_capacity(8),
            ring_verts: Vec::with_capacity(INITIAL_RING_VB_CAP),
            draw_batches: Vec::with_capacity(16),
            logical_size,
        })
    }

    pub fn sync_mesh_textures(
        &mut self,
        uploads: &[MeshTextureUpload],
        evictions: &[String],
    ) {
        for key in evictions {
            self.mesh_textures.remove(key);
        }
        for up in uploads {
            let tex = create_gpu_texture_mipmapped(
                &self.device,
                &self.queue,
                &self.tex_bind_group_layout,
                &self.sampler,
                &up.key,
                up.width,
                up.height,
                &up.rgba_premul,
            );
            self.mesh_textures.insert(up.key.clone(), tex);
        }
    }

    pub fn clear_mesh_textures(&mut self) {
        self.mesh_textures.clear();
    }

    pub fn upload_character_pack_in_place(&mut self, textures: &mut HashMap<String, LoadedTexture>) {
        self.character_atlas = None;
        self.character_uvs.clear();
        self.standalone_textures.clear();
        self.standalone_index.clear();

        if textures.is_empty() {
            return;
        }

        let mut uploaded = 0usize;
        for (id, tex) in textures.iter_mut() {
            if tex.rgba.is_empty() || tex.width == 0 || tex.height == 0 {
                continue;
            }
            let mut rgba = std::mem::take(&mut tex.rgba);
            for px in rgba.chunks_exact_mut(4) {
                let p = premultiply_pixel([px[0], px[1], px[2], px[3]], false);
                px.copy_from_slice(&p);
            }
            let idx = self.standalone_textures.len();
            self.standalone_textures.push(create_gpu_texture_mipmapped_owned(
                &self.device,
                &self.queue,
                &self.tex_bind_group_layout,
                &self.sampler,
                id,
                tex.width,
                tex.height,
                rgba,
            ));
            self.standalone_index.insert(id.clone(), idx);
            uploaded += 1;
        }

        tracing::info!(
            "Uploaded {} character sprites as mipmapped textures",
            uploaded
        );
    }

    pub fn upload_extra_character_textures(&mut self, textures: &mut HashMap<String, LoadedTexture>) {
        let mut uploaded = 0usize;
        for (id, tex) in textures.iter_mut() {
            if self.standalone_index.contains_key(id)
                || tex.rgba.is_empty()
                || tex.width == 0
                || tex.height == 0
            {
                continue;
            }
            let mut rgba = std::mem::take(&mut tex.rgba);
            for px in rgba.chunks_exact_mut(4) {
                let p = premultiply_pixel([px[0], px[1], px[2], px[3]], false);
                px.copy_from_slice(&p);
            }
            let idx = self.standalone_textures.len();
            self.standalone_textures.push(create_gpu_texture_mipmapped_owned(
                &self.device,
                &self.queue,
                &self.tex_bind_group_layout,
                &self.sampler,
                id,
                tex.width,
                tex.height,
                rgba,
            ));
            self.standalone_index.insert(id.clone(), idx);
            uploaded += 1;
        }
        if uploaded > 0 {
            tracing::info!("Uploaded {} additional outfit textures", uploaded);
        }
    }

    fn ensure_ui_pixmap(&mut self, slot: usize, label: &str, pm: &CachedPixmap) {
        if let Some(existing) = &mut self.ui_textures[slot] {
            if existing.version == pm.version {
                return;
            }
            if existing.width == pm.width && existing.height == pm.height {
                self.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &existing.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &pm.rgba_premul,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(4 * pm.width.max(1)),
                        rows_per_image: Some(pm.height.max(1)),
                    },
                    wgpu::Extent3d {
                        width: pm.width.max(1),
                        height: pm.height.max(1),
                        depth_or_array_layers: 1,
                    },
                );
                existing.version = pm.version;
                return;
            }
        }
        self.ui_textures[slot] = Some(create_gpu_texture(
            &self.device,
            &self.queue,
            &self.tex_bind_group_layout,
            &self.sampler,
            label,
            pm.width,
            pm.height,
            &pm.rgba_premul,
            pm.version,
        ));
    }

    pub fn resize(&mut self, width: u32, height: u32, logical_size: [f32; 2]) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.logical_size = logical_size;
        self.surface.configure(&self.device, &self.config);
        let globals = GlobalsUniform {
            viewport: logical_size,
            _pad: [0.0, 0.0],
        };
        self.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));
    }

    pub fn render(&mut self, state: FrameOverlayState<'_>) {
        if let Some((_, pm, _)) = state.bubble {
            self.ensure_ui_pixmap(UI_SLOT_BUBBLE, "__ui_bubble", pm);
        }
        if let Some(pm) = state.menu {
            self.ensure_ui_pixmap(UI_SLOT_MENU, "__ui_menu", pm);
        }
        if let Some(pm) = state.hud {
            self.ensure_ui_pixmap(UI_SLOT_HUD, "__ui_hud", pm);
        }
        if let Some((_, pm, _)) = state.perch_hint {
            self.ensure_ui_pixmap(UI_SLOT_PERCH_HINT, "__ui_perch_hint", pm);
        }

        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex)
            | wgpu::CurrentSurfaceTexture::Suboptimal(tex) => tex,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => return,
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        self.quad_verts.clear();
        self.mesh_verts.clear();
        self.mesh_indices.clear();
        self.mesh_batches.clear();
        self.ring_verts.clear();
        self.draw_batches.clear();

        // 1. HUD background card behind rings + text
        let hud_a = state.hud_alpha.clamp(0.0, 1.0);
        if state.show_hud && hud_a > 0.01 && state.hud.is_some() && self.ui_textures[UI_SLOT_HUD].is_some() {
            let hr = state.layout.hud_rect;
            let start = self.quad_verts.len() as u32;
            push_rotated_quad(
                &mut self.quad_verts,
                [hr.x, hr.y],
                [hr.w, hr.h],
                [0.0, 0.0],
                0.0,
                [0.0, 0.0, 1.0, 1.0],
                [1.0, 1.0, 1.0, hud_a],
            );
            push_batch(&mut self.draw_batches, BatchKey::Ui(UI_SLOT_HUD), start, 6);
        }

        let hud_split_idx = self.draw_batches.len();

        // 1b. Glowing window-top landing guide beneath dragged pet
        if let Some((pr, _, alpha)) = state.perch_hint {
            if alpha > 0.01 && self.ui_textures[UI_SLOT_PERCH_HINT].is_some() {
                let start = self.quad_verts.len() as u32;
                push_rotated_quad(
                    &mut self.quad_verts,
                    [pr.x, pr.y],
                    [pr.w, pr.h],
                    [0.0, 0.0],
                    0.0,
                    [0.0, 0.0, 1.0, 1.0],
                    [1.0, 1.0, 1.0, alpha],
                );
                push_batch(
                    &mut self.draw_batches,
                    BatchKey::Ui(UI_SLOT_PERCH_HINT),
                    start,
                    6,
                );
            }
        }

        let pre_mesh_split_idx = self.draw_batches.len();

        // 1c. Build deformed mesh draw calls (live behind particles, bubble, menu)
        for mc in state.meshes {
            if mc.vertices.is_empty() || mc.indices.is_empty() {
                continue;
            }
            let has_tex = self.mesh_textures.contains_key(&mc.texture_key)
                || self.standalone_index.contains_key(&mc.texture_key);
            if !has_tex {
                continue;
            }
            let base_vert = self.mesh_verts.len() as u32;
            let idx_start = self.mesh_indices.len() as u32;
            let pop = state.pet_opacity.clamp(0.0, 1.0);
            self.mesh_verts.extend(mc.vertices.iter().map(|v| QuadVertex {
                pos: v.pos,
                uv: v.uv,
                color: [v.color[0], v.color[1], v.color[2], v.color[3] * pop],
            }));
            self.mesh_indices
                .extend(mc.indices.iter().map(|&i| base_vert + i));
            self.mesh_batches
                .push((mc.texture_key.clone(), idx_start, mc.indices.len() as u32));
        }

        // 2. Puppet quads (batched via single atlas) & particles
        let pop = state.pet_opacity.clamp(0.0, 1.0);
        for q in state.quads {
            let tint = [q.tint[0], q.tint[1], q.tint[2], q.tint[3] * pop];
            if let Some(&uv_rect) = self.character_uvs.get(&q.texture_id) {
                if self.character_atlas.is_some() {
                    let start = self.quad_verts.len() as u32;
                    push_rotated_quad(
                        &mut self.quad_verts,
                        q.pos,
                        q.size,
                        q.anchor,
                        q.angle_rad,
                        uv_rect,
                        tint,
                    );
                    push_batch(&mut self.draw_batches, BatchKey::CharacterAtlas, start, 6);
                    continue;
                }
            }
            if let Some(&idx) = self.standalone_index.get(&q.texture_id) {
                let start = self.quad_verts.len() as u32;
                push_rotated_quad(
                    &mut self.quad_verts,
                    q.pos,
                    q.size,
                    q.anchor,
                    q.angle_rad,
                    [0.0, 0.0, 1.0, 1.0],
                    tint,
                );
                push_batch(&mut self.draw_batches, BatchKey::Standalone(idx), start, 6);
            }
        }

        for p in state.particles {
            let uv_idx = match p.kind {
                ParticleKind::Heart => 0,
                ParticleKind::Star => 1,
                ParticleKind::Zzz => 2,
            };
            let t = (p.age / p.lifetime).clamp(0.0, 1.0);
            let alpha = (1.0 - t * t).clamp(0.0, 1.0);
            let start = self.quad_verts.len() as u32;
            push_rotated_quad(
                &mut self.quad_verts,
                p.pos,
                [p.size, p.size],
                [0.5, 0.5],
                0.0,
                self.particle_uvs[uv_idx],
                [1.0, 1.0, 1.0, alpha],
            );
            push_batch(&mut self.draw_batches, BatchKey::ParticleAtlas, start, 6);
        }

        // 3. Speech bubble & 2x2 quick palette
        if let Some((br, _, alpha)) = state.bubble {
            if alpha > 0.01 && self.ui_textures[UI_SLOT_BUBBLE].is_some() {
                let start = self.quad_verts.len() as u32;
                push_rotated_quad(
                    &mut self.quad_verts,
                    [br.x, br.y],
                    [br.w, br.h],
                    [0.0, 0.0],
                    0.0,
                    [0.0, 0.0, 1.0, 1.0],
                    [1.0, 1.0, 1.0, alpha],
                );
                push_batch(&mut self.draw_batches, BatchKey::Ui(UI_SLOT_BUBBLE), start, 6);
            }
        }

        if state.menu.is_some() && self.ui_textures[UI_SLOT_MENU].is_some() {
            let mr = state.layout.menu_rect;
            let start = self.quad_verts.len() as u32;
            push_rotated_quad(
                &mut self.quad_verts,
                [mr.x, mr.y],
                [mr.w, mr.h],
                [0.0, 0.0],
                0.0,
                [0.0, 0.0, 1.0, 1.0],
                [1.0, 1.0, 1.0, 1.0],
            );
            push_batch(&mut self.draw_batches, BatchKey::Ui(UI_SLOT_MENU), start, 6);
        }

        // 4. Procedural SDF rings rendered ON TOP of the HUD card
        if state.show_hud && hud_a > 0.01 && (state.has_ctx || state.has_quota) {
            if state.has_ctx && state.ctx_known {
                let mut ctx_color = if state.ctx_pct >= 0.78 {
                    ResolvedUiTheme::f32_rgba(state.theme.ring_crit)
                } else if state.ctx_pct >= 0.50 {
                    ResolvedUiTheme::f32_rgba(state.theme.ring_warn)
                } else {
                    ResolvedUiTheme::f32_rgba(state.theme.ring_ctx)
                };
                ctx_color[3] *= hud_a;
                let mut cache_color = ResolvedUiTheme::f32_rgba(state.theme.ring_cache);
                cache_color[3] *= hud_a;
                push_ring_quad(
                    &mut self.ring_verts,
                    state.layout.ctx_ring_center,
                    HUD_RING_R,
                    [state.ctx_pct, state.cache_hit_pct, 0.84, 0.12],
                    ctx_color,
                    cache_color,
                );
            }
            if state.has_quota {
                if let Some(q) = state.quota_pct {
                    let mut q_col = if q <= 0.20 {
                        ResolvedUiTheme::f32_rgba(state.theme.ring_crit)
                    } else {
                        ResolvedUiTheme::f32_rgba(state.theme.ring_quota)
                    };
                    q_col[3] *= hud_a;
                    push_ring_quad(
                        &mut self.ring_verts,
                        state.layout.quota_ring_center,
                        HUD_RING_R,
                        [q, 0.0, 0.84, 0.12],
                        q_col,
                        [0.0, 0.0, 0.0, 0.0],
                    );
                }
            }
        }

        let quad_bytes = (self.quad_verts.len() * std::mem::size_of::<QuadVertex>()) as u64;
        if !self.quad_verts.is_empty() {
            if self.quad_verts.len() > self.quad_vb_cap {
                self.quad_vb_cap = self.quad_verts.len().next_power_of_two();
                self.quad_vb = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("persistent-quad-vb"),
                    size: (self.quad_vb_cap * std::mem::size_of::<QuadVertex>()) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            self.queue
                .write_buffer(&self.quad_vb, 0, bytemuck::cast_slice(&self.quad_verts));
        }

        let mesh_vbytes = (self.mesh_verts.len() * std::mem::size_of::<QuadVertex>()) as u64;
        let mesh_ibytes = (self.mesh_indices.len() * std::mem::size_of::<u32>()) as u64;
        if !self.mesh_verts.is_empty() && !self.mesh_indices.is_empty() {
            if self.mesh_verts.len() > self.mesh_vb_cap {
                self.mesh_vb_cap = self.mesh_verts.len().next_power_of_two();
                self.mesh_vb = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("persistent-mesh-vb"),
                    size: (self.mesh_vb_cap * std::mem::size_of::<QuadVertex>()) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            if self.mesh_indices.len() > self.mesh_ib_cap {
                self.mesh_ib_cap = self.mesh_indices.len().next_power_of_two();
                self.mesh_ib = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("persistent-mesh-ib"),
                    size: (self.mesh_ib_cap * std::mem::size_of::<u32>()) as u64,
                    usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            self.queue
                .write_buffer(&self.mesh_vb, 0, bytemuck::cast_slice(&self.mesh_verts));
            self.queue
                .write_buffer(&self.mesh_ib, 0, bytemuck::cast_slice(&self.mesh_indices));
        }

        let ring_bytes = (self.ring_verts.len() * std::mem::size_of::<RingVertex>()) as u64;
        if !self.ring_verts.is_empty() {
            if self.ring_verts.len() > self.ring_vb_cap {
                self.ring_vb_cap = self.ring_verts.len().next_power_of_two();
                self.ring_vb = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("persistent-ring-vb"),
                    size: (self.ring_vb_cap * std::mem::size_of::<RingVertex>()) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            self.queue
                .write_buffer(&self.ring_vb, 0, bytemuck::cast_slice(&self.ring_verts));
        }

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame-encoder"),
            });

        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("pet-render-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            let resolve_bg = |key: BatchKey| -> Option<&wgpu::BindGroup> {
                match key {
                    BatchKey::CharacterAtlas => self.character_atlas.as_ref().map(|t| &t.bind_group),
                    BatchKey::ParticleAtlas => Some(&self.particle_atlas.bind_group),
                    BatchKey::Ui(slot) => self.ui_textures[slot].as_ref().map(|t| &t.bind_group),
                    BatchKey::Standalone(idx) => {
                        self.standalone_textures.get(idx).map(|t| &t.bind_group)
                    }
                }
            };

            // Draw HUD background + text first, then SDF rings right on top, then pet/bubble/menu
            if quad_bytes > 0 && hud_split_idx > 0 {
                rpass.set_pipeline(&self.quad_pipeline);
                rpass.set_bind_group(0, &self.globals_bind_group, &[]);
                rpass.set_vertex_buffer(0, self.quad_vb.slice(0..quad_bytes));
                for batch in &self.draw_batches[..hud_split_idx] {
                    if let Some(bg) = resolve_bg(batch.key) {
                        rpass.set_bind_group(1, bg, &[]);
                        rpass.draw(batch.start..(batch.start + batch.count), 0..1);
                    }
                }
            }

            if ring_bytes > 0 {
                rpass.set_pipeline(&self.ring_pipeline);
                rpass.set_bind_group(0, &self.globals_bind_group, &[]);
                rpass.set_vertex_buffer(0, self.ring_vb.slice(0..ring_bytes));
                rpass.draw(0..(self.ring_verts.len() as u32), 0..1);
            }

            // Draw perch landing guide right underneath the pet (for both mesh & cutout rigs)
            if quad_bytes > 0 && pre_mesh_split_idx > hud_split_idx {
                rpass.set_pipeline(&self.quad_pipeline);
                rpass.set_bind_group(0, &self.globals_bind_group, &[]);
                rpass.set_vertex_buffer(0, self.quad_vb.slice(0..quad_bytes));
                for batch in &self.draw_batches[hud_split_idx..pre_mesh_split_idx] {
                    if let Some(bg) = resolve_bg(batch.key) {
                        rpass.set_bind_group(1, bg, &[]);
                        rpass.draw(batch.start..(batch.start + batch.count), 0..1);
                    }
                }
            }

            if mesh_vbytes > 0 && mesh_ibytes > 0 && !self.mesh_batches.is_empty() {
                rpass.set_pipeline(&self.mesh_pipeline);
                rpass.set_bind_group(0, &self.globals_bind_group, &[]);
                rpass.set_vertex_buffer(0, self.mesh_vb.slice(0..mesh_vbytes));
                rpass.set_index_buffer(self.mesh_ib.slice(0..mesh_ibytes), wgpu::IndexFormat::Uint32);
                for (tex_key, start, count) in &self.mesh_batches {
                    let gt_opt = self.mesh_textures.get(tex_key).or_else(|| {
                        self.standalone_index
                            .get(tex_key)
                            .and_then(|&idx| self.standalone_textures.get(idx))
                    });
                    if let Some(gt) = gt_opt {
                        rpass.set_bind_group(1, &gt.bind_group, &[]);
                        rpass.draw_indexed(*start..(*start + *count), 0, 0..1);
                    }
                }
            }

            if quad_bytes > 0 && pre_mesh_split_idx < self.draw_batches.len() {
                rpass.set_bind_group(0, &self.globals_bind_group, &[]);
                rpass.set_vertex_buffer(0, self.quad_vb.slice(0..quad_bytes));
                let mut active_mesh_pipe = false;
                rpass.set_pipeline(&self.quad_pipeline);
                for batch in &self.draw_batches[pre_mesh_split_idx..] {
                    let want_mesh = matches!(batch.key, BatchKey::Standalone(_));
                    if want_mesh != active_mesh_pipe {
                        if want_mesh {
                            rpass.set_pipeline(&self.mesh_pipeline);
                        } else {
                            rpass.set_pipeline(&self.quad_pipeline);
                        }
                        active_mesh_pipe = want_mesh;
                    }
                    if let Some(bg) = resolve_bg(batch.key) {
                        rpass.set_bind_group(1, bg, &[]);
                        rpass.draw(batch.start..(batch.start + batch.count), 0..1);
                    }
                }
            }
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        self.queue.present(frame);
    }
}

#[allow(clippy::too_many_arguments)]
fn create_gpu_texture_mipmapped(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    label: &str,
    width: u32,
    height: u32,
    premul: &[u8],
) -> GpuTexture {
    create_gpu_texture_mipmapped_owned(
        device,
        queue,
        layout,
        sampler,
        label,
        width,
        height,
        premul.to_vec(),
    )
}

fn create_gpu_texture_mipmapped_owned(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    label: &str,
    width: u32,
    height: u32,
    mut cur_buf: Vec<u8>,
) -> GpuTexture {
    let w = width.max(1);
    let h = height.max(1);
    let mip_levels = (w.max(h).ilog2() + 1).max(1);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: mip_levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });

    let mut cur_w = w;
    let mut cur_h = h;
    for level in 0..mip_levels {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &cur_buf,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * cur_w),
                rows_per_image: Some(cur_h),
            },
            wgpu::Extent3d {
                width: cur_w,
                height: cur_h,
                depth_or_array_layers: 1,
            },
        );
        if cur_w == 1 && cur_h == 1 {
            break;
        }
        let next_w = (cur_w / 2).max(1);
        let next_h = (cur_h / 2).max(1);
        let mut next_buf = vec![0u8; (next_w * next_h * 4) as usize];
        for ny in 0..next_h {
            let sy0 = (ny * 2).min(cur_h - 1);
            let sy1 = (ny * 2 + 1).min(cur_h - 1);
            for nx in 0..next_w {
                let sx0 = (nx * 2).min(cur_w - 1);
                let sx1 = (nx * 2 + 1).min(cur_w - 1);
                let mut sum = [0u32; 4];
                for (sx, sy) in [(sx0, sy0), (sx1, sy0), (sx0, sy1), (sx1, sy1)] {
                    let si = ((sy * cur_w + sx) * 4) as usize;
                    for c in 0..4 {
                        sum[c] += cur_buf[si + c] as u32;
                    }
                }
                let di = ((ny * next_w + nx) * 4) as usize;
                for c in 0..4 {
                    next_buf[di + c] = ((sum[c] + 2) / 4) as u8;
                }
            }
        }
        cur_w = next_w;
        cur_h = next_h;
        cur_buf = next_buf;
    }

    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });

    GpuTexture {
        texture,
        bind_group,
        width: w,
        height: h,
        version: 1,
    }
}

#[allow(clippy::too_many_arguments)]
fn create_gpu_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    label: &str,
    width: u32,
    height: u32,
    premul: &[u8],
    version: u64,
) -> GpuTexture {
    let w = width.max(1);
    let h = height.max(1);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });

    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        premul,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * w),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );

    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });

    GpuTexture {
        texture,
        bind_group,
        width: w,
        height: h,
        version,
    }
}

fn pack_shelf_atlas(items: &[(String, u32, u32)], max_dim: u32, pad: u32) -> AtlasPlan {
    let mut sorted: Vec<(String, u32, u32)> = items
        .iter()
        .filter(|(_, w, h)| *w > 0 && *h > 0)
        .cloned()
        .collect();
    sorted.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.1.cmp(&a.1)).then_with(|| a.0.cmp(&b.0)));

    let target_w = max_dim.clamp(64, 2048);
    let mut cur_x = 0u32;
    let mut cur_y = 0u32;
    let mut row_h = 0u32;
    let mut used_w = 0u32;
    let mut placements = Vec::with_capacity(sorted.len());
    let mut overflow = Vec::new();

    for (id, w, h) in sorted {
        let slot_w = w.saturating_add(pad * 2);
        let slot_h = h.saturating_add(pad * 2);
        if slot_w > target_w || slot_h > max_dim {
            overflow.push(id);
            continue;
        }
        if cur_x + slot_w > target_w {
            cur_y = cur_y.saturating_add(row_h);
            cur_x = 0;
            row_h = 0;
        }
        if cur_y + slot_h > max_dim {
            overflow.push(id);
            continue;
        }
        placements.push(AtlasPlacement {
            id,
            x: cur_x + pad,
            y: cur_y + pad,
            w,
            h,
        });
        used_w = used_w.max(cur_x + slot_w);
        cur_x += slot_w;
        row_h = row_h.max(slot_h);
    }

    let used_h = cur_y + row_h;
    let atlas_w = ((used_w.max(64) + 63) & !63).clamp(used_w.max(1), target_w);
    let atlas_h = ((used_h.max(64) + 63) & !63).clamp(used_h.max(1), max_dim.max(1));

    AtlasPlan {
        atlas_w,
        atlas_h,
        placements,
        overflow,
    }
}

#[inline]
fn premultiply_pixel(px: [u8; 4], src_is_premul: bool) -> [u8; 4] {
    if src_is_premul {
        px
    } else {
        let a = px[3] as u16;
        [
            ((px[0] as u16 * a + 127) / 255) as u8,
            ((px[1] as u16 * a + 127) / 255) as u8,
            ((px[2] as u16 * a + 127) / 255) as u8,
            px[3],
        ]
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_to_premul_atlas(
    dst: &mut [u8],
    atlas_w: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    src: &[u8],
    src_is_premul: bool,
) {
    if w == 0 || h == 0 || src.len() < (w * h * 4) as usize {
        return;
    }
    let aw = atlas_w as usize;
    let put_dst = |buf: &mut [u8], dx: u32, dy: u32, px: [u8; 4]| {
        let di = (dy as usize * aw + dx as usize) * 4;
        if di + 4 <= buf.len() {
            buf[di..di + 4].copy_from_slice(&px);
        }
    };
    let read_dst = |buf: &[u8], dx: u32, dy: u32| -> [u8; 4] {
        let di = (dy as usize * aw + dx as usize) * 4;
        [buf[di], buf[di + 1], buf[di + 2], buf[di + 3]]
    };

    for sy in 0..h {
        let row_src = &src[(sy * w * 4) as usize..((sy + 1) * w * 4) as usize];
        let dy = y + sy;
        for sx in 0..w {
            let si = (sx * 4) as usize;
            let px = premultiply_pixel(
                [row_src[si], row_src[si + 1], row_src[si + 2], row_src[si + 3]],
                src_is_premul,
            );
            put_dst(dst, x + sx, dy, px);
        }
    }

    // 1px border extrusion from premultiplied interior edges prevents bilinear neighbor bleed
    if x >= 1 && y >= 1 && (x + w) < atlas_w {
        for sy in 0..h {
            let dy = y + sy;
            let left = read_dst(dst, x, dy);
            let right = read_dst(dst, x + w - 1, dy);
            put_dst(dst, x - 1, dy, left);
            put_dst(dst, x + w, dy, right);
        }
        for dx in (x - 1)..=(x + w) {
            let top = read_dst(dst, dx, y);
            let bot = read_dst(dst, dx, y + h - 1);
            put_dst(dst, dx, y - 1, top);
            put_dst(dst, dx, y + h, bot);
        }
    }
}

fn push_batch(batches: &mut Vec<DrawBatch>, key: BatchKey, start: u32, count: u32) {
    if let Some(last) = batches.last_mut() {
        if last.key == key && last.start + last.count == start {
            last.count += count;
            return;
        }
    }
    batches.push(DrawBatch { key, start, count });
}

fn push_rotated_quad(
    out: &mut Vec<QuadVertex>,
    pos: [f32; 2],
    size: [f32; 2],
    anchor: [f32; 2],
    angle_rad: f32,
    uv_rect: [f32; 4],
    tint: [f32; 4],
) {
    let lx0 = -anchor[0] * size[0];
    let ly0 = -anchor[1] * size[1];
    let lx1 = (1.0 - anchor[0]) * size[0];
    let ly1 = (1.0 - anchor[1]) * size[1];
    let c = angle_rad.cos();
    let s = angle_rad.sin();

    let rot = |lx: f32, ly: f32| -> [f32; 2] {
        [pos[0] + lx * c - ly * s, pos[1] + lx * s + ly * c]
    };

    let p00 = rot(lx0, ly0);
    let p10 = rot(lx1, ly0);
    let p11 = rot(lx1, ly1);
    let p01 = rot(lx0, ly1);

    let [u0, v0, u1, v1] = uv_rect;

    out.extend_from_slice(&[
        QuadVertex { pos: p00, uv: [u0, v0], color: tint },
        QuadVertex { pos: p10, uv: [u1, v0], color: tint },
        QuadVertex { pos: p11, uv: [u1, v1], color: tint },
        QuadVertex { pos: p00, uv: [u0, v0], color: tint },
        QuadVertex { pos: p11, uv: [u1, v1], color: tint },
        QuadVertex { pos: p01, uv: [u0, v1], color: tint },
    ]);
}

fn push_ring_quad(
    out: &mut Vec<RingVertex>,
    center: [f32; 2],
    half_extent: f32,
    params: [f32; 4],
    color_a: [f32; 4],
    color_b: [f32; 4],
) {
    let x0 = center[0] - half_extent;
    let y0 = center[1] - half_extent;
    let x1 = center[0] + half_extent;
    let y1 = center[1] + half_extent;

    let v = |pos: [f32; 2], local_uv: [f32; 2]| RingVertex {
        pos,
        local_uv,
        params,
        color_a,
        color_b,
    };

    out.extend_from_slice(&[
        v([x0, y0], [-1.0, -1.0]),
        v([x1, y0], [1.0, -1.0]),
        v([x1, y1], [1.0, 1.0]),
        v([x0, y0], [-1.0, -1.0]),
        v([x1, y1], [1.0, 1.0]),
        v([x0, y1], [-1.0, 1.0]),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelf_atlas_packs_32_sprites_without_overlap_or_overflow() {
        let items: Vec<(String, u32, u32)> = (0..32)
            .map(|i| {
                let w = 140 + (i % 5) * 40;
                let h = 160 + (i % 4) * 50;
                (format!("part_{i:02}"), w, h)
            })
            .collect();
        let plan = pack_shelf_atlas(&items, 2048, ATLAS_PADDING);
        assert!(plan.overflow.is_empty(), "unexpected overflow: {:?}", plan.overflow);
        assert_eq!(plan.placements.len(), 32);
        assert!(plan.atlas_w <= 2048);
        assert!(plan.atlas_h <= 2048);

        for (i, a) in plan.placements.iter().enumerate() {
            assert!(a.x >= ATLAS_PADDING);
            assert!(a.y >= ATLAS_PADDING);
            assert!(a.x + a.w + ATLAS_PADDING <= plan.atlas_w);
            assert!(a.y + a.h + ATLAS_PADDING <= plan.atlas_h);
            for b in &plan.placements[i + 1..] {
                let ax0 = a.x - ATLAS_PADDING;
                let ay0 = a.y - ATLAS_PADDING;
                let ax1 = a.x + a.w + ATLAS_PADDING;
                let ay1 = a.y + a.h + ATLAS_PADDING;
                let bx0 = b.x - ATLAS_PADDING;
                let by0 = b.y - ATLAS_PADDING;
                let bx1 = b.x + b.w + ATLAS_PADDING;
                let by1 = b.y + b.h + ATLAS_PADDING;
                let overlap = ax0 < bx1 && ax1 > bx0 && ay0 < by1 && ay1 > by0;
                assert!(!overlap, "atlas rects overlap: {:?} vs {:?}", a, b);
            }
        }
    }

    #[test]
    fn shelf_atlas_places_oversized_sprite_in_overflow() {
        let items = vec![
            ("normal".to_string(), 120, 120),
            ("too_wide".to_string(), 2046, 120),
        ];
        let plan = pack_shelf_atlas(&items, 2048, ATLAS_PADDING);
        assert_eq!(plan.placements.len(), 1);
        assert_eq!(plan.placements[0].id, "normal");
        assert_eq!(plan.overflow, vec!["too_wide".to_string()]);
    }

    #[test]
    fn blit_to_premul_atlas_premultiplies_and_extrudes_border() {
        let atlas_w = 16u32;
        let atlas_h = 16u32;
        let mut dst = vec![0u8; (atlas_w * atlas_h * 4) as usize];
        // 2x2 straight RGBA sprite: [200, 100, 50, 128]
        let src = [
            200, 100, 50, 128, 100, 200, 50, 255, // row 0
            40, 80, 120, 0, 255, 255, 255, 128, // row 1
        ];
        blit_to_premul_atlas(&mut dst, atlas_w, 4, 4, 2, 2, &src, false);

        let at = |x: u32, y: u32| -> [u8; 4] {
            let idx = ((y * atlas_w + x) * 4) as usize;
            [dst[idx], dst[idx + 1], dst[idx + 2], dst[idx + 3]]
        };
        let p00 = at(4, 4);
        assert_eq!(p00, [100, 50, 25, 128]);
        assert_eq!(at(5, 4), [100, 200, 50, 255]);
        assert_eq!(at(4, 5), [0, 0, 0, 0]);
        assert_eq!(at(5, 5), [128, 128, 128, 128]);

        // Extruded 1px border & corners match edge pixels
        assert_eq!(at(3, 4), p00);
        assert_eq!(at(4, 3), p00);
        assert_eq!(at(3, 3), p00);
        assert_eq!(at(6, 4), at(5, 4));
        assert_eq!(at(6, 6), at(5, 5));
    }
}
