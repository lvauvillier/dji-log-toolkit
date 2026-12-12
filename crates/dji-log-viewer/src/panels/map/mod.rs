//! The map: the flight's land in aerial imagery, the track colored by a channel, the home
//! point and the aircraft at the playhead, all drawn by the 3D scene.
//! In 2D, its camera looks straight down, north up; in 3D, it tilts and turns. A click on the
//! track moves the playhead.

use std::sync::Arc;

use egui::{Color32, Rect, Ui};
use flight_model::{Channel, EventKind, FlightLog};
pub use flight_scene::vector::schema::Schema;
use flight_session::{Call, Session};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::scene::{self, SceneView};

mod chrome;
mod hud;
use crate::theme;
use crate::units::Units;

/// Seconds of the Gaussian that smooths the track: the noise of the position, a meter or so
/// back and forth, goes away, and the turns stay
const SMOOTHING: f64 = 0.6;

/// What the track is colored by
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorBy {
    #[default]
    Speed,
    Height,
    /// The distance flown since the start
    Distance,
    /// The time since the start, from the first color to the last
    Time,
    /// While the camera records, in red, the rest in gray
    Video,
}

impl ColorBy {
    const ALL: [ColorBy; 5] = [
        ColorBy::Speed,
        ColorBy::Height,
        ColorBy::Distance,
        ColorBy::Time,
        ColorBy::Video,
    ];

    fn label(self) -> &'static str {
        match self {
            ColorBy::Speed => "Speed",
            ColorBy::Height => "Height",
            ColorBy::Distance => "Distance",
            ColorBy::Time => "Time",
            ColorBy::Video => "Video",
        }
    }

    /// The channels to read, the first one the flight has
    fn channels(self) -> &'static [Channel] {
        match self {
            ColorBy::Speed => &[Channel::HorizontalSpeed],
            ColorBy::Height => &[Channel::HeightAboveTakeoff, Channel::AltitudeMsl],
            ColorBy::Distance => &[Channel::DistanceTraveled],
            ColorBy::Time | ColorBy::Video => &[],
        }
    }

    /// Whether it shows something of the flight: the videos only where it recorded some
    fn offered(self, flight: &FlightLog) -> bool {
        self != ColorBy::Video || !recordings(flight).is_empty()
    }

    /// The choices that show something of the flight
    fn offered_for(flight: Option<&FlightLog>) -> Vec<ColorBy> {
        ColorBy::ALL
            .into_iter()
            .filter(|c| flight.is_none_or(|f| c.offered(f)))
            .collect()
    }
}

/// The times the camera recorded, from the starts and stops of the videos: one started before
/// the log from its start, one not stopped to its end
fn recordings(flight: &FlightLog) -> Vec<std::ops::Range<f64>> {
    let first = flight.timeline.t.first().copied().unwrap_or(0.0);
    let last = flight.timeline.t.last().copied().unwrap_or(first);
    let mut spans = Vec::new();
    let mut start = None;
    for event in &flight.events {
        match event.kind {
            EventKind::VideoStart => start = start.or(Some(event.t)),
            EventKind::VideoStop => spans.push(start.take().unwrap_or(first)..event.t),
            _ => {}
        }
    }
    if let Some(start) = start {
        spans.push(start..last);
    }
    spans
}

/// How the 3D map's camera moves with the aircraft
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MapCamera {
    /// Where the user puts it
    #[default]
    Free,
    /// Around the aircraft, wherever it goes, turning with its heading in 3D: the user still
    /// turns, tilts and zooms around it
    Follow,
    /// In the aircraft's place, looking where its camera looks: a drag looks around, back once
    /// let go
    Fpv,
    /// On the ground by the takeoff, where the pilot stands, looking at the aircraft: a drag
    /// looks around, back to the aircraft once let go
    Pilot,
}

impl MapCamera {
    pub const ALL: [MapCamera; 4] = [
        MapCamera::Free,
        MapCamera::Follow,
        MapCamera::Fpv,
        MapCamera::Pilot,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MapCamera::Free => "Free camera",
            MapCamera::Follow => "Follow",
            MapCamera::Fpv => "FPV",
            MapCamera::Pilot => "Pilot",
        }
    }

    /// Its name in the commands
    pub fn name(self) -> &'static str {
        match self {
            MapCamera::Free => "free",
            MapCamera::Follow => "follow",
            MapCamera::Fpv => "fpv",
            MapCamera::Pilot => "pilot",
        }
    }

    /// Seen from someone's eyes, the aircraft's or the pilot's: a drag looks around from there,
    /// and there is no 2D
    pub fn from_eyes(self) -> bool {
        matches!(self, MapCamera::Fpv | MapCamera::Pilot)
    }

    pub fn from_name(name: &str) -> Option<MapCamera> {
        MapCamera::ALL
            .into_iter()
            .find(|camera| camera.name() == name)
    }
}

/// What the land is painted with
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Basemap {
    /// Aerial imagery
    #[default]
    Satellite,
    /// A map of roads, water and land, painted from the vector tiles
    Map,
}

impl Basemap {
    const ALL: [Basemap; 2] = [Basemap::Satellite, Basemap::Map];

    fn label(self) -> &'static str {
        match self {
            Basemap::Satellite => "Satellite",
            Basemap::Map => "Map",
        }
    }
}

/// A server of map tiles, and the credit its terms ask for
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileServer {
    /// With `{z}`, `{x}` and `{y}` in it
    pub url: String,
    pub credit: String,
    #[serde(default)]
    pub credit_url: String,
    #[serde(default = "TileServer::default_size")]
    pub tile_size: u32,
    #[serde(default = "TileServer::default_zoom")]
    pub max_zoom: u8,
    /// For vector tiles: the schema of their layers
    #[serde(default, with = "SchemaName")]
    pub schema: Schema,
}

/// A schema of vector tiles, by its name: `openmaptiles` or `mapbox_streets`
#[derive(Serialize, Deserialize)]
#[serde(remote = "Schema", rename_all = "snake_case")]
enum SchemaName {
    #[serde(rename = "openmaptiles")]
    OpenMapTiles,
    MapboxStreets,
}

impl TileServer {
    fn default_size() -> u32 {
        256
    }

    fn default_zoom() -> u8 {
        19
    }

    /// A server of 256 pixel tiles up to zoom 19, the most common
    pub fn new(url: impl Into<String>, credit: impl Into<String>) -> Self {
        TileServer {
            url: url.into(),
            credit: credit.into(),
            credit_url: String::new(),
            tile_size: Self::default_size(),
            max_zoom: Self::default_zoom(),
            schema: Schema::default(),
        }
    }

    /// Vector tiles of OpenMapTiles' schema, by OpenFreeMap
    pub fn open_free_map() -> Self {
        TileServer {
            url: "https://tiles.openfreemap.org/planet/20251217_001001_pt/{z}/{x}/{y}.pbf".into(),
            credit: "OpenFreeMap © OpenMapTiles Data from OpenStreetMap".into(),
            credit_url: "https://openfreemap.org".into(),
            tile_size: 512,
            max_zoom: 14,
            schema: Schema::OpenMapTiles,
        }
    }

    /// Vector tiles of Mapbox Streets v8, with the public token of the user's Mapbox account:
    /// all the buildings from zoom 16, with those of Microsoft's footprints where OpenStreetMap
    /// has none
    pub fn mapbox_streets(token: &str) -> Self {
        TileServer {
            url: format!(
                "https://api.mapbox.com/v4/mapbox.mapbox-streets-v8/{{z}}/{{x}}/{{y}}.mvt?access_token={token}"
            ),
            credit: "© Mapbox © OpenStreetMap".into(),
            credit_url: "https://www.mapbox.com/about/maps/".into(),
            tile_size: 512,
            max_zoom: 16,
            schema: Schema::MapboxStreets,
        }
    }

    /// Elevation in Terrarium's encoding, by Mapterhorn
    pub fn mapterhorn() -> Self {
        TileServer {
            url: "https://tiles.mapterhorn.com/{z}/{x}/{y}.webp".into(),
            credit: "Mapterhorn".into(),
            credit_url: "https://mapterhorn.com/attribution".into(),
            tile_size: 512,
            // Only some places, the Alps for example; where a tile is missing, a lower zoom
            // level's is drawn instead
            max_zoom: 17,
            schema: Schema::default(),
        }
    }

    /// Esri's World Imagery, free to use with its credit
    pub fn esri_world_imagery() -> Self {
        TileServer {
            // Rows before columns. Where it has no image, a 404 rather than its grey tile that
            // says "Map data not yet available": the tile of a lower zoom is drawn there instead
            url: "https://services.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}?blankTile=false".into(),
            credit: "Esri, Maxar, Earthstar Geographics, and the GIS User Community".into(),
            credit_url: "https://www.esri.com/en-us/legal/terms/full-master-agreement".into(),
            tile_size: 256,
            max_zoom: 19,
            schema: Schema::default(),
        }
    }

    /// Mapbox Satellite, with the public token of the user's Mapbox account: 512 pixel tiles up
    /// to zoom 22, their requests counted on that account
    pub fn mapbox_satellite(token: &str) -> Self {
        TileServer {
            url: format!(
                "https://api.mapbox.com/v4/mapbox.satellite/{{z}}/{{x}}/{{y}}@2x.jpg90?access_token={token}"
            ),
            credit: "© Mapbox © Maxar".into(),
            credit_url: "https://www.mapbox.com/about/maps/".into(),
            tile_size: 512,
            max_zoom: 22,
            schema: Schema::default(),
        }
    }

    /// The address of a tile
    pub fn tile_url(&self, z: u8, x: u32, y: u32) -> String {
        self.url
            .replace("{z}", &z.to_string())
            .replace("{x}", &x.to_string())
            .replace("{y}", &y.to_string())
    }
}

/// Where the map's tiles come from. A source left out leaves out what it gives: the imagery
/// leaves the land in a plain color, the elevation leaves it flat, the vector tiles leave out the
/// buildings. Without any, the map draws the track alone and makes no request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapSources {
    /// Aerial imagery, draped on the land
    pub imagery: Option<TileServer>,
    /// Elevation in Terrarium's encoding, for the relief
    pub elevation: Option<TileServer>,
    /// Vector tiles, for the map and the buildings: of OpenMapTiles' schema or Mapbox Streets'
    pub vector: Option<TileServer>,
}

impl Default for MapSources {
    fn default() -> Self {
        MapSources {
            imagery: Some(TileServer::esri_world_imagery()),
            elevation: Some(TileServer::mapterhorn()),
            vector: Some(TileServer::open_free_map()),
        }
    }
}

impl MapSources {
    /// No tile, and no request
    pub fn none() -> Self {
        MapSources {
            imagery: None,
            elevation: None,
            vector: None,
        }
    }
}

/// How much of the track the map draws
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Shown {
    #[default]
    Full,
    /// The part flown up to the playhead
    Flown,
    /// The last seconds up to the playhead, fading out
    Trail,
    None,
}

impl Shown {
    const ALL: [Shown; 4] = [Shown::Full, Shown::Flown, Shown::Trail, Shown::None];

    fn label(self) -> &'static str {
        match self {
            Shown::Full => "Full",
            Shown::Flown => "Flown",
            Shown::Trail => "Trail",
            Shown::None => "None",
        }
    }
}

/// Seconds of the trail
const TRAIL: f64 = 5.0;

/// What a layout shows of its map: in 2D or 3D, and what is over it. Each layout has its own,
/// the other choices of the map are the viewer's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapOverlays {
    pub three_d: bool,
    pub status: bool,
    pub values: bool,
    pub attitude: bool,
    pub battery: bool,
    pub obstacles: bool,
    pub gimbal: bool,
    pub traffic: bool,
    pub sticks: bool,
}

impl Default for MapOverlays {
    /// Everything over a map in 2D
    fn default() -> Self {
        MapOverlays {
            three_d: false,
            status: true,
            values: true,
            attitude: true,
            battery: true,
            obstacles: true,
            gimbal: true,
            traffic: true,
            sticks: true,
        }
    }
}

/// The map's state between frames
pub struct MapView {
    color_by: ColorBy,
    /// How much of the track is drawn
    shown: Shown,
    /// The sticks of the remote controller over the map
    pub sticks: bool,
    /// The flight at the playhead over the map: the status bar, the values and the attitude
    pub status: bool,
    pub values: bool,
    pub attitude: bool,
    /// The charge and the flight time left, centered at the top
    pub battery: bool,
    /// The nearby obstacles: around the aircraft, on the attitude's rim, and ahead in FPV
    pub obstacles: bool,
    /// The gimbal's pitch, on a scale down the right side
    pub gimbal: bool,
    /// The manned aircraft around, received by ADS-B
    pub traffic: bool,
    scene: SceneView,
    track: Option<Track>,
    /// The credits of the map's sources, open beside their button or folded into it, as at
    /// first
    credits_open: bool,
    /// Whether the layers' panel is open: kept here, as egui keeps one popup open at a time and
    /// its lists are popups too
    layers_open: bool,
}

impl MapView {
    pub fn new(ctx: &egui::Context, sources: &MapSources) -> Self {
        let mut scene = SceneView::new(
            ctx,
            sources.elevation.clone(),
            sources.imagery.clone(),
            sources.vector.clone(),
        );
        // In 2D until told otherwise
        scene.set_flat(true);
        MapView {
            color_by: ColorBy::Speed,
            shown: Shown::default(),
            sticks: true,
            status: true,
            values: true,
            attitude: true,
            battery: true,
            obstacles: true,
            gimbal: true,
            traffic: true,
            scene,
            track: None,
            credits_open: false,
            layers_open: false,
        }
    }

    /// What it shows, in the open layout
    pub fn overlays(&self) -> MapOverlays {
        MapOverlays {
            three_d: self.three_d(),
            status: self.status,
            values: self.values,
            attitude: self.attitude,
            battery: self.battery,
            obstacles: self.obstacles,
            gimbal: self.gimbal,
            traffic: self.traffic,
            sticks: self.sticks,
        }
    }

    /// What another layout shows, at once
    pub fn set_overlays(&mut self, overlays: MapOverlays) {
        self.set_three_d(overlays.three_d);
        self.status = overlays.status;
        self.values = overlays.values;
        self.attitude = overlays.attitude;
        self.battery = overlays.battery;
        self.obstacles = overlays.obstacles;
        self.gimbal = overlays.gimbal;
        self.traffic = overlays.traffic;
        self.sticks = overlays.sticks;
    }

    /// How the 3D map's camera moves with the aircraft
    pub fn camera(&self) -> MapCamera {
        self.scene.mode
    }

    pub fn set_camera(&mut self, camera: MapCamera) {
        self.scene.mode = camera;
    }

    /// Whether the 3D map shows the buildings
    pub fn buildings(&self) -> bool {
        self.scene.show_buildings
    }

    pub fn set_buildings(&mut self, shown: bool) {
        self.scene.show_buildings = shown;
    }

    /// What the track's colors show
    pub fn color_by(&self) -> ColorBy {
        self.color_by
    }

    pub fn set_color_by(&mut self, color_by: ColorBy) {
        self.color_by = color_by;
    }

    /// What the land is painted with
    pub fn basemap(&self) -> Basemap {
        self.scene.basemap
    }

    pub fn set_basemap(&mut self, basemap: Basemap) {
        self.scene.basemap = basemap;
    }

    /// Whether the map is in 3D: its camera tilted, by the user or from the controls; in 2D
    /// it looks straight down
    pub fn three_d(&self) -> bool {
        !self.scene.is_flat()
    }

    /// In 3D or in 2D at once, without the camera going from one to the other
    pub fn set_three_d(&mut self, three_d: bool) {
        self.scene.set_flat(!three_d);
    }

    /// The imagery draped on the land, from the next frame on; none leaves the land in a plain
    /// color. The land is fetched again.
    pub fn set_imagery(&mut self, imagery: Option<TileServer>) {
        self.scene.set_imagery(imagery);
    }

    /// The imagery draped on the land
    pub fn imagery(&self) -> Option<&TileServer> {
        self.scene.imagery()
    }

    /// The vector tiles the map and the buildings are made of, from the next frame on; none
    /// leaves out the buildings and the map
    pub fn set_vector(&mut self, vector: Option<TileServer>) {
        self.scene.set_vector(vector);
    }

    /// The vector tiles the map and the buildings are made of
    pub fn vector(&self) -> Option<&TileServer> {
        self.scene.vector()
    }

    /// To 3D or back to 2D, the camera going from one to the other
    pub(crate) fn switch_dimension(&mut self, three_d: bool) {
        if three_d != self.three_d() {
            self.scene.glide_flat(!three_d);
        }
    }

    /// Whether tiles are being fetched or the camera moves
    pub fn is_loading(&self) -> bool {
        self.scene.is_loading()
    }
}

/// The track of a flight, ready to draw
struct Track {
    flight: Arc<FlightLog>,
    color_by: ColorBy,
    /// Without the noise of the position
    points: Vec<TrackPoint>,
    /// The lowest and highest values, for the gradient
    range: Option<(f32, f32)>,
}

struct TrackPoint {
    t: f64,
    lat: f64,
    lon: f64,
    /// Meters above the takeoff, NaN when unknown
    height: f32,
    /// NaN when unknown
    value: f32,
    /// The line breaks before this point: a gap in the log or frames without position
    breaks: bool,
}

impl Track {
    fn new(flight: &Arc<FlightLog>, color_by: ColorBy) -> Self {
        let channel = color_by
            .channels()
            .iter()
            .copied()
            .find(|&c| flight.series(c).is_some_and(|s| s.has_values()));
        let series = channel.and_then(|c| flight.series(c));
        let heights = flight
            .series(Channel::HeightAboveTakeoff)
            .filter(|s| s.has_values());
        let videos = recordings(flight);
        let value = |t: f64, frame: usize| match color_by {
            ColorBy::Time => t as f32,
            ColorBy::Video => f32::from(u8::from(videos.iter().any(|v| v.contains(&t)))),
            _ => series.map_or(f32::NAN, |s| s.get(frame) as f32),
        };
        let mut previous: Option<usize> = None;
        let mut points: Vec<TrackPoint> = flight
            .track()
            .into_iter()
            .map(|p| {
                let breaks = previous.is_none_or(|f| f + 1 != p.frame || flight.timeline.is_gap(f));
                previous = Some(p.frame);
                TrackPoint {
                    t: p.t,
                    lat: p.latitude,
                    lon: p.longitude,
                    height: heights.map_or(f32::NAN, |s| s.get(p.frame) as f32),
                    value: value(p.t, p.frame),
                    breaks,
                }
            })
            .collect();
        smoothed(&mut points);
        let range = points.iter().map(|p| p.value).filter(|v| !v.is_nan()).fold(
            None,
            |range: Option<(f32, f32)>, v| {
                Some(range.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))))
            },
        );
        Track {
            flight: flight.clone(),
            color_by,
            points,
            range,
        }
    }

    /// The color of a point's value: on the gradient, or red while the camera records
    fn color(&self, value: f32) -> Color32 {
        if self.color_by == ColorBy::Video {
            return if value > 0.5 {
                theme::error()
            } else {
                theme::ink_3()
            };
        }
        self.level(value).map_or(theme::ink_3(), ramp)
    }

    /// Where the value falls between the lowest and the highest, from 0 to 1
    fn level(&self, value: f32) -> Option<f32> {
        let (lo, hi) = self.range?;
        if value.is_nan() {
            return None;
        }
        Some(if hi > lo {
            (value - lo) / (hi - lo)
        } else {
            0.5
        })
    }
}

/// The positions and heights fitted by a line over a Gaussian in time, run by run between the
/// breaks: in a run, the mean of the points around; at its ends, where only one side is there, the
/// line goes on as the aircraft did, where a mean would lag behind it, and the aircraft would seem
/// to slow down before the break and to rush across it
fn smoothed(points: &mut [TrackPoint]) {
    let reach = 3.0 * SMOOTHING;
    let weight = |dt: f64| (-dt * dt / (2.0 * SMOOTHING * SMOOTHING)).exp();
    let mut start = 0;
    while start < points.len() {
        let end = (start + 1..points.len())
            .find(|&i| points[i].breaks)
            .unwrap_or(points.len());
        let run = &points[start..end];
        let fitted: Vec<(f64, f64, f32)> = (0..run.len())
            .map(|i| {
                let (t, lat, lon) = (run[i].t, run[i].lat, run[i].lon);
                let from = run.partition_point(|p| p.t < t - reach);
                let near = run[from..].iter().take_while(|p| p.t <= t + reach);
                // From the point itself, for the precision of the sums
                let fit_lat = Fit::of(
                    near.clone()
                        .map(|p| (p.t - t, p.lat - lat, weight(p.t - t))),
                );
                let fit_lon = Fit::of(
                    near.clone()
                        .map(|p| (p.t - t, p.lon - lon, weight(p.t - t))),
                );
                let height = Fit::of(
                    near.filter(|p| p.height.is_finite())
                        .map(|p| (p.t - t, f64::from(p.height), weight(p.t - t))),
                );
                (
                    lat + fit_lat.map_or(0.0, |f| f.at(0.0)),
                    lon + fit_lon.map_or(0.0, |f| f.at(0.0)),
                    height.map_or(f32::NAN, |f| f.at(0.0) as f32),
                )
            })
            .collect();
        for (point, (lat, lon, height)) in points[start..end].iter_mut().zip(fitted) {
            (point.lat, point.lon, point.height) = (lat, lon, height);
        }
        start = end;
    }
}

/// A line fitted to weighted values by least squares
struct Fit {
    mean_t: f64,
    mean_v: f64,
    slope: f64,
}

impl Fit {
    /// The line through `(t, value, weight)`; flat through a single time, none without weight
    fn of(points: impl Iterator<Item = (f64, f64, f64)> + Clone) -> Option<Fit> {
        let sum: f64 = points.clone().map(|(_, _, w)| w).sum();
        if sum <= 0.0 {
            return None;
        }
        let mean_t = points.clone().map(|(t, _, w)| t * w).sum::<f64>() / sum;
        let mean_v = points.clone().map(|(_, v, w)| v * w).sum::<f64>() / sum;
        let (mut covariance, mut variance) = (0.0, 0.0);
        for (t, v, w) in points {
            covariance += w * (t - mean_t) * (v - mean_v);
            variance += w * (t - mean_t) * (t - mean_t);
        }
        let slope = if variance > 1e-12 * sum {
            covariance / variance
        } else {
            0.0
        };
        Some(Fit {
            mean_t,
            mean_v,
            slope,
        })
    }

    fn at(&self, t: f64) -> f64 {
        self.mean_v + self.slope * (t - self.mean_t)
    }
}

/// Stops of the track gradient: the bright part of matplotlib's plasma, from violet to yellow.
/// Warm and saturated, it stands out from the imagery, whose greens and blues are muted.
const RAMP: [Color32; 6] = [
    Color32::from_rgb(0x8b, 0x0a, 0xa5),
    Color32::from_rgb(0xb8, 0x32, 0x89),
    Color32::from_rgb(0xdb, 0x5c, 0x68),
    Color32::from_rgb(0xf4, 0x88, 0x49),
    Color32::from_rgb(0xfe, 0xbd, 0x2a),
    Color32::from_rgb(0xf0, 0xf9, 0x21),
];

/// The color of a level of the gradient, from 0 to 1
fn ramp(level: f32) -> Color32 {
    let x = level.clamp(0.0, 1.0) * (RAMP.len() - 1) as f32;
    let i = (x as usize).min(RAMP.len() - 2);
    lerp(RAMP[i], RAMP[i + 1], x - i as f32)
}

fn lerp(a: Color32, b: Color32, f: f32) -> Color32 {
    let f = f.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * f).round() as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

/// The choices over the map its user may change: the others are the host's
#[derive(Debug, Clone, Copy)]
pub struct Switches {
    pub sticks: bool,
}

/// The map pane, edge to edge
#[profiling::function]
pub fn ui(
    ui: &mut Ui,
    view: &mut MapView,
    session: &Session,
    ground: Option<&FlightLog>,
    units: Units,
    switches: Switches,
    calls: &mut Vec<Call>,
) {
    let Some(flight) = session.flight() else {
        return;
    };
    let stale = !view
        .track
        .as_ref()
        .is_some_and(|track| Arc::ptr_eq(&track.flight, flight) && track.color_by == view.color_by);
    if stale {
        // The videos of a flight before, for one without
        if !view.color_by.offered(flight) {
            view.color_by = ColorBy::Speed;
        }
        view.track = Some(Track::new(flight, view.color_by));
    }
    let rect = ui.available_rect_before_wrap();
    draw_scene(ui, view, session, units, rect, calls);
    chrome::chrome(ui, view, session, ground, units, switches, rect);
}

/// The scene in the map's rectangle
fn draw_scene(
    ui: &mut Ui,
    view: &mut MapView,
    session: &Session,
    units: Units,
    rect: Rect,
    calls: &mut Vec<Call>,
) {
    let (Some(flight), Some(track)) = (session.flight(), view.track.as_ref()) else {
        return;
    };
    let playhead = session.playhead();
    let dark = theme::palette().dark;
    let path = || -> Vec<flight_scene::PathPoint> {
        track
            .points
            .iter()
            .map(|p| flight_scene::PathPoint {
                t: p.t,
                lat: p.lat,
                lon: p.lon,
                height: p.height,
                color: track.color(p.value).to_srgba_unmultiplied(),
                breaks: p.breaks,
            })
            .collect()
    };
    let path_key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (Arc::as_ptr(flight) as usize).hash(&mut hasher);
        (track.color_by as u8).hash(&mut hasher);
        dark.hash(&mut hasher);
        hasher.finish()
    };
    let input = scene::Input {
        flight: Some(flight),
        path: &path,
        path_key,
        playhead,
        shown: match view.shown {
            Shown::Full => flight_scene::TrackShown::All,
            Shown::Flown => flight_scene::TrackShown::Until(playhead),
            Shown::Trail => flight_scene::TrackShown::Trail {
                now: playhead,
                seconds: TRAIL,
            },
            Shown::None => flight_scene::TrackShown::Hidden,
        },
        obstacles: view.obstacles.then_some(units),
        traffic: (view.traffic && !flight.traffic.is_empty()).then_some(units),
    };
    let seek = scene::ui(ui, &mut view.scene, rect, &input);
    if let Some(t) = seek {
        calls.push(Call::new("playback_seek", json!({ "t": t })));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_videos_run_from_their_start_to_their_stop_or_the_log_s_ends() {
        use flight_model::{Event, FlightData, Severity, Timeline};
        let event = |t: f64, kind| Event {
            t,
            kind,
            severity: Severity::Info,
            message: None,
        };
        let flight = FlightLog::new(FlightData {
            timeline: Timeline {
                start: None,
                t: (0..=100).map(f64::from).collect(),
                gaps: Vec::new(),
            },
            // Recording before the log, one video in the middle, one never stopped
            events: vec![
                event(5.0, EventKind::VideoStop),
                event(20.0, EventKind::VideoStart),
                event(30.0, EventKind::VideoStop),
                event(90.0, EventKind::VideoStart),
            ],
            ..FlightData::default()
        });
        assert_eq!(recordings(&flight), vec![0.0..5.0, 20.0..30.0, 90.0..100.0]);
        assert!(ColorBy::Video.offered(&flight));
        let none = FlightLog::new(FlightData {
            timeline: flight.timeline.clone(),
            ..FlightData::default()
        });
        assert!(!ColorBy::Video.offered(&none));
        assert_eq!(
            ColorBy::offered_for(Some(&none)).len(),
            ColorBy::ALL.len() - 1
        );
    }

    #[test]
    fn mapbox_satellite_takes_the_users_token() {
        let server = TileServer::mapbox_satellite("pk.abc");
        assert_eq!(
            server.tile_url(7, 3, 5),
            "https://api.mapbox.com/v4/mapbox.satellite/7/3/5@2x.jpg90?access_token=pk.abc"
        );
    }

    #[test]
    fn smoothing_takes_the_noise_away_but_not_across_a_break() {
        // Along a parallel, back and forth across it at each frame, and a jump after a break
        let mut points: Vec<TrackPoint> = (0..100)
            .map(|i| TrackPoint {
                t: f64::from(i) * 0.1,
                lat: 45.0 + if i % 2 == 0 { 1e-5 } else { -1e-5 },
                lon: f64::from(i) * 1e-5 + if i >= 50 { 1.0 } else { 0.0 },
                height: if i % 2 == 0 { 11.0 } else { 9.0 },
                value: 0.0,
                breaks: i == 0 || i == 50,
            })
            .collect();
        smoothed(&mut points);
        for p in &points[10..40] {
            assert!((p.lat - 45.0).abs() < 1e-6, "{}", p.lat);
            assert!((p.height - 10.0).abs() < 0.1, "{}", p.height);
        }
        // Each side of the break keeps its place, and its ends stay where the aircraft was: a
        // mean would pull them back into their runs, by about half a second of flight
        assert!(points[49].lon < 0.1 && points[50].lon > 0.9);
        assert!((points[49].lon - 49e-5).abs() < 2e-7, "{}", points[49].lon);
        assert!((points[50].lon - (1.0 + 50e-5)).abs() < 2e-7);
        assert!(
            (points[49].height - 10.0).abs() < 1.0,
            "{}",
            points[49].height
        );
    }

    #[test]
    fn a_server_puts_the_tile_in_its_url() {
        let url = TileServer::esri_world_imagery().tile_url(7, 3, 5);
        assert!(url.ends_with("/tile/7/5/3?blankTile=false"), "{url}");
    }

    #[test]
    fn a_host_gives_its_own_servers() {
        let sources: MapSources = serde_json::from_str(
            r#"{"vector": null, "imagery": {"url": "https://tiles.example/{z}/{x}/{y}.jpg", "credit": "Example"}}"#,
        )
        .unwrap();
        assert_eq!(sources.vector, None);
        assert_eq!(sources.elevation, Some(TileServer::mapterhorn()));
        let imagery = sources.imagery.unwrap();
        assert_eq!(
            imagery,
            TileServer::new("https://tiles.example/{z}/{x}/{y}.jpg", "Example")
        );
        assert_eq!(imagery.tile_url(2, 1, 3), "https://tiles.example/2/1/3.jpg");
    }

    #[test]
    fn the_map_starts_in_2d_and_goes_to_3d() {
        let ctx = egui::Context::default();
        let mut view = MapView::new(&ctx, &MapSources::none());
        assert!(!view.three_d());
        view.set_three_d(true);
        assert!(view.three_d());
        view.set_imagery(Some(TileServer::new("https://t/{z}/{x}/{y}", "T")));
        assert_eq!(view.imagery().map(|s| s.credit.as_str()), Some("T"));
    }
}
