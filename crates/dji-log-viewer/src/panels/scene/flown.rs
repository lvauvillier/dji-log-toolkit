//! A flight in the scene, as a layer over the map: where it took off, its track on the land,
//! the aircraft and the home point at a time. Built from the flight and the land alone, in the
//! frame of its track, wherever the view is; its heights are the land's, asked of the tiles of
//! the scene.

use std::sync::Arc;

use flight_model::{Channel, FlightLog};
use flight_scene::geo::{mercator, Area, Local, TileId};
use flight_scene::math::Vec3;
use flight_scene::{PathPoint, Pose, Track};

use super::look;
use super::store::{Store, ALONG_ZOOM};
use crate::panels::map::TileServer;

/// Room around the track, in meters, and the smallest area
const MARGIN: f64 = 150.0;
const MIN_SIZE: f64 = 600.0;

/// A flight in the scene
pub(super) struct Flown {
    pub(super) log: Arc<FlightLog>,
    pub(super) area: Area,
    /// The home point where the aircraft took off; without one, its first position
    takeoff_at: (f64, f64),
    /// The takeoff's height above the sea, once the land there came: the flight is drawn from
    /// then, placed once, so that it doesn't jump
    takeoff: Option<f32>,
    /// The tiles of land kept along the track, for the key of the track they are under
    along: (u64, Vec<TileId>),
    /// The track on the land, for the key of its path and the revision of the land it was
    /// placed on, with the box of the world it covers
    track: Option<Built>,
}

/// A track placed on the land
struct Built {
    key: u64,
    revision: u64,
    /// West, north, east, south, in the world's coordinates
    area: [f64; 4],
    track: Arc<Track>,
}

impl Flown {
    /// The flight in the scene; none without a position
    pub(super) fn of(log: &Arc<FlightLog>) -> Option<Flown> {
        let positions: Vec<(f64, f64)> = log
            .track()
            .iter()
            .map(|p| (p.latitude, p.longitude))
            .collect();
        let home = match (
            log.series(Channel::HomeLatitude),
            log.series(Channel::HomeLongitude),
        ) {
            (Some(lat), Some(lon)) => (0..lat.len().min(lon.len()))
                .map(|i| (lat.get(i), lon.get(i)))
                .find(|(lat, lon)| lat.is_finite() && lon.is_finite()),
            _ => None,
        };
        let first = positions
            .iter()
            .copied()
            .find(|(lat, lon)| lat.is_finite() && lon.is_finite());
        let area = Area::around(positions, MARGIN, MIN_SIZE)?;
        let takeoff_at = home.or(first).unwrap_or_else(|| area.center());
        Some(Flown {
            log: log.clone(),
            area,
            takeoff_at,
            takeoff: None,
            along: (0, Vec::new()),
            track: None,
        })
    }

    /// The frame of its track, around the takeoff
    pub(super) fn local(&self) -> Local {
        Local::new(self.takeoff_at.0, self.takeoff_at.1)
    }

    /// Half the diagonal of the area, in meters
    pub(super) fn radius(&self) -> f32 {
        let (w, h) = self.area.size();
        ((w * w + h * h).sqrt() / 2.0) as f32
    }

    /// The takeoff's height above the sea, once its land came
    pub(super) fn takeoff(&self) -> Option<f32> {
        self.takeoff
    }

    /// Keeps the land along its track, the takeoff's first, and takes the takeoff's height
    /// once it came; whether it came now
    pub(super) fn keep_land(
        &mut self,
        store: &mut Store,
        elevation: Option<&TileServer>,
        path_key: u64,
        path: &dyn Fn() -> Vec<PathPoint>,
    ) -> bool {
        let takeoff = mercator(self.takeoff_at.0, self.takeoff_at.1);
        if self.along.0 != path_key || self.along.1.is_empty() {
            let points = path();
            let world = std::iter::once([takeoff.0, takeoff.1]).chain(
                points
                    .iter()
                    .filter(|p| p.lat.is_finite() && p.lon.is_finite())
                    .map(|p| {
                        let (x, y) = mercator(p.lat, p.lon);
                        [x, y]
                    }),
            );
            self.along = (path_key, tiles_under(world, ALONG_ZOOM));
        }
        store.keep_along(&self.along.1, elevation);
        if self.takeoff.is_some() {
            return false;
        }
        self.takeoff = store.land_along([takeoff.0, takeoff.1]);
        self.takeoff.is_some()
    }

    /// The height of the land at a place of the world, as drawn; until it came, the takeoff's,
    /// a guess for what stands on it out of the view
    fn ground_at(&self, store: &Store, world: [f64; 2]) -> f32 {
        store
            .land_at(world)
            .unwrap_or(self.takeoff.unwrap_or_default())
    }

    /// Its track on the land, placed again as the land drawn changes; empty until the
    /// takeoff's height is known
    pub(super) fn track(
        &mut self,
        store: &Store,
        path_key: u64,
        path: &dyn Fn() -> Vec<PathPoint>,
    ) -> Arc<Track> {
        let key = path_key ^ u64::from(self.takeoff.is_some());
        let revision = store.revision();
        // The land drawn changes as the view moves: the track is placed again only when it
        // does under it
        if let Some(built) = &mut self.track {
            if built.key == key && !store.changed_since(built.revision, built.area) {
                built.revision = revision;
                return built.track.clone();
            }
        }
        let path = path();
        let area = path.iter().fold(
            [f64::MAX, f64::MAX, f64::MIN, f64::MIN],
            |[west, north, east, south], point| {
                let (x, y) = mercator(point.lat, point.lon);
                [west.min(x), north.min(y), east.max(x), south.max(y)]
            },
        );
        let track = Arc::new(match self.takeoff {
            Some(height) => Track::new(self.local(), height, &path, &|lat, lon| {
                let (x, y) = mercator(lat, lon);
                self.ground_at(store, [x, y])
            }),
            None => Track {
                origin: self.local(),
                points: Vec::new(),
            },
        });
        self.track = Some(Built {
            key,
            revision,
            area,
            track: track.clone(),
        });
        track
    }

    /// The aircraft at a time, in the frame of its track, once it is placed on the land
    pub(super) fn pose(&self, store: &Store, track: &Track, t: f64) -> Option<Pose> {
        let height = self.takeoff?;
        let land = |world: [f64; 2]| self.ground_at(store, world);
        look::pose_at(track, height, &land, &self.log, t)
    }

    /// The home point at a time, on the land, in the frame of its track
    pub(super) fn home(&self, store: &Store, track: &Track, t: f64) -> Option<Vec3> {
        self.takeoff?;
        let land = |world: [f64; 2]| self.ground_at(store, world);
        look::home_at(&track.origin, &land, &self.log, t)
    }
}

/// The tiles of a zoom under the points, each once, in their order
pub(super) fn tiles_under(points: impl IntoIterator<Item = [f64; 2]>, z: u8) -> Vec<TileId> {
    let n = f64::from(1u32 << z);
    let last = (1u32 << z) - 1;
    let index = |v: f64| ((v * n).floor().max(0.0) as u32).min(last);
    let mut seen = std::collections::HashSet::new();
    points
        .into_iter()
        .map(|[x, y]| TileId {
            z,
            x: index(x),
            y: index(y),
        })
        .filter(|id| seen.insert(*id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tiles_under_points_come_once_each_in_their_order() {
        let tiles = tiles_under([[0.1, 0.1], [0.9, 0.1], [0.12, 0.13], [1.0, 1.0]], 1);
        assert_eq!(
            tiles,
            [
                TileId { z: 1, x: 0, y: 0 },
                TileId { z: 1, x: 1, y: 0 },
                TileId { z: 1, x: 1, y: 1 },
            ]
        );
    }
}
