//! The scene on the GPU. Each view of a scene draws into its own image, with its own depth, in
//! [`Renderer::prepare`]; [`Renderer::paint`] then copies that image into the host's frame, in the
//! viewport the host set. The host keeps one renderer per device.

use std::collections::HashMap;
use std::sync::Arc;

use wgpu::util::DeviceExt as _;

use crate::buildings::{BuildingVertex, Buildings};
use crate::camera::OrbitCamera;
use crate::imagery::Imagery;
use crate::math::{self, Mat4, Vec3};
use crate::scene::{
    self, AircraftColors, Ground, LineVertex, Mesh, Ring, SolidVertex, TerrainVertex, Track,
};

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// The scene's image: linear colors, stored in sRGB
const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const SAMPLES: u32 = 4;
/// How far the camera's picture is from its lens, in units of the models: the aircraft is two
const CAMERA_DEPTH: f32 = 1.4;
/// Frames of the host after which an image of a view nobody draws is freed
const FORGET_AFTER: u64 = 300;

/// The aircraft at a time: where it is and how it is turned, in radians
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub position: Vec3,
    /// Clockwise from the north
    pub yaw: f32,
    /// Nose up
    pub pitch: f32,
    /// Right side down
    pub roll: f32,
    /// The gimbal's pitch, up positive, and its heading clockwise from the north: its own
    /// angles, not the aircraft's
    pub gimbal: Option<(f32, f32)>,
    /// Where the log lost the aircraft and the host guesses its pose: drawn as a ghost, faint
    /// and pale, without its stem
    pub ghost: bool,
}

/// The colors and sizes of a view, in sRGB
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub background: [u8; 4],
    /// The terrain without imagery
    pub ground: [u8; 4],
    /// The edge of the track
    pub casing: [u8; 4],
    pub aircraft: AircraftColors,
    /// The camera's pinhole
    pub camera: [u8; 4],
    pub home: [u8; 4],
    /// The line from the aircraft down to the ground
    pub stem: [u8; 4],
    /// The track's width, in pixels
    pub line_width: f32,
    /// The curtain's opacity at the top, from 0 to 1
    pub curtain: f32,
    /// Pixels on the screen for a unit of the models, whatever their distance: the aircraft is
    /// about two units wide
    pub model_pixels: f32,
}

/// How much of the track a view draws
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrackShown {
    All,
    /// The part flown up to a time
    Until(f64),
    /// The part flown in the `seconds` up to `now`, fading out with age
    Trail {
        now: f64,
        seconds: f64,
    },
    Hidden,
}

/// What a view draws in a frame
#[derive(Debug, Clone)]
pub struct Frame {
    pub ground: Arc<Ground>,
    /// The land around the ground, from the nearest ring out, as they come
    pub rings: Vec<Arc<Ring>>,
    /// The buildings on the ground and on the rings, as they come, each set with how far it has
    /// risen: from 0, flat on the ground, to 1, at its heights
    pub buildings: Vec<(Arc<Buildings>, f32)>,
    pub track: Arc<Track>,
    pub shown: TrackShown,
    pub camera: OrbitCamera,
    /// Pixels
    pub size: [u32; 2],
    pub aircraft: Option<Pose>,
    /// The home point, on the ground
    pub home: Option<Vec3>,
    /// Meters from the middle of the ground where the land starts to fade into the background,
    /// and where it is gone: the horizon
    pub fog: Option<[f32; 2]>,
    pub style: Style,
}

/// The values every draw reads, laid out as in the shader
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    view_proj: [[f32; 4]; 4],
    model: [[f32; 4]; 4],
    color: [f32; 4],
    light: [f32; 4],
    viewport: [f32; 4],
    fog_color: [f32; 4],
    fog: [f32; 4],
}

/// The opacity of the track where something hides it
const HIDDEN_OPACITY: f32 = 0.35;
/// The opacity of the aircraft as a ghost
const GHOST_OPACITY: f32 = 0.45;

/// Toward the sun: from the south-west, high
const SUN: Vec3 = [-0.45, -0.55, 0.7];

pub struct Renderer {
    terrain: wgpu::RenderPipeline,
    solid: wgpu::RenderPipeline,
    curtain: wgpu::RenderPipeline,
    /// The edge of the track, under it: it leaves the depth to the line
    casing: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    /// The buildings, opaque: the track shows faintly where they hide it
    buildings: wgpu::RenderPipeline,
    /// The track where something hides it
    hidden: wgpu::RenderPipeline,
    /// The aircraft as a ghost: its depth, then its color where it is the nearest, so that its
    /// parts don't show through each other
    ghost_depth: wgpu::RenderPipeline,
    ghost: wgpu::RenderPipeline,
    blit: wgpu::RenderPipeline,
    uniform_layout: wgpu::BindGroupLayout,
    image_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// The image of a terrain without imagery
    blank: wgpu::BindGroup,
    max_size: u32,
    views: HashMap<u64, View>,
}

/// A buffer of vertices and its indices
struct Buffers {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

impl Buffers {
    fn new<V: bytemuck::Pod>(device: &wgpu::Device, vertices: &[V], indices: &[u32]) -> Self {
        let init = |contents: &[u8], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("flight-scene"),
                contents,
                usage,
            })
        };
        // A buffer can't be empty
        let vertices: &[u8] = if vertices.is_empty() {
            &[0; 64]
        } else {
            bytemuck::cast_slice(vertices)
        };
        let index_bytes: &[u8] = if indices.is_empty() {
            &[0; 12]
        } else {
            bytemuck::cast_slice(indices)
        };
        Buffers {
            vertices: init(vertices, wgpu::BufferUsages::VERTEX),
            indices: init(index_bytes, wgpu::BufferUsages::INDEX),
            count: indices.len() as u32,
        }
    }

    fn of<V: bytemuck::Pod>(device: &wgpu::Device, mesh: &Mesh<V>) -> Self {
        Buffers::new(device, &mesh.vertices, &mesh.indices)
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, count: u32) {
        let count = count.min(self.count);
        if count == 0 {
            return;
        }
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..count, 0, 0..1);
    }
}

/// A uniform buffer and its bind group
struct Slot {
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
}

/// The ground of a view on the GPU
struct GroundGpu {
    of: Arc<Ground>,
    terrain: Buffers,
    sides: Buffers,
    image: Option<wgpu::BindGroup>,
}

/// A set of buildings on the GPU, with its own uniforms: how far it has risen
struct BuildingsGpu {
    of: Arc<Buildings>,
    mesh: Buffers,
    slot: Slot,
}

/// A ring on the GPU, with its own uniforms: whether it has imagery
struct PatchGpu {
    of: Arc<Ring>,
    terrain: Buffers,
    sides: Buffers,
    image: Option<wgpu::BindGroup>,
    slot: Slot,
}

struct TrackGpu {
    of: Arc<Track>,
    line: Buffers,
    curtain: Buffers,
}

impl TrackGpu {
    fn new(device: &wgpu::Device, track: Arc<Track>, curtain: f32) -> Self {
        let segments = track.points.len().saturating_sub(1);
        TrackGpu {
            line: Buffers::new(
                device,
                &track.line_vertices(),
                &scene::quad_indices(segments),
            ),
            curtain: Buffers::new(
                device,
                &track.curtain_vertices(curtain),
                &scene::ring_indices(segments),
            ),
            of: track,
        }
    }
}

/// The trail of a view, rebuilt as the time moves: the track it is cut from, and its times
struct TrailGpu {
    key: (usize, u64, u64),
    gpu: TrackGpu,
}

struct Models {
    colors: (AircraftColors, [u8; 4], [u8; 4], [u8; 4]),
    aircraft: Buffers,
    camera: Buffers,
    home: Buffers,
    stem: Buffers,
}

/// The image a view draws into
struct Target {
    size: [u32; 2],
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    resolved: wgpu::TextureView,
    /// The resolved image, for the copy into the host's frame
    copy: wgpu::BindGroup,
}

/// What a view draws, kept between frames
struct View {
    last_frame: u64,
    ground: Option<GroundGpu>,
    rings: Vec<PatchGpu>,
    buildings: Vec<BuildingsGpu>,
    track: Option<TrackGpu>,
    trail: Option<TrailGpu>,
    models: Option<Models>,
    target: Option<Target>,
    slots: Slots,
}

/// One uniform slot per draw
struct Slots {
    terrain: Slot,
    sides: Slot,
    casing: Slot,
    line: Slot,
    curtain: Slot,
    aircraft: Slot,
    camera: Slot,
    home: Slot,
    stem: Slot,
    hidden: Slot,
}

impl Renderer {
    /// The pipelines for frames of `target` format, the host's
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, target: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("flight-scene"),
            source: wgpu::ShaderSource::Wgsl(include_str!("scene.wgsl").into()),
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("flight-scene uniforms"),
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
        let image_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("flight-scene image"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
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
        let scene_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("flight-scene"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&image_layout)],
            immediate_size: 0,
        });
        let solid_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("flight-scene solid"),
            bind_group_layouts: &[Some(&uniform_layout)],
            immediate_size: 0,
        });
        let blit_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("flight-scene copy"),
            bind_group_layouts: &[None, Some(&image_layout)],
            immediate_size: 0,
        });

        let attributes = |formats: &[wgpu::VertexFormat]| -> Vec<wgpu::VertexAttribute> {
            let mut offset = 0;
            formats
                .iter()
                .enumerate()
                .map(|(location, &format)| {
                    let attribute = wgpu::VertexAttribute {
                        format,
                        offset,
                        shader_location: location as u32,
                    };
                    offset += format.size();
                    attribute
                })
                .collect()
        };
        use wgpu::VertexFormat::{Float32, Float32x2, Float32x3, Unorm8x4};
        let terrain_attributes = attributes(&[Float32x3, Float32x3, Float32x2]);
        let solid_attributes = attributes(&[Float32x3, Float32x3, Unorm8x4]);
        let building_attributes = attributes(&[Float32x3, Float32x3, Unorm8x4, Float32]);
        let line_attributes = attributes(&[Float32x3, Float32x3, Float32x2, Unorm8x4, Float32]);

        let premultiplied = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        };
        struct Spec<'a> {
            layout: &'a wgpu::PipelineLayout,
            vertex: &'a str,
            fragment: &'a str,
            attributes: &'a [wgpu::VertexAttribute],
            stride: u64,
            blend: Option<wgpu::BlendState>,
            depth_write: bool,
            cull: Option<wgpu::Face>,
            /// Draws where it is nearer than what is there, or with `Greater`, where it is hidden
            compare: wgpu::CompareFunction,
            /// False for a pass that writes the depth only
            color: bool,
        }
        let pipeline = |spec: Spec| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("flight-scene"),
                layout: Some(spec.layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(spec.vertex),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: spec.stride,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: spec.attributes,
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(spec.fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR,
                        blend: spec.blend,
                        write_mask: if spec.color {
                            wgpu::ColorWrites::ALL
                        } else {
                            wgpu::ColorWrites::empty()
                        },
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode: spec.cull,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(spec.depth_write),
                    depth_compare: Some(spec.compare),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: SAMPLES,
                    ..Default::default()
                },
                multiview_mask: None,
                cache: None,
            })
        };
        let terrain = pipeline(Spec {
            layout: &scene_layout,
            vertex: "vs_terrain",
            fragment: "fs_terrain",
            attributes: &terrain_attributes,
            stride: std::mem::size_of::<TerrainVertex>() as u64,
            blend: None,
            depth_write: true,
            cull: None,
            compare: wgpu::CompareFunction::LessEqual,
            color: true,
        });
        let solid = pipeline(Spec {
            layout: &solid_layout,
            vertex: "vs_solid",
            fragment: "fs_solid",
            attributes: &solid_attributes,
            stride: std::mem::size_of::<SolidVertex>() as u64,
            blend: Some(premultiplied),
            depth_write: true,
            cull: None,
            compare: wgpu::CompareFunction::LessEqual,
            color: true,
        });
        let curtain = pipeline(Spec {
            layout: &solid_layout,
            vertex: "vs_solid",
            fragment: "fs_solid",
            attributes: &solid_attributes,
            stride: std::mem::size_of::<SolidVertex>() as u64,
            blend: Some(premultiplied),
            depth_write: false,
            cull: None,
            compare: wgpu::CompareFunction::LessEqual,
            color: true,
        });
        let casing = pipeline(Spec {
            layout: &solid_layout,
            vertex: "vs_line",
            fragment: "fs_line",
            attributes: &line_attributes,
            stride: std::mem::size_of::<LineVertex>() as u64,
            blend: Some(premultiplied),
            depth_write: false,
            cull: None,
            compare: wgpu::CompareFunction::LessEqual,
            color: true,
        });
        let line = pipeline(Spec {
            layout: &solid_layout,
            vertex: "vs_line",
            fragment: "fs_line",
            attributes: &line_attributes,
            stride: std::mem::size_of::<LineVertex>() as u64,
            blend: Some(premultiplied),
            depth_write: true,
            cull: None,
            compare: wgpu::CompareFunction::LessEqual,
            color: true,
        });
        let buildings = pipeline(Spec {
            layout: &solid_layout,
            vertex: "vs_building",
            fragment: "fs_building",
            attributes: &building_attributes,
            stride: std::mem::size_of::<BuildingVertex>() as u64,
            blend: None,
            depth_write: true,
            cull: Some(wgpu::Face::Back),
            compare: wgpu::CompareFunction::LessEqual,
            color: true,
        });
        // The track where something hides it, faintly
        let hidden = pipeline(Spec {
            layout: &solid_layout,
            vertex: "vs_line",
            fragment: "fs_line",
            attributes: &line_attributes,
            stride: std::mem::size_of::<LineVertex>() as u64,
            blend: Some(premultiplied),
            depth_write: false,
            cull: None,
            compare: wgpu::CompareFunction::Greater,
            color: true,
        });
        let ghost_depth = pipeline(Spec {
            layout: &solid_layout,
            vertex: "vs_solid",
            fragment: "fs_ghost",
            attributes: &solid_attributes,
            stride: std::mem::size_of::<SolidVertex>() as u64,
            blend: None,
            depth_write: true,
            cull: None,
            compare: wgpu::CompareFunction::LessEqual,
            color: false,
        });
        let ghost = pipeline(Spec {
            layout: &solid_layout,
            vertex: "vs_solid",
            fragment: "fs_ghost",
            attributes: &solid_attributes,
            stride: std::mem::size_of::<SolidVertex>() as u64,
            blend: Some(premultiplied),
            depth_write: false,
            cull: None,
            compare: wgpu::CompareFunction::Equal,
            color: true,
        });
        let blit = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("flight-scene copy"),
            layout: Some(&blit_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_blit"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(if target.is_srgb() {
                    "fs_blit_linear"
                } else {
                    "fs_blit_gamma"
                }),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("flight-scene"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let max_size = device.limits().max_texture_dimension_2d;
        let white = upload_image(device, queue, &[(1, 1, &[255; 4])]);
        let blank = image_group(device, &image_layout, &sampler, &white);
        Renderer {
            terrain,
            solid,
            curtain,
            casing,
            line,
            buildings,
            hidden,
            ghost_depth,
            ghost,
            blit,
            uniform_layout,
            image_layout,
            sampler,
            blank,
            max_size,
            views: HashMap::new(),
        }
    }

    /// Draws a view of the scene into its own image, to be copied by [`Renderer::paint`]. `id`
    /// names the view; `host_frame` counts the host's frames, to free the views nobody draws.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        id: u64,
        host_frame: u64,
        frame: &Frame,
    ) {
        self.views
            .retain(|_, view| view.last_frame + FORGET_AFTER >= host_frame);
        let size = [
            frame.size[0].clamp(1, self.max_size),
            frame.size[1].clamp(1, self.max_size),
        ];
        if !self.views.contains_key(&id) {
            let view = View {
                last_frame: host_frame,
                ground: None,
                rings: Vec::new(),
                buildings: Vec::new(),
                track: None,
                trail: None,
                models: None,
                target: None,
                slots: self.slots(device),
            };
            self.views.insert(id, view);
        }
        // Built apart from the view, which is borrowed from the renderer
        let needs_ground = !self.views[&id]
            .ground
            .as_ref()
            .is_some_and(|g| Arc::ptr_eq(&g.of, &frame.ground));
        let ground = needs_ground.then(|| self.upload_ground(device, queue, &frame.ground));
        // Each ring and buildings sent once, kept while the frames have them
        let (mut old_rings, mut old_buildings) = match self.views.get_mut(&id) {
            Some(view) => (
                std::mem::take(&mut view.rings),
                std::mem::take(&mut view.buildings),
            ),
            None => return,
        };
        let rings: Vec<PatchGpu> = frame
            .rings
            .iter()
            .map(
                |ring| match old_rings.iter().position(|p| Arc::ptr_eq(&p.of, ring)) {
                    Some(i) => old_rings.swap_remove(i),
                    None => self.upload_ring(device, queue, ring),
                },
            )
            .collect();
        let buildings: Vec<BuildingsGpu> = frame
            .buildings
            .iter()
            .map(|(buildings, _)| {
                match old_buildings
                    .iter()
                    .position(|b| Arc::ptr_eq(&b.of, buildings))
                {
                    Some(i) => old_buildings.swap_remove(i),
                    None => BuildingsGpu {
                        of: buildings.clone(),
                        mesh: Buffers::of(device, &buildings.mesh),
                        slot: self.slot(device),
                    },
                }
            })
            .collect();
        let needs_target = !self.views[&id]
            .target
            .as_ref()
            .is_some_and(|t| t.size == size);
        let target = needs_target.then(|| self.target(device, size));
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        view.last_frame = host_frame;
        if let Some(ground) = ground {
            view.ground = Some(ground);
        }
        view.rings = rings;
        view.buildings = buildings;
        if let Some(target) = target {
            view.target = Some(target);
        }
        if !view
            .track
            .as_ref()
            .is_some_and(|t| Arc::ptr_eq(&t.of, &frame.track))
        {
            view.track = Some(TrackGpu::new(
                device,
                frame.track.clone(),
                frame.style.curtain,
            ));
        }
        if let TrackShown::Trail { now, seconds } = frame.shown {
            let key = (
                Arc::as_ptr(&frame.track) as usize,
                now.to_bits(),
                seconds.to_bits(),
            );
            if !view.trail.as_ref().is_some_and(|t| t.key == key) {
                let trail = Arc::new(frame.track.trail(now, seconds));
                view.trail = Some(TrailGpu {
                    key,
                    gpu: TrackGpu::new(device, trail, frame.style.curtain),
                });
            }
        }
        let style = &frame.style;
        let colors = (style.aircraft, style.camera, style.home, style.stem);
        if !view.models.as_ref().is_some_and(|m| m.colors == colors) {
            view.models = Some(Models {
                colors,
                aircraft: Buffers::of(device, &scene::aircraft_mesh(style.aircraft)),
                camera: Buffers::of(device, &scene::camera_mesh(style.camera, CAMERA_DEPTH)),
                home: Buffers::of(device, &scene::home_mesh(style.home)),
                stem: Buffers::of(device, &scene::stem_mesh(style.stem)),
            });
        }

        let camera = &frame.camera;
        let aspect = size[0] as f32 / size[1] as f32;
        let view_proj = camera.view_projection(aspect);
        let eye = camera.eye();
        // Meters per pixel at a distance, so that a model keeps its size on the screen
        let per_pixel = |at: Vec3| {
            let distance = math::length(math::sub(at, eye)).max(0.1);
            2.0 * distance * (crate::camera::FOV_Y / 2.0).tan() / size[1] as f32
        };
        let sun = math::normalize(SUN);
        let linear = |c: [u8; 4]| {
            let l = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            [l(c[0]), l(c[1]), l(c[2]), f32::from(c[3]) / 255.0]
        };
        let has_imagery = view.ground.as_ref().is_some_and(|g| g.image.is_some());
        // From the middle of the ground; none: so far that nothing fades
        let middle = frame.ground.center();
        let fog = match frame.fog {
            Some([start, end]) => [middle[0], middle[1], start, end.max(start + 1.0)],
            None => [middle[0], middle[1], 1e30, 2e30],
        };
        let uniforms = |model: Mat4, color: [f32; 4], width: f32| Uniforms {
            view_proj: view_proj.to_cols_array(),
            model: model.to_cols_array(),
            color,
            light: [sun[0], sun[1], sun[2], if has_imagery { 1.0 } else { 0.0 }],
            // The track's width at one point per pixel is 3.5: the dashes scale with it
            viewport: [
                size[0] as f32,
                size[1] as f32,
                width,
                style.line_width / 3.5,
            ],
            fog_color: linear(style.background),
            fog,
        };
        let write = |slot: &Slot, u: Uniforms| {
            queue.write_buffer(&slot.buffer, 0, bytemuck::bytes_of(&u));
        };
        let slots = &view.slots;
        let none = [0.0; 4];
        write(
            &slots.terrain,
            uniforms(Mat4::IDENTITY, linear(style.ground), 0.0),
        );
        write(&slots.sides, uniforms(Mat4::IDENTITY, none, 0.0));
        for patch in &view.rings {
            let mut u = uniforms(Mat4::IDENTITY, linear(style.ground), 0.0);
            u.light[3] = if patch.image.is_some() { 1.0 } else { 0.0 };
            write(&patch.slot, u);
        }
        write(&slots.curtain, uniforms(Mat4::IDENTITY, none, 0.0));
        write(
            &slots.casing,
            uniforms(Mat4::IDENTITY, linear(style.casing), style.line_width + 3.0),
        );
        write(
            &slots.line,
            uniforms(Mat4::IDENTITY, none, style.line_width),
        );
        // Lines take their opacity from the light's last value, below one
        let mut hidden = uniforms(Mat4::IDENTITY, none, style.line_width * 0.7);
        hidden.light = [0.0, 0.0, 0.0, HIDDEN_OPACITY];
        write(&slots.hidden, hidden);
        // The buildings' light turns with the view: from behind the viewer, on the left
        let (sy, cy) = frame.camera.yaw.sin_cos();
        let (back, left) = ([-sy, -cy], [-cy, sy]);
        let (s35, c35) = 0.6f32.sin_cos();
        // How far each set has risen, in the light's last value
        for (gpu, (_, risen)) in view.buildings.iter().zip(&frame.buildings) {
            let mut lit = uniforms(Mat4::IDENTITY, none, 0.0);
            lit.light = [
                back[0] * c35 + left[0] * s35,
                back[1] * c35 + left[1] * s35,
                0.0,
                risen.clamp(0.0, 1.0),
            ];
            write(&gpu.slot, lit);
        }
        let mut draw_aircraft = None;
        if let Some(pose) = frame.aircraft {
            let k = per_pixel(pose.position) * style.model_pixels;
            let model = Mat4::translation(pose.position)
                .mul(&Mat4::rotation_z(-pose.yaw))
                .mul(&Mat4::rotation_x(pose.pitch))
                .mul(&Mat4::rotation_y(pose.roll))
                .mul(&Mat4::scaling([k, k, k]));
            // A ghost takes its opacity from the light's last value
            let ghostly = |mut u: Uniforms| {
                if pose.ghost {
                    u.light[3] = GHOST_OPACITY;
                }
                u
            };
            write(&slots.aircraft, ghostly(uniforms(model, none, 0.0)));
            if let Some((pitch, heading)) = pose.gimbal {
                // On the aircraft, but turned by the gimbal alone
                let lens = model.transform(scene::LENS);
                let camera = Mat4::translation([lens[0], lens[1], lens[2]])
                    .mul(&Mat4::rotation_z(-heading))
                    .mul(&Mat4::rotation_x(pitch.clamp(-1.6, 1.6)))
                    .mul(&Mat4::scaling([k, k, k]));
                write(&slots.camera, ghostly(uniforms(camera, none, 0.0)));
            }
            let floor = frame.ground.ground_at_local(pose.position);
            let height = pose.position[2] - floor;
            if height > 0.5 && !pose.ghost {
                let w = per_pixel(pose.position) * 1.5;
                let stem = Mat4::translation([pose.position[0], pose.position[1], floor])
                    .mul(&Mat4::scaling([w, w, height]));
                write(&slots.stem, uniforms(stem, none, 0.0));
                draw_aircraft = Some(true);
            } else {
                draw_aircraft = Some(false);
            }
        }
        if let Some(home) = frame.home {
            let k = per_pixel(home) * style.model_pixels * 1.6;
            let model = Mat4::translation(home).mul(&Mat4::scaling([k, k, k]));
            write(&slots.home, uniforms(model, none, 0.0));
        }

        let (Some(target), Some(ground), Some(track), Some(models)) =
            (&view.target, &view.ground, &view.track, &view.models)
        else {
            return;
        };
        let [r, g, b, a] = linear(style.background);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("flight-scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.color,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: f64::from(r),
                        g: f64::from(g),
                        b: f64::from(b),
                        a: f64::from(a),
                    }),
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

        pass.set_pipeline(&self.terrain);
        pass.set_bind_group(0, &slots.terrain.group, &[]);
        pass.set_bind_group(1, ground.image.as_ref().unwrap_or(&self.blank), &[]);
        ground.terrain.draw(&mut pass, u32::MAX);

        for patch in &view.rings {
            pass.set_bind_group(0, &patch.slot.group, &[]);
            pass.set_bind_group(1, patch.image.as_ref().unwrap_or(&self.blank), &[]);
            patch.terrain.draw(&mut pass, u32::MAX);
        }

        pass.set_pipeline(&self.solid);
        pass.set_bind_group(0, &slots.sides.group, &[]);
        ground.sides.draw(&mut pass, u32::MAX);
        for patch in &view.rings {
            patch.sides.draw(&mut pass, u32::MAX);
        }

        let shown = match frame.shown {
            TrackShown::All => Some((track, u32::MAX)),
            TrackShown::Until(t) => Some((track, track.of.segments_until(Some(t)) as u32)),
            TrackShown::Trail { .. } => view.trail.as_ref().map(|t| (&t.gpu, u32::MAX)),
            TrackShown::Hidden => None,
        };
        if let Some((track, segments)) = shown {
            let count = segments.saturating_mul(6);
            pass.set_pipeline(&self.casing);
            pass.set_bind_group(0, &slots.casing.group, &[]);
            track.line.draw(&mut pass, count);
            pass.set_pipeline(&self.line);
            pass.set_bind_group(0, &slots.line.group, &[]);
            track.line.draw(&mut pass, count);
        }

        pass.set_pipeline(&self.solid);
        if frame.home.is_some() {
            pass.set_bind_group(0, &slots.home.group, &[]);
            models.home.draw(&mut pass, u32::MAX);
        }
        if draw_aircraft == Some(true) {
            pass.set_bind_group(0, &slots.stem.group, &[]);
            models.stem.draw(&mut pass, u32::MAX);
        }

        pass.set_pipeline(&self.buildings);
        for (gpu, (_, risen)) in view.buildings.iter().zip(&frame.buildings) {
            if *risen > 0.0 {
                pass.set_bind_group(0, &gpu.slot.group, &[]);
                gpu.mesh.draw(&mut pass, u32::MAX);
            }
        }
        // The track where the buildings or the terrain hide it
        if let Some((track, segments)) = shown {
            pass.set_pipeline(&self.hidden);
            pass.set_bind_group(0, &slots.hidden.group, &[]);
            track.line.draw(&mut pass, segments.saturating_mul(6));
        }

        // Over everything opaque
        if let Some((track, segments)) = shown {
            pass.set_pipeline(&self.curtain);
            pass.set_bind_group(0, &slots.curtain.group, &[]);
            track.curtain.draw(&mut pass, segments.saturating_mul(6));
        }
        drop(pass);

        // The aircraft and its camera last, over the whole scene: on a depth of their own, so
        // that neither the track nor the terrain hides them
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("flight-scene aircraft"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.color,
                depth_slice: None,
                resolve_target: Some(&target.resolved),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Discard,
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
        if let (Some(pose), true) = (frame.aircraft, draw_aircraft.is_some()) {
            let pipelines = if pose.ghost {
                vec![&self.ghost_depth, &self.ghost]
            } else {
                vec![&self.solid]
            };
            for pipeline in pipelines {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &slots.aircraft.group, &[]);
                models.aircraft.draw(&mut pass, u32::MAX);
                if pose.gimbal.is_some() {
                    pass.set_bind_group(0, &slots.camera.group, &[]);
                    models.camera.draw(&mut pass, u32::MAX);
                }
            }
        }
    }

    /// Copies the image of a view into the host's frame, over the viewport the host set
    pub fn paint(&self, pass: &mut wgpu::RenderPass<'_>, id: u64) {
        let Some(target) = self.views.get(&id).and_then(|v| v.target.as_ref()) else {
            return;
        };
        pass.set_pipeline(&self.blit);
        pass.set_bind_group(1, &target.copy, &[]);
        pass.draw(0..3, 0..1);
    }

    fn slot(&self, device: &wgpu::Device) -> Slot {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("flight-scene uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("flight-scene uniforms"),
            layout: &self.uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        Slot { buffer, group }
    }

    fn upload_ring(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        ring: &Arc<Ring>,
    ) -> PatchGpu {
        PatchGpu {
            of: ring.clone(),
            terrain: Buffers::of(device, &ring.terrain),
            sides: Buffers::of(device, &ring.sides),
            image: ring
                .imagery
                .as_ref()
                .filter(|i| i.width <= self.max_size && i.height <= self.max_size)
                .map(|i| {
                    let view = upload_image(device, queue, &image_levels(i));
                    self.image_group(device, &view)
                }),
            slot: self.slot(device),
        }
    }

    fn slots(&self, device: &wgpu::Device) -> Slots {
        let slot = || {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("flight-scene uniforms"),
                size: std::mem::size_of::<Uniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("flight-scene uniforms"),
                layout: &self.uniform_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            Slot { buffer, group }
        };
        Slots {
            terrain: slot(),
            sides: slot(),
            casing: slot(),
            line: slot(),
            curtain: slot(),
            aircraft: slot(),
            camera: slot(),
            home: slot(),
            stem: slot(),
            hidden: slot(),
        }
    }

    fn image_group(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        image_group(device, &self.image_layout, &self.sampler, view)
    }

    fn upload_ground(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        ground: &Arc<Ground>,
    ) -> GroundGpu {
        let image = ground
            .imagery
            .as_ref()
            .filter(|i| i.width <= self.max_size && i.height <= self.max_size)
            .map(|i| {
                let view = upload_image(device, queue, &image_levels(i));
                self.image_group(device, &view)
            });
        GroundGpu {
            of: ground.clone(),
            terrain: Buffers::of(device, &ground.terrain),
            sides: Buffers::of(device, &ground.sides),
            image,
        }
    }

    fn target(&self, device: &wgpu::Device, size: [u32; 2]) -> Target {
        let texture = |format, samples, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("flight-scene target"),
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
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let color = texture(COLOR, SAMPLES, attachment);
        let depth = texture(DEPTH, SAMPLES, attachment);
        let resolved = texture(COLOR, 1, attachment | wgpu::TextureUsages::TEXTURE_BINDING);
        let copy = self.image_group(device, &resolved);
        Target {
            size,
            color,
            depth,
            resolved,
            copy,
        }
    }
}

/// The levels of an imagery, the image then its mipmaps
fn image_levels(imagery: &Imagery) -> Vec<(u32, u32, &[u8])> {
    std::iter::once((imagery.width, imagery.height, imagery.rgba.as_slice()))
        .chain(
            imagery
                .mips
                .iter()
                .map(|(w, h, data)| (*w, *h, data.as_slice())),
        )
        .collect()
}

/// An RGBA image on the GPU, from its levels: the image, then its mipmaps
fn upload_image(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    levels: &[(u32, u32, &[u8])],
) -> wgpu::TextureView {
    let (width, height, _) = levels[0];
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("flight-scene imagery"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: COLOR,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (mip, &(w, h, data)) in levels.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: mip as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * w),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
    }
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn image_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("flight-scene image"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

#[cfg(test)]
mod shader_tests {
    #[test]
    fn the_shaders_are_valid() {
        let module = naga::front::wgsl::parse_str(include_str!("scene.wgsl"))
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(include_str!("scene.wgsl"))));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{error:?}"));
    }
}
