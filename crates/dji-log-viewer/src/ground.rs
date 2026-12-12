//! The ground under the flight: the elevation tiles under its track, fetched once per flight
//! whatever the panels shown, and the channels they give, the height above the ground and the
//! ground's height above the takeoff's. They come a moment after the flight, and never without
//! an elevation source or its tiles.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use flight_model::{Channel, Derived, FlightData, FlightLog, Series};
use flight_scene::geo::{mercator, TileId};
use flight_scene::terrain::Dem;

use crate::jobs::Jobs;
use crate::panels::map::TileServer;
use crate::panels::scene::fetch::{self, Failure, PARALLEL};

/// The zoom of the elevation tiles asked for: a few meters a pixel in tiles of 512, sharper than
/// the land is known in most places; where the server has none, the zooms under it
const ZOOM: u8 = 14;

/// The aircraft's height above the ground under it
pub const ABOVE_GROUND: Channel = Channel::Derived(Derived::HeightAboveGround);
/// The height of the ground under the aircraft above the takeoff's
pub const GROUND_HEIGHT: Channel = Channel::Derived(Derived::GroundHeight);

/// Whether a channel is the ground's, not the log's
pub fn is_ground(channel: Channel) -> bool {
    channel == ABOVE_GROUND || channel == GROUND_HEIGHT
}

type Fetched = (TileId, Result<Option<Dem>, Failure>);

pub struct Ground {
    ctx: egui::Context,
    elevation: Option<TileServer>,
    /// The flight the rest is for
    flight: Option<Arc<FlightLog>>,
    /// To ask for, and asked for without an answer yet
    queue: Vec<TileId>,
    asked: BTreeSet<TileId>,
    in_flight: usize,
    dems: HashMap<TileId, Dem>,
    fetching: Jobs<Fetched>,
    /// The ground's channels on the flight's timeline, once all its tiles came
    log: Option<Arc<FlightLog>>,
    /// No tile is left to come: the channels are made, or can't be
    done: bool,
}

impl Ground {
    pub fn new(ctx: &egui::Context, elevation: Option<TileServer>) -> Self {
        Ground {
            ctx: ctx.clone(),
            elevation,
            flight: None,
            queue: Vec::new(),
            asked: BTreeSet::new(),
            in_flight: 0,
            dems: HashMap::new(),
            fetching: Jobs::new(ctx),
            log: None,
            done: true,
        }
    }

    /// Whether tiles are still to come
    pub fn is_loading(&self) -> bool {
        !self.done
    }

    /// The ground's channels, once known
    pub fn log(&self) -> Option<&Arc<FlightLog>> {
        self.log.as_ref()
    }

    /// Follows the open flight: asks for the tiles under a new one, takes those that came, and
    /// makes the channels once none is left to come
    pub fn update(&mut self, flight: Option<&Arc<FlightLog>>) {
        let same = match (flight, &self.flight) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.start(flight);
        }
        for ended in self.fetching.poll() {
            self.in_flight -= 1;
            // A job that panics ends as a failed tile: `spawn_or` below
            let Ok((id, result)) = ended else { continue };
            match result {
                Ok(Some(dem)) => {
                    self.dems.insert(id, dem);
                }
                // The server has none there: the one over it, coarser
                Err(Failure::Missing) => {
                    if let Some(parent) = id.parent() {
                        self.ask(parent);
                    }
                }
                // Not an image, or the request failed: no heights there
                Ok(None) | Err(Failure::Failed(_)) => {}
            }
        }
        self.send();
        if !self.done && self.in_flight == 0 && self.queue.is_empty() {
            self.done = true;
            self.log = self
                .flight
                .as_deref()
                .and_then(|f| self.channels(f))
                .map(Arc::new);
        }
    }

    fn start(&mut self, flight: Option<&Arc<FlightLog>>) {
        // The answers for the flight before are dropped as they come
        self.fetching = Jobs::new(&self.ctx);
        self.in_flight = 0;
        self.queue.clear();
        self.asked.clear();
        self.dems.clear();
        self.log = None;
        self.done = false;
        self.flight = flight.cloned();
        let (Some(flight), Some(server)) = (flight, &self.elevation) else {
            return;
        };
        let zoom = ZOOM.min(server.max_zoom);
        let under: BTreeSet<TileId> = takeoff(flight)
            .into_iter()
            .chain(positions(flight).map(|(_, p)| p))
            .map(|(lat, lon)| tile_at(lat, lon, zoom))
            .collect();
        for id in under {
            self.ask(id);
        }
    }

    fn ask(&mut self, id: TileId) {
        if self.asked.insert(id) {
            self.queue.push(id);
        }
    }

    /// Asks for the tiles queued, a few at a time
    fn send(&mut self) {
        let Some(server) = &self.elevation else {
            self.queue.clear();
            return;
        };
        while self.in_flight < PARALLEL {
            let Some(id) = self.queue.pop() else { break };
            let url = server.tile_url(id.z, id.x, id.y);
            self.in_flight += 1;
            self.fetching.spawn_or(
                async move {
                    let fetched = fetch::get(url).await;
                    (id, fetched.map(|bytes| Dem::decode(id, &bytes)))
                },
                move |message| (id, Err(Failure::Failed(message))),
            );
        }
    }

    /// Meters above the sea at a place, from the sharpest tile there that came
    fn height(&self, lat: f64, lon: f64) -> Option<f32> {
        (0..=ZOOM).rev().find_map(|z| {
            let dem = self.dems.get(&tile_at(lat, lon, z))?;
            Some(dem.height_at(lat, lon))
        })
    }

    /// The ground's channels of a flight, from the tiles that came; none without the takeoff's
    /// ground
    fn channels(&self, flight: &FlightLog) -> Option<FlightLog> {
        let (lat, lon) = takeoff(flight)?;
        let base = self.height(lat, lon)?;
        let frames = flight.timeline.len();
        let mut ground = vec![f32::NAN; frames];
        let mut above = vec![f32::NAN; frames];
        let height = flight.series(Channel::HeightAboveTakeoff);
        for (i, (lat, lon)) in positions(flight) {
            let Some(here) = self.height(lat, lon) else {
                continue;
            };
            ground[i] = here - base;
            if let Some(height) = height {
                above[i] = height.get(i) as f32 - ground[i];
            }
        }
        let series = [
            (GROUND_HEIGHT, Series::F32(ground)),
            (ABOVE_GROUND, Series::F32(above)),
        ];
        Some(FlightLog::new(FlightData {
            timeline: flight.timeline.clone(),
            series: series.into_iter().collect(),
            ..FlightData::default()
        }))
    }
}

/// The frames with a position, by their index
fn positions(flight: &FlightLog) -> impl Iterator<Item = (usize, (f64, f64))> + '_ {
    let lat = flight.series(Channel::Latitude);
    let lon = flight.series(Channel::Longitude);
    let frames = lat.zip(lon).map_or(0, |(a, b)| a.len().min(b.len()));
    (0..frames).filter_map(move |i| {
        let (lat, lon) = (lat?.get(i), lon?.get(i));
        (lat.is_finite() && lon.is_finite()).then_some((i, (lat, lon)))
    })
}

/// Where the height above takeoff starts from: the home point, else the first position, as the
/// map places the track
fn takeoff(flight: &FlightLog) -> Option<(f64, f64)> {
    let home = match (
        flight.series(Channel::HomeLatitude),
        flight.series(Channel::HomeLongitude),
    ) {
        (Some(lat), Some(lon)) => (0..lat.len().min(lon.len()))
            .map(|i| (lat.get(i), lon.get(i)))
            .find(|(lat, lon)| lat.is_finite() && lon.is_finite()),
        _ => None,
    };
    home.or_else(|| positions(flight).next().map(|(_, p)| p))
}

/// The tile of a zoom a place is on
fn tile_at(lat: f64, lon: f64, z: u8) -> TileId {
    let (x, y) = mercator(lat, lon);
    let n = f64::from(1u32 << z);
    let last = (1u32 << z) - 1;
    TileId {
        z,
        x: ((x * n).floor().max(0.0) as u32).min(last),
        y: ((y * n).floor().max(0.0) as u32).min(last),
    }
}

/// The flight's channels and those of its ground, once known, read alike
#[derive(Clone, Copy)]
pub struct Channels<'a> {
    pub flight: &'a FlightLog,
    pub ground: Option<&'a FlightLog>,
}

impl<'a> Channels<'a> {
    fn log(&self, channel: Channel) -> Option<&'a FlightLog> {
        if is_ground(channel) {
            self.ground
        } else {
            Some(self.flight)
        }
    }

    pub fn series(&self, channel: Channel) -> Option<&'a Series> {
        self.log(channel)?.series(channel)
    }

    pub fn value_at(&self, channel: Channel, t: f64) -> Option<f64> {
        self.log(channel)?.value_at(channel, t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_on_the_tile_that_covers_it() {
        // Paris at zoom 14
        assert_eq!(
            tile_at(48.8566, 2.3522, 14),
            TileId {
                z: 14,
                x: 8299,
                y: 5636
            }
        );
        // The edges of the world stay on it
        assert_eq!(tile_at(89.9, 180.0, 2), TileId { z: 2, x: 3, y: 0 });
        assert_eq!(tile_at(-89.9, -180.0, 2), TileId { z: 2, x: 0, y: 3 });
    }
}
