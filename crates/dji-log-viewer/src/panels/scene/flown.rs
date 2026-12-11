//! Where a flight is in the scene: where the aircraft took off, the frame of its track, and the
//! area around its track. Its heights are the land's, asked of the tiles of the scene.

use flight_model::{Channel, FlightLog};
use flight_scene::geo::{Area, Local, TileId};

/// Room around the track, in meters, and the smallest area
const MARGIN: f64 = 150.0;
const MIN_SIZE: f64 = 600.0;

/// Where a flight is
#[derive(Debug, Clone)]
pub(super) struct Flown {
    pub(super) area: Area,
    /// The home point where the aircraft took off; without one, its first position
    pub(super) takeoff: (f64, f64),
}

impl Flown {
    /// Where the flight is; none without a position
    pub(super) fn of(flight: &FlightLog) -> Option<Flown> {
        let positions: Vec<(f64, f64)> = flight
            .track()
            .iter()
            .map(|p| (p.latitude, p.longitude))
            .collect();
        let home = match (
            flight.series(Channel::HomeLatitude),
            flight.series(Channel::HomeLongitude),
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
        let takeoff = home.or(first).unwrap_or_else(|| area.center());
        Some(Flown { area, takeoff })
    }

    /// The frame of its track, around the takeoff
    pub(super) fn local(&self) -> Local {
        Local::new(self.takeoff.0, self.takeoff.1)
    }

    /// Half the diagonal of the area, in meters
    pub(super) fn radius(&self) -> f32 {
        let (w, h) = self.area.size();
        ((w * w + h * h).sqrt() / 2.0) as f32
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
