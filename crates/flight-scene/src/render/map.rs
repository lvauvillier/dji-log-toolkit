//! The map on the GPU: each of its tiles painted once from the drawing of a vector tile into an
//! image, with its mipmaps, then draped on the land as a tile of imagery is.

use wgpu::util::DeviceExt as _;

use super::gpu::{image_group, COLOR, SAMPLES};
use crate::tiles::MapTile;
use crate::vector::drawing::{FillVertex, Step, StrokeVertex};
use crate::vector::style::{self, Paint};

/// Pixels on a side of a tile of the map
pub const MAP_TILE: u32 = 512;
/// The paints the shader has room for
const PAINTS: usize = 48;
const _: () = assert!(Paint::COUNT <= PAINTS);
const STENCIL: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;

/// What the map's shaders read, laid out as there
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct MapUniforms {
    transform: [f32; 4],
    colors: [[f32; 4]; PAINTS],
    strokes: [[f32; 4]; PAINTS],
}

/// A corner of the triangle that paints the pixels the fans of a paint covered
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CoverVertex {
    position: [f32; 2],
    paint: u32,
}

/// Paints the tiles of the map
pub(super) struct MapPainter {
    /// The fans of the polygons of a paint, into the stencil only: plus one where they turn one
    /// way, minus one the other
    fan: wgpu::RenderPipeline,
    /// The paint where the stencil isn't zero, which it leaves at zero
    cover: wgpu::RenderPipeline,
    stroke: wgpu::RenderPipeline,
    /// An image into the half of it under it: its mipmaps
    halve: wgpu::RenderPipeline,
    uniforms: wgpu::BindGroupLayout,
    /// What every tile is painted in, before it is resolved into its own image
    color: wgpu::TextureView,
    stencil: wgpu::TextureView,
}

impl MapPainter {
    /// `scene` has the shaders of the copy of an image, and `copy` their layout
    pub(super) fn new(
        device: &wgpu::Device,
        scene: &wgpu::ShaderModule,
        copy: &wgpu::PipelineLayout,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("flight-scene map"),
            source: wgpu::ShaderSource::Wgsl(include_str!("map.wgsl").into()),
        });
        let uniforms = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("flight-scene map"),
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
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("flight-scene map"),
            bind_group_layouts: &[Some(&uniforms)],
            immediate_size: 0,
        });
        let premultiplied = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        let keep = wgpu::StencilFaceState::IGNORE;
        let count = |pass_op| wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::Always,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Keep,
            pass_op,
        };
        let covered = wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::NotEqual,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Keep,
            pass_op: wgpu::StencilOperation::Zero,
        };
        struct Spec<'a> {
            vertex: &'a str,
            fragment: &'a str,
            formats: &'a [wgpu::VertexFormat],
            stencil: (wgpu::StencilFaceState, wgpu::StencilFaceState),
            color: bool,
        }
        let pipeline = |spec: Spec| {
            let mut offset = 0;
            let attributes: Vec<wgpu::VertexAttribute> = spec
                .formats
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
                .collect();
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("flight-scene map"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(spec.vertex),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: offset,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attributes,
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(spec.fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR,
                        blend: Some(premultiplied),
                        write_mask: if spec.color {
                            wgpu::ColorWrites::ALL
                        } else {
                            wgpu::ColorWrites::empty()
                        },
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: STENCIL,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: wgpu::StencilState {
                        front: spec.stencil.0,
                        back: spec.stencil.1,
                        read_mask: 0xff,
                        write_mask: 0xff,
                    },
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
        use wgpu::VertexFormat::{Float32, Float32x2, Uint32, Uint8x4};
        let fan = pipeline(Spec {
            vertex: "vs_fan",
            fragment: "fs_fan",
            formats: &[Float32x2],
            stencil: (
                count(wgpu::StencilOperation::IncrementWrap),
                count(wgpu::StencilOperation::DecrementWrap),
            ),
            color: false,
        });
        let cover = pipeline(Spec {
            vertex: "vs_cover",
            fragment: "fs_cover",
            formats: &[Float32x2, Uint32],
            stencil: (covered, covered),
            color: true,
        });
        let stroke = pipeline(Spec {
            vertex: "vs_stroke",
            fragment: "fs_stroke",
            formats: &[Float32x2, Float32x2, Float32, Uint8x4],
            stencil: (keep, keep),
            color: true,
        });
        let halve = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("flight-scene map mipmaps"),
            layout: Some(copy),
            vertex: wgpu::VertexState {
                module: scene,
                entry_point: Some("vs_blit"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: scene,
                entry_point: Some("fs_blit_linear"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR,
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
        let target = |format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("flight-scene map target"),
                    size: wgpu::Extent3d {
                        width: MAP_TILE,
                        height: MAP_TILE,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: SAMPLES,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        MapPainter {
            fan,
            cover,
            stroke,
            halve,
            uniforms,
            color: target(COLOR),
            stencil: target(STENCIL),
        }
    }

    /// Paints a tile of the map into an image of its own, with its mipmaps
    pub(super) fn paint(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        images: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        tile: &MapTile,
    ) -> wgpu::TextureView {
        let levels = MAP_TILE.ilog2() + 1;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("flight-scene map tile"),
            size: wgpu::Extent3d {
                width: MAP_TILE,
                height: MAP_TILE,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let level = |level: u32| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let drawing = &tile.drawing;
        let buffer = |contents: &[u8], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("flight-scene map"),
                // A buffer can't be empty
                contents: if contents.is_empty() {
                    &[0; 32]
                } else {
                    contents
                },
                usage,
            })
        };
        let (vertex, index) = (wgpu::BufferUsages::VERTEX, wgpu::BufferUsages::INDEX);
        let fills = buffer(
            bytemuck::cast_slice::<FillVertex, u8>(&drawing.fills),
            vertex,
        );
        let fill_indices = buffer(bytemuck::cast_slice(&drawing.fill_indices), index);
        let strokes = buffer(
            bytemuck::cast_slice::<StrokeVertex, u8>(&drawing.strokes),
            vertex,
        );
        let stroke_indices = buffer(bytemuck::cast_slice(&drawing.stroke_indices), index);
        // One triangle over the whole image for each paint that fills
        let covers: Vec<CoverVertex> = drawing
            .steps
            .iter()
            .filter_map(|step| match step {
                Step::Fill(paint, _) => Some(*paint),
                Step::Stroke(_) => None,
            })
            .flat_map(|paint| {
                [[-1.0, -1.0], [3.0, -1.0], [-1.0, 3.0]].map(|position| CoverVertex {
                    position,
                    paint: paint as u32,
                })
            })
            .collect();
        let covers = buffer(bytemuck::cast_slice(&covers), vertex);
        let uniforms = buffer(
            bytemuck::bytes_of(&uniforms(tile)),
            wgpu::BufferUsages::UNIFORM,
        );
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("flight-scene map"),
            layout: &self.uniforms,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });

        let [r, g, b, _] = linear(tile.palette.land());
        let first = level(0);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("flight-scene map tile"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.color,
                depth_slice: None,
                resolve_target: Some(&first),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: f64::from(r),
                        g: f64::from(g),
                        b: f64::from(b),
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.stencil,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Discard,
                }),
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &group, &[]);
        pass.set_stencil_reference(0);
        let mut cover = 0;
        for step in &drawing.steps {
            match step {
                Step::Fill(paint, range) => {
                    let triangle = cover..cover + 3;
                    cover += 3;
                    if style::opacity(*paint, tile.id.z) <= 0.0 {
                        continue;
                    }
                    pass.set_pipeline(&self.fan);
                    pass.set_vertex_buffer(0, fills.slice(..));
                    pass.set_index_buffer(fill_indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(range.clone(), 0, 0..1);
                    pass.set_pipeline(&self.cover);
                    pass.set_vertex_buffer(0, covers.slice(..));
                    pass.draw(triangle, 0..1);
                }
                Step::Stroke(range) => {
                    pass.set_pipeline(&self.stroke);
                    pass.set_vertex_buffer(0, strokes.slice(..));
                    pass.set_index_buffer(stroke_indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(range.clone(), 0, 0..1);
                }
            }
        }
        drop(pass);

        // Each level from the one above it
        let mut above = first;
        for index in 1..levels {
            let below = level(index);
            let source = image_group(device, images, sampler, &above);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("flight-scene map mipmap"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &below,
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
            pass.set_pipeline(&self.halve);
            pass.set_bind_group(1, &source, &[]);
            pass.draw(0..3, 0..1);
            drop(pass);
            above = below;
        }
        texture.create_view(&wgpu::TextureViewDescriptor::default())
    }
}

/// From sRGB to linear light, the opacity as it is
pub(super) fn linear(color: [u8; 4]) -> [f32; 4] {
    let l = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    [
        l(color[0]),
        l(color[1]),
        l(color[2]),
        f32::from(color[3]) / 255.0,
    ]
}

/// What the shaders read to paint a tile: the part of its vector tile it shows, and the color
/// and stroke of each paint at its zoom
fn uniforms(tile: &MapTile) -> MapUniforms {
    let (id, source) = (tile.id, tile.source);
    // The tiles of its zoom across its vector tile
    let scale = f64::from(1u32 << id.z.saturating_sub(source.z).min(31));
    let corner = |at: u32, from: u32| (f64::from(at) - f64::from(from) * scale) as f32;
    let mut uniforms = MapUniforms {
        transform: [
            scale as f32,
            corner(id.x, source.x),
            corner(id.y, source.y),
            MAP_TILE as f32,
        ],
        colors: [[0.0; 4]; PAINTS],
        strokes: [[0.0; 4]; PAINTS],
    };
    for paint in Paint::ALL {
        let mut color = linear(tile.palette.color(paint));
        color[3] *= style::opacity(paint, id.z);
        uniforms.colors[paint as usize] = color;
        let stroke = style::stroke(paint, id.z);
        uniforms.strokes[paint as usize] = [
            stroke.width * tile.scale,
            stroke.dash * tile.scale,
            stroke.gap * tile.scale,
            0.0,
        ];
    }
    uniforms
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::geo::TileId;
    use crate::vector::drawing::Drawing;
    use crate::vector::style::Palette;

    #[test]
    fn a_tile_of_a_higher_zoom_shows_a_part_of_its_vector_tile() {
        let tile = |id: TileId, source: TileId| MapTile {
            id,
            source,
            drawing: Arc::new(Drawing::default()),
            palette: Palette::Dark,
            scale: 2.0,
        };
        let source = TileId {
            z: 14,
            x: 8456,
            y: 5887,
        };
        assert_eq!(
            uniforms(&tile(source, source)).transform,
            [1.0, 0.0, 0.0, MAP_TILE as f32]
        );
        // The south-east quarter of its south-east quarter
        let part = TileId {
            z: 16,
            x: 8456 * 4 + 3,
            y: 5887 * 4 + 3,
        };
        let u = uniforms(&tile(part, source));
        assert_eq!(u.transform, [4.0, 3.0, 3.0, MAP_TILE as f32]);
        // Its lines twice as wide on a screen of two pixels a point
        let width = style::stroke(Paint::Major, 16).width;
        assert_eq!(u.strokes[Paint::Major as usize][0], width * 2.0);
        assert_eq!(u.colors[Paint::Water as usize][3], 1.0);
    }

    #[test]
    fn the_shaders_are_valid() {
        let module = naga::front::wgsl::parse_str(include_str!("map.wgsl"))
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(include_str!("map.wgsl"))));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{error:?}"));
    }
}
