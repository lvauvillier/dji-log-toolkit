//! What a view of the scene draws in a frame, as its host gives it.

use std::sync::Arc;

use crate::buildings::Buildings;
use crate::camera::OrbitCamera;
use crate::geo::{Local, TileId};
use crate::land::TileTerrain;
use crate::math::Vec3;
use crate::models::AircraftColors;
use crate::tiles::{Draped, Piece};
use crate::track::Track;
use crate::vector::style::Palette;

/// The aircraft at a time: where it is and how it is turned, in radians
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// In the frame of its flight's track, its height above the sea
    pub position: Vec3,
    /// The height of the land under it, above the sea
    pub floor: f32,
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
    /// The nearby obstacles in front, on the right, behind and on the left: the color of an
    /// arc around the aircraft on that side, as part of it; none without one
    pub obstacles: [Option<[u8; 4]>; 4],
}

/// The colors and sizes of a view, in sRGB
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub background: [u8; 4],
    /// A sky behind the land, the land fading into its horizon: over the imagery, as the land
    /// seen from the air; none: the background behind it
    pub sky: Option<Sky>,
    /// The land without imagery
    pub ground: [u8; 4],
    /// A color the imagery is mixed with, by its alpha: to quiet it, so that the track stands
    /// out on it
    pub imagery_tint: [u8; 4],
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
    /// How much of that the curtain keeps, from 0 to 1: none seen from the top, as a 2D map,
    /// where it would only smear the track
    pub curtain_shown: f32,
    /// How much of the track shows, from 0 to 1: to fade it in and out
    pub track_shown: f32,
    /// Pixels on the screen for a unit of the models, whatever their distance: the aircraft is
    /// about two units wide
    pub model_pixels: f32,
    /// The aircraft's real width in meters, to draw it at its size, small far away and large
    /// near, in place of `model_pixels`: never smaller than a sixth of them, not to be lost
    pub model_meters: Option<f32>,
}

/// The colors of a sky, in sRGB: pale and hazy at the horizon, bluer up toward the zenith
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
    pub horizon: [u8; 4],
    pub zenith: [u8; 4],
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

/// A part of the land drawn: the terrain of a tile and its texture, over the tile or over one
/// of its descendants
#[derive(Debug, Clone)]
pub struct LandPiece {
    pub terrain: Arc<TileTerrain>,
    /// Imagery or a part of the map, of the terrain's tile or of a tile within it; none, the
    /// land in its color
    pub skin: Option<Draped>,
    /// The tile whose area is drawn: the terrain's, or one of its descendants
    pub clip: TileId,
}

impl LandPiece {
    /// The area drawn, in the texture coordinates of the terrain
    pub(super) fn rect(&self) -> [f32; 4] {
        Piece {
            tile: self.terrain.id,
            clip: self.clip,
        }
        .rect()
    }

    /// The area its texture covers, in the texture coordinates of the terrain: all of it, or
    /// the part of a tile within it
    pub(super) fn skin_rect(&self) -> [f32; 4] {
        match &self.skin {
            Some(skin) if skin.id().z > self.terrain.id.z => Piece {
                tile: self.terrain.id,
                clip: skin.id(),
            }
            .rect(),
            _ => [0.0, 0.0, 1.0, 1.0],
        }
    }

    fn same(&self, other: &LandPiece) -> bool {
        Arc::ptr_eq(&self.terrain, &other.terrain)
            && self.clip == other.clip
            && match (&self.skin, &other.skin) {
                (Some(a), Some(b)) => a.same(b),
                (None, None) => true,
                _ => false,
            }
    }
}

/// A flight in the scene, drawn over the map: its track, the aircraft and its home point, all
/// in the frame of its track, wherever the view is
#[derive(Debug, Clone)]
pub struct FlightLayer {
    pub track: Arc<Track>,
    pub shown: TrackShown,
    pub aircraft: Option<Pose>,
    /// The home point, on the ground
    pub home: Option<Vec3>,
}

impl FlightLayer {
    fn same(&self, other: &FlightLayer) -> bool {
        Arc::ptr_eq(&self.track, &other.track)
            && self.shown == other.shown
            && self.aircraft == other.aircraft
            && self.home == other.home
    }
}

/// What a view draws in a frame
#[derive(Debug, Clone)]
pub struct Frame {
    /// The frame the camera is in: around where it looks. The land, the buildings and the
    /// flight each have their own, placed in it.
    pub local: Local,
    /// The land as a map in a palette: its parts are the map's, and the buildings take the
    /// map's color
    pub map: Option<Palette>,
    /// The land around the camera, in parts side by side
    pub land: Vec<LandPiece>,
    /// The buildings, as they come, each set with how far it has risen: from 0, flat on the
    /// ground, to 1, at its heights
    pub buildings: Vec<(Arc<Buildings>, f32)>,
    /// The flight over the map; none: the map alone
    pub flight: Option<FlightLayer>,
    pub camera: OrbitCamera,
    /// Pixels
    pub size: [u32; 2],
    /// How far the view is from Mercator, at 0, to the globe, at 1: see [`crate::globe`]
    pub globe: f32,
    /// Meters from the camera's target where the land starts to fade into the background, and
    /// where it is gone: the horizon
    pub fog: Option<[f32; 2]>,
    pub style: Style,
}

impl Frame {
    /// Whether another frame draws the very same image
    pub(super) fn same(&self, other: &Frame) -> bool {
        self.local == other.local
            && self.map == other.map
            && self.land.len() == other.land.len()
            && self.land.iter().zip(&other.land).all(|(a, b)| a.same(b))
            && self.buildings.len() == other.buildings.len()
            && self
                .buildings
                .iter()
                .zip(&other.buildings)
                .all(|(a, b)| Arc::ptr_eq(&a.0, &b.0) && a.1 == b.1)
            && match (&self.flight, &other.flight) {
                (Some(a), Some(b)) => a.same(b),
                (None, None) => true,
                _ => false,
            }
            && self.camera == other.camera
            && self.size == other.size
            && self.globe == other.globe
            && self.fog == other.fog
            && self.style == other.style
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tiles::MapTile;

    #[test]
    fn a_texture_of_a_tile_within_the_terrain_covers_only_its_part() {
        let tile = TileId {
            z: 10,
            x: 529,
            y: 366,
        };
        let terrain = Arc::new(TileTerrain::new(tile, None, 32));
        let within = TileId {
            z: 12,
            x: 529 * 4 + 1,
            y: 366 * 4 + 2,
        };
        let map = |id: TileId| {
            Some(Draped::Map(Arc::new(MapTile {
                id,
                source: tile,
                drawing: Arc::new(Default::default()),
                palette: Palette::Dark,
                scale: 1.0,
            })))
        };
        let piece = LandPiece {
            terrain: terrain.clone(),
            skin: map(within),
            clip: within,
        };
        assert_eq!(piece.skin_rect(), [0.25, 0.5, 0.5, 0.75]);
        assert_eq!(piece.skin_rect(), piece.rect());
        // The terrain's own texture, over all of it
        let whole = LandPiece {
            terrain,
            skin: map(tile),
            clip: within,
        };
        assert_eq!(whole.skin_rect(), [0.0, 0.0, 1.0, 1.0]);
    }
}
