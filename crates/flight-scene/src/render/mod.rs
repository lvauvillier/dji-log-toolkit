//! The scene on the GPU. Each view of a scene draws into its own image, with its own depth, in
//! [`Renderer::prepare`]; [`Renderer::paint`] then copies that image into the host's frame, in the
//! viewport the host set. The host keeps one renderer per device.

use std::collections::HashMap;

mod draw;
mod frame;
mod gpu;
mod map;
mod pipelines;
mod view;

pub use frame::{FlightLayer, Frame, LandPiece, Pose, Sky, Style, TrackShown};
pub use map::MAP_TILE;
use view::View;

/// How far the camera's picture is from its lens, in units of the models: the aircraft is two
const CAMERA_DEPTH: f32 = 1.4;
/// Frames of the host after which an image of a view nobody draws is freed
const FORGET_AFTER: u64 = 300;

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
    tint: [f32; 4],
    /// The terrain: the area of it drawn, in its texture coordinates, west, north, east, south
    clip: [f32; 4],
    /// The terrain: the area of it its texture covers, the same way
    skin: [f32; 4],
    /// The frame of what is drawn, to bend it onto the globe: its place on the world's square,
    /// the share of it a meter of the frame is, and 1 if it is bent; 0, already placed
    origin: [f32; 4],
    /// How far the view is on the globe, the sine and cosine of the latitude of its frame, and
    /// its frame's place east on the world's square
    globe: [f32; 4],
    /// The eye in the view's frame, and the Earth's radius
    eye: [f32; 4],
    /// The air around the globe: the height of its shell, how much it shows (0 without a
    /// sky), the height over which its density falls by a third; and its blue when thin
    air: [f32; 4],
    air_color: [f32; 4],
    /// A tile of land: its width in meters, how deep its skirts hang and how far out they lean,
    /// and meters of its frame for the whole world's square
    tile: [f32; 4],
    /// A tile of land: where its north-west corner is on its elevation tile and its width, in
    /// shares of the elevation tile, and the cells of its grid on a side
    dem: [f32; 4],
}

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
    /// The arcs of the obstacles around the aircraft, in their color, hidden by it where it is
    /// nearer
    tinted: wgpu::RenderPipeline,
    blit: wgpu::RenderPipeline,
    /// The sky, behind everything
    sky: wgpu::RenderPipeline,
    uniform_layout: wgpu::BindGroupLayout,
    image_layout: wgpu::BindGroupLayout,
    /// The heights of an elevation tile, for the terrain
    heights_layout: wgpu::BindGroupLayout,
    /// The heights of the land without elevation: at sea level
    sea_level: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    /// The texture of the land without imagery
    blank: wgpu::BindGroup,
    max_size: u32,
    /// Paints the tiles of the map
    map: map::MapPainter,
    views: HashMap<u64, View>,
}

impl Renderer {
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
        // Taken out of the renderer while it is drawn with it
        let mut view = self
            .views
            .remove(&id)
            .unwrap_or_else(|| View::new(self, device));
        view.last_frame = host_frame;
        // The image it has is the one of this frame: nothing to draw
        let drawn = view.target.is_some() && view.drawn.as_ref().is_some_and(|d| d.same(frame));
        if !drawn {
            view.sync(self, device, queue, encoder, frame, size);
            self.draw(&view, device, encoder, frame, size);
            view.drawn = Some(frame.clone());
        }
        self.views.insert(id, view);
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
