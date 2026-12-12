//! The renderer's pipelines, made once per device.

use std::collections::HashMap;

use super::gpu::{heights_group, image_group, upload_heights, upload_image, COLOR, DEPTH, SAMPLES};
use super::Renderer;
use crate::buildings::BuildingVertex;
use crate::land::GridVertex;
use crate::mesh::SolidVertex;
use crate::track::LineVertex;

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
        let heights_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("flight-scene elevation"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let terrain_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("flight-scene terrain"),
            bind_group_layouts: &[
                Some(&uniform_layout),
                Some(&image_layout),
                Some(&heights_layout),
            ],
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
        use wgpu::VertexFormat::{Float32, Float32x2, Float32x3, Float32x4, Unorm8x4};
        let terrain_attributes = attributes(&[Float32x4]);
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
            layout: &terrain_layout,
            vertex: "vs_terrain",
            fragment: "fs_terrain",
            attributes: &terrain_attributes,
            stride: std::mem::size_of::<GridVertex>() as u64,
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
            fragment: "fs_curtain",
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
        let tinted = pipeline(Spec {
            layout: &solid_layout,
            vertex: "vs_solid",
            fragment: "fs_tint",
            attributes: &solid_attributes,
            stride: std::mem::size_of::<SolidVertex>() as u64,
            blend: Some(premultiplied),
            depth_write: false,
            cull: None,
            compare: wgpu::CompareFunction::LessEqual,
            color: true,
        });
        // One triangle over the view, behind everything: it leaves the depth as it is
        let sky = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("flight-scene sky"),
            layout: Some(&solid_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_sky"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_sky"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: SAMPLES,
                ..Default::default()
            },
            multiview_mask: None,
            cache: None,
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
        let sea_level = heights_group(
            device,
            &heights_layout,
            &upload_heights(device, queue, 1, &[0.0]),
        );
        let map = super::map::MapPainter::new(device, &shader, &blit_layout);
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
            tinted,
            blit,
            sky,
            uniform_layout,
            image_layout,
            heights_layout,
            sea_level,
            sampler,
            blank,
            max_size,
            map,
            views: HashMap::new(),
        }
    }
}
