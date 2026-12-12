//! What a view draws, on the GPU: kept between frames, and made again only for what changed.

use std::sync::Arc;

use super::frame::{Frame, TrackShown};
use super::gpu::{upload_image, Buffers, Slot, Target};
use super::{Renderer, CAMERA_DEPTH};
use crate::buildings::Buildings;
use crate::land;
use crate::mesh;
use crate::models::{self, AircraftColors};
use crate::terrain::Dem;
use crate::tiles::{Draped, ImageTile};
use crate::track::Track;

/// The heights of an elevation tile on the GPU
pub(super) struct DemGpu {
    pub(super) of: Arc<Dem>,
    pub(super) heights: wgpu::BindGroup,
}

/// The grid all the tiles of land share, by its cells on a side and its caps over the north and
/// south poles
pub(super) type GridKey = (usize, bool, bool);

/// The texture of a tile on the GPU: imagery, or a part of the map painted into its image
pub(super) struct SkinGpu {
    pub(super) of: Draped,
    pub(super) image: wgpu::BindGroup,
}

/// A set of buildings on the GPU, with its own uniforms: how far it has risen
pub(super) struct BuildingsGpu {
    pub(super) of: Arc<Buildings>,
    pub(super) mesh: Buffers,
    pub(super) slot: Slot,
}

pub(super) struct TrackGpu {
    pub(super) of: Arc<Track>,
    pub(super) line: Buffers,
    pub(super) curtain: Buffers,
}

impl TrackGpu {
    pub(super) fn new(device: &wgpu::Device, track: Arc<Track>, curtain: f32) -> Self {
        let segments = track.points.len().saturating_sub(1);
        TrackGpu {
            line: Buffers::new(
                device,
                &track.line_vertices(),
                &mesh::quad_indices(segments),
            ),
            curtain: Buffers::new(
                device,
                &track.curtain_vertices(curtain),
                &mesh::ring_indices(segments),
            ),
            of: track,
        }
    }
}

/// The trail of a view, rebuilt as the time moves: the track it is cut from, and its times
pub(super) struct TrailGpu {
    pub(super) key: (usize, u64, u64),
    pub(super) gpu: TrackGpu,
}

pub(super) struct Models {
    pub(super) colors: (AircraftColors, [u8; 4], [u8; 4], [u8; 4]),
    pub(super) aircraft: Buffers,
    pub(super) camera: Buffers,
    pub(super) home: Buffers,
    pub(super) stem: Buffers,
    pub(super) arc: Buffers,
}

/// What a view draws, kept between frames
pub(super) struct View {
    pub(super) last_frame: u64,
    /// The grids of the land, made once each
    pub(super) grids: Vec<(GridKey, Buffers)>,
    /// The heights and textures of the frame's land, in no order
    pub(super) dems: Vec<DemGpu>,
    pub(super) skins: Vec<SkinGpu>,
    /// The uniforms of each part of the land, as many as the most it had
    pub(super) pieces: Vec<Slot>,
    pub(super) buildings: Vec<BuildingsGpu>,
    pub(super) track: Option<TrackGpu>,
    pub(super) trail: Option<TrailGpu>,
    pub(super) models: Option<Models>,
    pub(super) target: Option<Target>,
    pub(super) slots: Slots,
    /// The frame its image shows
    pub(super) drawn: Option<Frame>,
}

/// One uniform slot per draw
pub(super) struct Slots {
    pub(super) casing: Slot,
    pub(super) line: Slot,
    pub(super) curtain: Slot,
    pub(super) aircraft: Slot,
    pub(super) camera: Slot,
    pub(super) home: Slot,
    pub(super) stem: Slot,
    pub(super) hidden: Slot,
    pub(super) sky: Slot,
    /// The arcs of the obstacles, in front, on the right, behind and on the left
    pub(super) obstacles: [Slot; 4],
}

impl Renderer {
    pub(super) fn upload_image_tile(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tile: &ImageTile,
    ) -> wgpu::TextureView {
        let levels: Vec<(u32, u32, &[u8])> =
            std::iter::once((tile.size, tile.size, tile.rgba.as_slice()))
                .chain(tile.mips.iter().map(|(w, h, d)| (*w, *h, d.as_slice())))
                .collect();
        upload_image(device, queue, &levels)
    }

    pub(super) fn slots(&self, device: &wgpu::Device) -> Slots {
        let slot = || self.slot(device);
        Slots {
            casing: slot(),
            line: slot(),
            curtain: slot(),
            aircraft: slot(),
            camera: slot(),
            home: slot(),
            stem: slot(),
            hidden: slot(),
            sky: slot(),
            obstacles: [slot(), slot(), slot(), slot()],
        }
    }
}

impl View {
    pub(super) fn new(renderer: &Renderer, device: &wgpu::Device) -> View {
        View {
            last_frame: 0,
            grids: Vec::new(),
            dems: Vec::new(),
            skins: Vec::new(),
            pieces: Vec::new(),
            buildings: Vec::new(),
            track: None,
            trail: None,
            models: None,
            target: None,
            slots: renderer.slots(device),
            drawn: None,
        }
    }

    /// Puts on the GPU what the frame draws and the view doesn't have yet, and drops what the
    /// frame draws no more
    pub(super) fn sync(
        &mut self,
        renderer: &Renderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Frame,
        size: [u32; 2],
    ) {
        // Each grid made once; each elevation, texture and set of buildings sent once, kept
        // while the frames have it
        for piece in &frame.land {
            let (north, south) = piece.terrain.caps();
            let key = (piece.terrain.cells, north, south);
            if !self.grids.iter().any(|(k, _)| *k == key) {
                let grid = Buffers::of(device, &land::grid(key.0, key.1, key.2));
                self.grids.push((key, grid));
            }
        }
        let mut old = std::mem::take(&mut self.dems);
        for dem in frame
            .land
            .iter()
            .filter_map(|piece| piece.terrain.dem.as_ref())
        {
            if self.dems.iter().any(|d| Arc::ptr_eq(&d.of, dem)) {
                continue;
            }
            let gpu = match old.iter().position(|d| Arc::ptr_eq(&d.of, dem)) {
                Some(i) => old.swap_remove(i),
                None => DemGpu {
                    of: dem.clone(),
                    heights: renderer.heights(device, queue, dem),
                },
            };
            self.dems.push(gpu);
        }
        let mut old = std::mem::take(&mut self.skins);
        for skin in frame.land.iter().filter_map(|piece| piece.skin.as_ref()) {
            if self.skins.iter().any(|s| s.of.same(skin)) {
                continue;
            }
            if let Some(i) = old.iter().position(|s| s.of.same(skin)) {
                self.skins.push(old.swap_remove(i));
                continue;
            }
            let image = match skin {
                Draped::Image(image) if image.size > renderer.max_size => continue,
                Draped::Image(image) => renderer.upload_image_tile(device, queue, image),
                Draped::Map(map) => renderer.map.paint(
                    device,
                    encoder,
                    &renderer.image_layout,
                    &renderer.sampler,
                    map,
                ),
            };
            self.skins.push(SkinGpu {
                of: skin.clone(),
                image: renderer.image_group(device, &image),
            });
        }
        while self.pieces.len() < frame.land.len() {
            self.pieces.push(renderer.slot(device));
        }
        let mut old = std::mem::take(&mut self.buildings);
        self.buildings = frame
            .buildings
            .iter()
            .map(
                |(buildings, _)| match old.iter().position(|b| Arc::ptr_eq(&b.of, buildings)) {
                    Some(i) => old.swap_remove(i),
                    None => BuildingsGpu {
                        of: buildings.clone(),
                        mesh: Buffers::of(device, &buildings.mesh),
                        slot: renderer.slot(device),
                    },
                },
            )
            .collect();
        if !self.target.as_ref().is_some_and(|t| t.size == size) {
            self.target = Some(renderer.target(device, size));
        }
        match &frame.flight {
            Some(flight) => {
                if !self
                    .track
                    .as_ref()
                    .is_some_and(|t| Arc::ptr_eq(&t.of, &flight.track))
                {
                    self.track = Some(TrackGpu::new(
                        device,
                        flight.track.clone(),
                        frame.style.curtain,
                    ));
                }
                if let TrackShown::Trail { now, seconds } = flight.shown {
                    let key = (
                        Arc::as_ptr(&flight.track) as usize,
                        now.to_bits(),
                        seconds.to_bits(),
                    );
                    if !self.trail.as_ref().is_some_and(|t| t.key == key) {
                        let trail = Arc::new(flight.track.trail(now, seconds));
                        self.trail = Some(TrailGpu {
                            key,
                            gpu: TrackGpu::new(device, trail, frame.style.curtain),
                        });
                    }
                }
            }
            None => {
                self.track = None;
                self.trail = None;
            }
        }
        let style = &frame.style;
        let colors = (style.aircraft, style.camera, style.home, style.stem);
        if !self.models.as_ref().is_some_and(|m| m.colors == colors) {
            self.models = Some(Models {
                colors,
                aircraft: Buffers::of(device, &models::aircraft_mesh(style.aircraft)),
                camera: Buffers::of(device, &models::camera_mesh(style.camera, CAMERA_DEPTH)),
                home: Buffers::of(device, &models::home_mesh(style.home)),
                stem: Buffers::of(device, &models::stem_mesh(style.stem)),
                arc: Buffers::of(device, &models::arc_mesh()),
            });
        }
    }
}
