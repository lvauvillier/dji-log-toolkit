//! What the renderer puts on the GPU: buffers of vertices, uniforms, images and the image a view
//! draws into.

use wgpu::util::DeviceExt as _;

use super::{Renderer, Uniforms};
use crate::mesh::Mesh;

pub(super) const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// The scene's image: linear colors, stored in sRGB
pub(super) const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub(super) const SAMPLES: u32 = 4;

/// A buffer of vertices and its indices
pub(super) struct Buffers {
    pub(super) vertices: wgpu::Buffer,
    pub(super) indices: wgpu::Buffer,
    pub(super) count: u32,
}

impl Buffers {
    pub(super) fn new<V: bytemuck::Pod>(
        device: &wgpu::Device,
        vertices: &[V],
        indices: &[u32],
    ) -> Self {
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

    pub(super) fn of<V: bytemuck::Pod>(device: &wgpu::Device, mesh: &Mesh<V>) -> Self {
        Buffers::new(device, &mesh.vertices, &mesh.indices)
    }

    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, count: u32) {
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
pub(super) struct Slot {
    pub(super) buffer: wgpu::Buffer,
    pub(super) group: wgpu::BindGroup,
}

/// The image a view draws into
pub(super) struct Target {
    pub(super) size: [u32; 2],
    pub(super) color: wgpu::TextureView,
    pub(super) depth: wgpu::TextureView,
    pub(super) resolved: wgpu::TextureView,
    /// The resolved image, for the copy into the host's frame
    pub(super) copy: wgpu::BindGroup,
}

impl Renderer {
    pub(super) fn slot(&self, device: &wgpu::Device) -> Slot {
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

    /// The heights of an elevation tile, put on the GPU, bound for the terrain
    pub(super) fn heights(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        dem: &crate::terrain::Dem,
    ) -> wgpu::BindGroup {
        let view = upload_heights(device, queue, dem.size, dem.heights());
        heights_group(device, &self.heights_layout, &view)
    }

    pub(super) fn image_group(
        &self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        image_group(device, &self.image_layout, &self.sampler, view)
    }

    pub(super) fn target(&self, device: &wgpu::Device, size: [u32; 2]) -> Target {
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

/// An RGBA image on the GPU, from its levels: the image, then its mipmaps
pub(super) fn upload_image(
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

pub(super) fn image_group(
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

/// The heights of an elevation tile on the GPU, in meters, for the terrain's vertex shader: read
/// pixel by pixel, as `f32` textures aren't filtered everywhere
pub(super) fn upload_heights(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: u32,
    heights: &[f32],
) -> wgpu::TextureView {
    let extent = wgpu::Extent3d {
        width: size,
        height: size,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("flight-scene elevation"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(heights),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * size),
            rows_per_image: None,
        },
        extent,
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

pub(super) fn heights_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("flight-scene elevation"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(view),
        }],
    })
}
