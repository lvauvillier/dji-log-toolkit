//! The ground of a flight's area, fetched once per flight off the UI thread: the heights the
//! track and the aircraft stand on, and the frame the scene is measured in.

use flight_model::{Channel, FlightLog};
use flight_scene::geo::Area;
use flight_scene::terrain::{ElevationTiles, Heightmap};
use flight_scene::Ground;

use super::fetch::fetch;
use crate::panels::map::TileServer;

/// Pixels of elevation across the area, at most
const ELEVATION_PIXELS: f64 = 512.0;
/// Points of the terrain's grid on its longer side
const GRID: usize = 256;
/// Room around the track, in meters, and the smallest area
const MARGIN: f64 = 150.0;
const MIN_SIZE: f64 = 600.0;
/// Lower zooms tried when tiles are missing at the first one
const FALLBACKS: u8 = 6;

/// The ground of the flight's area, from its elevation
pub(super) fn load(
    flight: &FlightLog,
    elevation: Option<TileServer>,
) -> impl std::future::Future<Output = Result<Ground, String>> {
    let positions: Vec<(f64, f64)> = flight
        .track()
        .iter()
        .map(|p| (p.latitude, p.longitude))
        .collect();
    // The home point is where the aircraft took off; without one, its first position
    let home = match (
        flight.series(Channel::HomeLatitude),
        flight.series(Channel::HomeLongitude),
    ) {
        (Some(lat), Some(lon)) => (0..lat.len().min(lon.len()))
            .map(|i| (lat.get(i), lon.get(i)))
            .find(|(lat, lon)| lat.is_finite() && lon.is_finite()),
        _ => None,
    };
    let takeoff = home.or_else(|| positions.first().copied());
    async move {
        let area = Area::around(positions, MARGIN, MIN_SIZE)
            .ok_or_else(|| "the log has no position".to_owned())?;
        let takeoff = takeoff.unwrap_or_else(|| area.center());
        let heightmap = match &elevation {
            Some(server) => heights(area, server).await,
            None => None,
        };
        let heightmap = heightmap.unwrap_or_else(|| Heightmap::flat(area, GRID));
        Ok(Ground::new(area, heightmap, takeoff))
    }
}

/// The heights of the area, from the highest zoom whose tiles are all there
async fn heights(area: Area, server: &TileServer) -> Option<Heightmap> {
    elevation_tiles(area, server, ELEVATION_PIXELS)
        .await
        .map(|tiles| Heightmap::sample(&tiles, area, GRID))
}

/// The elevation tiles of the area, at most `pixels` across, from the highest zoom whose tiles
/// are all there
async fn elevation_tiles(area: Area, server: &TileServer, pixels: f64) -> Option<ElevationTiles> {
    let first = area.zoom_for(pixels, f64::from(server.tile_size), server.max_zoom);
    let mut best: Option<ElevationTiles> = None;
    for z in (first.saturating_sub(FALLBACKS)..=first).rev() {
        let mut tiles = ElevationTiles::new(z);
        let mut complete = true;
        for (id, bytes) in fetch(area.tiles(z), &server.url).await {
            if !bytes.is_ok_and(|bytes| tiles.add(id, &bytes).is_ok()) {
                complete = false;
            }
        }
        if complete {
            best = Some(tiles);
            break;
        }
        if best.is_none() && !tiles.is_empty() {
            best = Some(tiles);
        }
    }
    best
}
