//! The map: a vector basemap in the theme's colors or satellite imagery, the track colored by a channel, the takeoff
//! and landing points, the home point and the aircraft at the playhead. A click on the track moves the playhead.

use std::sync::Arc;

use egui::{
    vec2, Align, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, Shape, Stroke, Ui,
    UiBuilder,
};
use flight_model::{Angle, Channel, EventKind, FlightLog, Quantity};
use flight_session::{Call, Session};
use serde::{Deserialize, Serialize};
use serde_json::json;
use walkers::sources::{Attribution, TileUrls};
use walkers::{
    lon_lat, Color, DemEncoding, HttpOptions, HttpSource, HttpTiles, Map, MapMemory, Palette,
    Position, Projector, StyledSources, TileId, Tiles, Waymark,
};

use super::scene::{self, SceneView};
use crate::theme;
use crate::ui::icons::Icon;
use crate::ui::widgets;
use crate::units::Units;

/// Free space around the track when the map fits it, in points
const FIT_PADDING: f32 = 32.0;
/// The closest the map zooms in to fit a short track
const FIT_MAX_ZOOM: f64 = 18.0;
/// How far from the track a click still picks it, in points
const PICK_DISTANCE: f32 = 10.0;
/// Colors of the track gradient: segments of close values share one line
const BUCKETS: usize = 24;
/// The opacity of the aircraft where the log lost it
const GHOST: f32 = 0.45;
/// Points per unit of the aircraft's model: about 35 points across
const AIRCRAFT_SCALE: f32 = 18.0;
/// Seconds of the Gaussian that smooths the track: the noise of the position, a meter or so
/// back and forth, goes away, and the turns stay
const SMOOTHING: f64 = 0.6;

/// What the track is colored by
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorBy {
    Speed,
    Height,
}

impl ColorBy {
    const ALL: [ColorBy; 2] = [ColorBy::Speed, ColorBy::Height];

    fn label(self) -> &'static str {
        match self {
            ColorBy::Speed => "Speed",
            ColorBy::Height => "Height",
        }
    }

    /// The channels to read, the first one the flight has
    fn channels(self) -> &'static [Channel] {
        match self {
            ColorBy::Speed => &[Channel::HorizontalSpeed],
            ColorBy::Height => &[Channel::HeightAboveTakeoff, Channel::AltitudeMsl],
        }
    }
}

/// How the 3D map's camera moves with the aircraft
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MapCamera {
    /// Where the user puts it
    #[default]
    Free,
    /// Around the aircraft, wherever it goes: the user still turns, tilts and zooms
    Follow,
    /// Behind the aircraft, turning with its heading
    Chase,
}

impl MapCamera {
    const ALL: [MapCamera; 3] = [MapCamera::Free, MapCamera::Follow, MapCamera::Chase];

    fn label(self) -> &'static str {
        match self {
            MapCamera::Free => "Free camera",
            MapCamera::Follow => "Follow",
            MapCamera::Chase => "Chase",
        }
    }
}

/// What the map shows under the track. Named as in the commands; the names of the first saved
/// states are read too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Basemap {
    /// Streets and places in the theme's colors
    #[serde(rename = "map", alias = "Map")]
    Map,
    /// The map with the relief: hill shading and contour lines
    #[default]
    #[serde(rename = "terrain", alias = "Terrain")]
    Terrain,
    /// Aerial imagery
    #[serde(rename = "satellite", alias = "Satellite")]
    Satellite,
}

impl Basemap {
    const ALL: [Basemap; 3] = [Basemap::Map, Basemap::Terrain, Basemap::Satellite];

    fn label(self) -> &'static str {
        match self {
            Basemap::Map => "Map",
            Basemap::Terrain => "Terrain",
            Basemap::Satellite => "Satellite",
        }
    }

    /// From the name given at launch, for screenshots: map, terrain or satellite
    pub fn from_name(name: &str) -> Option<Basemap> {
        match name {
            "map" => Some(Basemap::Map),
            "terrain" => Some(Basemap::Terrain),
            "satellite" => Some(Basemap::Satellite),
            _ => None,
        }
    }
}

/// A server of map tiles, and the credit its terms ask for
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileServer {
    /// With `{z}`, `{x}` and `{y}` in it
    pub url: String,
    pub credit: String,
    pub credit_url: String,
    #[serde(default = "TileServer::default_size")]
    pub tile_size: u32,
    #[serde(default = "TileServer::default_zoom")]
    pub max_zoom: u8,
}

impl TileServer {
    fn default_size() -> u32 {
        256
    }

    fn default_zoom() -> u8 {
        19
    }

    /// Vector tiles of OpenMapTiles' schema, by OpenFreeMap
    pub fn open_free_map() -> Self {
        TileServer {
            url: "https://tiles.openfreemap.org/planet/20251217_001001_pt/{z}/{x}/{y}.pbf".into(),
            credit: "OpenFreeMap © OpenMapTiles Data from OpenStreetMap".into(),
            credit_url: "https://openfreemap.org".into(),
            tile_size: 512,
            max_zoom: 14,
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
        }
    }

    /// Esri's World Imagery, free to use with its credit
    pub fn esri_world_imagery() -> Self {
        TileServer {
            // Rows before columns
            url: "https://services.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}".into(),
            credit: "Esri, Maxar, Earthstar Geographics, and the GIS User Community".into(),
            credit_url: "https://www.esri.com/en-us/legal/terms/full-master-agreement".into(),
            tile_size: 256,
            max_zoom: 19,
        }
    }
}

/// Where the map's tiles come from. A source left out leaves out the basemaps that need it: the
/// vector tiles for the map and the terrain, the elevation for the terrain, the imagery for the
/// satellite. Without any, the map draws the track alone and makes no request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapSources {
    /// Vector tiles of OpenMapTiles' schema, drawn in the theme's colors
    pub vector: Option<TileServer>,
    /// Elevation in Terrarium's encoding, for the hill shading and the contour lines
    pub elevation: Option<TileServer>,
    /// Aerial imagery
    pub satellite: Option<TileServer>,
}

impl Default for MapSources {
    fn default() -> Self {
        MapSources {
            vector: Some(TileServer::open_free_map()),
            elevation: Some(TileServer::mapterhorn()),
            satellite: Some(TileServer::esri_world_imagery()),
        }
    }
}

impl MapSources {
    /// No basemap, and no request
    pub fn none() -> Self {
        MapSources {
            vector: None,
            elevation: None,
            satellite: None,
        }
    }
}

/// A server's tiles, for walkers
struct Urls {
    url: String,
    credit: Attribution,
    tile_size: u32,
    max_zoom: u8,
}

impl Urls {
    fn new(server: &TileServer) -> Self {
        Urls {
            url: server.url.clone(),
            credit: Attribution {
                text: forever(&server.credit),
                url: forever(&server.credit_url),
                logo_light: None,
                logo_dark: None,
            },
            tile_size: server.tile_size,
            max_zoom: server.max_zoom,
        }
    }
}

/// A text for as long as the program runs, which walkers' credits need: each text once
fn forever(text: &str) -> &'static str {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static TEXTS: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut texts = TEXTS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(text) = texts.get(text) {
        return text;
    }
    let text: &'static str = Box::leak(text.to_owned().into_boxed_str());
    texts.insert(text);
    text
}

impl TileUrls for Urls {
    fn tile_url(&self, tile: TileId) -> String {
        self.url
            .replace("{z}", &tile.zoom.to_string())
            .replace("{x}", &tile.x.to_string())
            .replace("{y}", &tile.y.to_string())
    }

    fn attribution(&self) -> Attribution {
        self.credit.clone()
    }

    fn tile_size(&self) -> u32 {
        self.tile_size
    }

    fn max_zoom(&self) -> u8 {
        self.max_zoom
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
            Shown::Full => "Full track",
            Shown::Flown => "Flown track",
            Shown::Trail => "Trail",
            Shown::None => "No track",
        }
    }

    /// Whether the point of the track at a time is drawn, with the playhead at `now`
    fn shows(self, t: f64, now: f64) -> bool {
        match self {
            Shown::Full => true,
            Shown::Flown => t <= now,
            Shown::Trail => t <= now && t >= now - TRAIL,
            Shown::None => false,
        }
    }
}

/// Seconds of the trail
const TRAIL: f64 = 5.0;

/// The map's state between frames
pub struct MapView {
    /// The vector tiles and the elevation, if given
    tiles: Option<StyledSources>,
    elevation: bool,
    satellite: Option<HttpTiles>,
    /// Chosen by the user, shown if its sources are there
    pub basemap: Basemap,
    memory: MapMemory,
    color_by: ColorBy,
    /// Whether the style of the vector tiles draws the relief, and in the colors of which palette
    relief: bool,
    palette: theme::Palette,
    /// How much of the track is drawn
    shown: Shown,
    /// The track without the noise of the position
    smooth: bool,
    /// The sticks of the remote controller over the map
    pub sticks: bool,
    /// The map in 3D: the terrain of the area, the track at its height
    pub three_d: bool,
    /// From 2D to 3D or back, while it goes
    transition: Option<Transition>,
    scene: SceneView,
    track: Option<Track>,
}

impl MapView {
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

    pub fn new(ctx: &egui::Context, sources: &MapSources) -> Self {
        let elevation = sources.vector.is_some() && sources.elevation.is_some();
        let relief = elevation;
        let palette = theme::palette();
        let http = |server| HttpSource::new(Urls::new(server), HttpOptions::default(), ctx.clone());
        let tiles = sources.vector.as_ref().map(|vector| {
            let tiles = StyledSources::new(style(relief, &palette), ctx.clone())
                .with_tiled_source("openmaptiles", http(vector));
            match &sources.elevation {
                Some(server) => tiles.with_tiled_source(
                    "terrain",
                    http(server).with_elevation(DemEncoding::Terrarium),
                ),
                None => tiles,
            }
        });
        MapView {
            tiles,
            elevation,
            satellite: sources
                .satellite
                .as_ref()
                .map(|server| HttpTiles::new(Urls::new(server), ctx.clone())),
            basemap: Basemap::default(),
            memory: MapMemory::default(),
            color_by: ColorBy::Speed,
            relief,
            palette,
            shown: Shown::default(),
            smooth: true,
            sticks: true,
            three_d: false,
            transition: None,
            scene: SceneView::new(
                ctx,
                sources.elevation.clone(),
                sources.satellite.clone(),
                sources.vector.clone(),
            ),
            track: None,
        }
    }

    /// To 3D or back to 2D, the camera going from one to the other
    fn switch_dimension(&mut self, three_d: bool) {
        if three_d != self.three_d {
            self.three_d = three_d;
            self.transition = Some(Transition {
                to_3d: three_d,
                started: None,
                top: None,
            });
        }
    }

    /// Whether tiles are being fetched or drawn
    pub fn is_loading(&self) -> bool {
        if self.transition.is_some() {
            return true;
        }
        if self.three_d {
            return self.scene.is_loading();
        }
        match self.shown() {
            Some(Basemap::Map | Basemap::Terrain) => self
                .tiles
                .as_ref()
                .is_some_and(|t| t.stats().in_progress > 0),
            Some(Basemap::Satellite) => self
                .satellite
                .as_ref()
                .is_some_and(|t| t.stats().in_progress > 0),
            None => false,
        }
    }

    /// The basemaps whose sources are there
    fn available(&self) -> Vec<Basemap> {
        Basemap::ALL
            .into_iter()
            .filter(|basemap| match basemap {
                Basemap::Map => self.tiles.is_some(),
                Basemap::Terrain => self.elevation,
                Basemap::Satellite => self.satellite.is_some(),
            })
            .collect()
    }

    /// The one chosen, else the first one there
    fn shown(&self) -> Option<Basemap> {
        let available = self.available();
        available
            .contains(&self.basemap)
            .then_some(self.basemap)
            .or_else(|| available.first().copied())
    }

    fn restyle(&mut self, relief: bool, palette: theme::Palette) {
        self.relief = relief;
        self.palette = palette;
        if let Some(tiles) = &mut self.tiles {
            tiles.set_style(style(relief, &palette));
        }
    }
}

/// Waymark in the theme's colors, quiet so that the track and the aircraft carry the color: on
/// dark, near-black land with dim roads; on light, pale land with white roads
fn palette(p: &theme::Palette) -> Palette {
    let dark = p.dark;
    let c = |color: Color32| -> Color { css(color).as_str().into() };
    let rgb = |r, g, b| c(Color32::from_rgb(r, g, b));
    if dark {
        Palette {
            background: c(p.sunken),
            rail: rgb(0x2c, 0x2f, 0x35),
            rail_tie: c(p.sunken),
            tram: rgb(0x2c, 0x2f, 0x35),
            forest: rgb(0x11, 0x14, 0x12),
            urban_green: rgb(0x10, 0x13, 0x11),
            pier: rgb(0x1a, 0x1c, 0x20),
            tunnel_casing: c(p.bg),
            casing: c(p.sunken),
            landuse_dark: c(p.bg),
            bridge: rgb(0x19, 0x18, 0x14),
            structure: c(p.controls),
            path: rgb(0x33, 0x30, 0x2a),
            cycleway: rgb(0x2a, 0x33, 0x2d),
            muted: rgb(0x24, 0x26, 0x2b),
            highway: rgb(0x3b, 0x3e, 0x45),
            road: rgb(0x2a, 0x2d, 0x33),
            label: c(p.ink[3]),
            locality_text: c(p.ink[2]),
            water: rgb(0x0d, 0x13, 0x1c),
            water_label: rgb(0x3d, 0x5a, 0x7a),
            water_label_halo: rgb(0x0d, 0x13, 0x1c),
            station: rgb(0x6f, 0x8a, 0x6a),
            peak: rgb(0x8a, 0x7d, 0x66),
            hillshade_shadow: "#000000".into(),
            hillshade_highlight: "#9aa4b2".into(),
            hillshade_accent: "#000000".into(),
            contour: rgb(0x3a, 0x40, 0x48),
            contour_label: "rgba(160, 166, 176, 0.7)".into(),
            contour_halo: c(p.sunken),
        }
    } else {
        Palette {
            background: rgb(0xee, 0xf0, 0xf2),
            rail: rgb(0xc3, 0xc7, 0xcd),
            rail_tie: rgb(0xee, 0xf0, 0xf2),
            tram: rgb(0xc3, 0xc7, 0xcd),
            forest: rgb(0xdc, 0xe7, 0xd8),
            urban_green: rgb(0xdf, 0xe9, 0xdb),
            pier: rgb(0xe6, 0xe8, 0xeb),
            tunnel_casing: rgb(0xf6, 0xf7, 0xf8),
            casing: rgb(0xd2, 0xd6, 0xdb),
            landuse_dark: rgb(0xe6, 0xe8, 0xeb),
            bridge: rgb(0xe3, 0xe1, 0xdb),
            structure: rgb(0xdd, 0xe0, 0xe4),
            path: rgb(0xcc, 0xc5, 0xb8),
            cycleway: rgb(0xbf, 0xd3, 0xc4),
            muted: rgb(0xe3, 0xe5, 0xe9),
            highway: rgb(0xff, 0xff, 0xff),
            road: rgb(0xff, 0xff, 0xff),
            label: c(p.ink[3]),
            locality_text: c(p.ink[2]),
            water: rgb(0xc6, 0xd7, 0xe9),
            water_label: rgb(0x4a, 0x74, 0xa0),
            water_label_halo: rgb(0xc6, 0xd7, 0xe9),
            station: rgb(0x55, 0x75, 0x50),
            peak: rgb(0x75, 0x66, 0x4c),
            hillshade_shadow: "#2a3240".into(),
            hillshade_highlight: "#ffffff".into(),
            hillshade_accent: "#2a3240".into(),
            contour: rgb(0xc4, 0xbb, 0xaa),
            contour_label: "rgba(110, 100, 85, 0.8)".into(),
            contour_halo: rgb(0xee, 0xf0, 0xf2),
        }
    }
}

fn css(color: Color32) -> String {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("rgba({r}, {g}, {b}, {:.3})", f32::from(a) / 255.0)
    }
}

fn style(relief: bool, palette: &theme::Palette) -> walkers::Style {
    let waymark = Waymark::new(self::palette(palette));
    if relief {
        waymark.hillshade("terrain").contours("terrain").build()
    } else {
        waymark.build()
    }
}

/// The track of a flight, ready to draw
struct Track {
    flight: Arc<FlightLog>,
    color_by: ColorBy,
    smooth: bool,
    points: Vec<TrackPoint>,
    /// The lowest and highest values, for the gradient
    range: Option<(f32, f32)>,
    /// What the values are, for their unit
    quantity: Option<Quantity>,
    /// South-west and north-east corners
    bounds: Option<(Position, Position)>,
}

struct TrackPoint {
    t: f64,
    position: Position,
    /// Meters above the takeoff, NaN when unknown
    height: f32,
    /// NaN when unknown
    value: f32,
    /// The line breaks before this point: a gap in the log or frames without position
    breaks: bool,
}

impl Track {
    fn new(flight: &Arc<FlightLog>, color_by: ColorBy, smooth: bool) -> Self {
        let channel = color_by
            .channels()
            .iter()
            .copied()
            .find(|&c| flight.series(c).is_some_and(|s| s.has_values()));
        let series = channel.and_then(|c| flight.series(c));
        let heights = flight
            .series(Channel::HeightAboveTakeoff)
            .filter(|s| s.has_values());
        let mut previous: Option<usize> = None;
        let mut points: Vec<TrackPoint> = flight
            .track()
            .into_iter()
            .map(|p| {
                let breaks = previous.is_none_or(|f| f + 1 != p.frame || flight.timeline.is_gap(f));
                previous = Some(p.frame);
                TrackPoint {
                    t: p.t,
                    position: lon_lat(p.longitude, p.latitude),
                    height: heights.map_or(f32::NAN, |s| s.get(p.frame) as f32),
                    value: series.map_or(f32::NAN, |s| s.get(p.frame) as f32),
                    breaks,
                }
            })
            .collect();
        if smooth {
            smoothed(&mut points);
        }
        let range = points.iter().map(|p| p.value).filter(|v| !v.is_nan()).fold(
            None,
            |range: Option<(f32, f32)>, v| {
                Some(range.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))))
            },
        );
        let bounds = points
            .iter()
            .fold(None, |b: Option<(Position, Position)>, p| {
                let (x, y) = (p.position.x(), p.position.y());
                Some(match b {
                    None => (p.position, p.position),
                    Some((sw, ne)) => (
                        lon_lat(sw.x().min(x), sw.y().min(y)),
                        lon_lat(ne.x().max(x), ne.y().max(y)),
                    ),
                })
            });
        Track {
            flight: flight.clone(),
            color_by,
            smooth,
            points,
            range,
            quantity: channel.map(|c| c.info().quantity),
            bounds,
        }
    }

    /// Where the track is at a time, between its points; across a break too, on its dashes,
    /// and then whether it is there: where the log lost the aircraft
    fn locate(&self, t: f64) -> Option<(Position, bool)> {
        let (first, last) = (self.points.first()?, self.points.last()?);
        if t < first.t || t > last.t {
            return None;
        }
        let next = self
            .points
            .partition_point(|p| p.t <= t)
            .min(self.points.len() - 1);
        let (a, b) = (&self.points[next.saturating_sub(1)], &self.points[next]);
        if b.t <= a.t || t <= a.t || t >= b.t {
            return Some((if t >= b.t { b.position } else { a.position }, false));
        }
        let f = (t - a.t) / (b.t - a.t);
        let position = lon_lat(
            a.position.x() + (b.position.x() - a.position.x()) * f,
            a.position.y() + (b.position.y() - a.position.y()) * f,
        );
        Some((position, b.breaks))
    }

    /// The color bucket of a value in the gradient
    fn bucket(&self, value: f32) -> Option<usize> {
        self.level(value)
            .map(|l| ((l * BUCKETS as f32) as usize).min(BUCKETS - 1))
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
                let (t, origin) = (run[i].t, run[i].position);
                let from = run.partition_point(|p| p.t < t - reach);
                let near = run[from..].iter().take_while(|p| p.t <= t + reach);
                // From the point itself, for the precision of the sums
                let x = Fit::of(
                    near.clone()
                        .map(|p| (p.t - t, p.position.x() - origin.x(), weight(p.t - t))),
                );
                let y = Fit::of(
                    near.clone()
                        .map(|p| (p.t - t, p.position.y() - origin.y(), weight(p.t - t))),
                );
                let height = Fit::of(
                    near.filter(|p| p.height.is_finite())
                        .map(|p| (p.t - t, f64::from(p.height), weight(p.t - t))),
                );
                (
                    origin.x() + x.map_or(0.0, |f| f.at(0.0)),
                    origin.y() + y.map_or(0.0, |f| f.at(0.0)),
                    height.map_or(f32::NAN, |f| f.at(0.0) as f32),
                )
            })
            .collect();
        for (point, (x, y, height)) in points[start..end].iter_mut().zip(fitted) {
            point.position = lon_lat(x, y);
            point.height = height;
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
/// Warm and saturated, it stands out from the basemap, whose greens and blues are muted.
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

/// The map pane, edge to edge
/// The choices over the map its user may change: the others are the host's
#[derive(Debug, Clone, Copy)]
pub struct Switches {
    pub basemap: bool,
    pub sticks: bool,
}

pub fn ui(
    ui: &mut Ui,
    view: &mut MapView,
    session: &Session,
    units: Units,
    switches: Switches,
    calls: &mut Vec<Call>,
) {
    let Some(flight) = session.flight() else {
        return;
    };
    let new_flight = !view
        .track
        .as_ref()
        .is_some_and(|track| Arc::ptr_eq(&track.flight, flight));
    if new_flight
        || view
            .track
            .as_ref()
            .is_some_and(|t| t.color_by != view.color_by || t.smooth != view.smooth)
    {
        view.track = Some(Track::new(flight, view.color_by, view.smooth));
    }
    let shown = view.shown();
    let relief = shown == Some(Basemap::Terrain);
    let palette = theme::palette();
    if relief != view.relief || palette != view.palette {
        view.restyle(relief, palette);
    }
    let size = ui.available_size();
    if new_flight {
        fit(view, size);
    }
    if view.transition.is_some() {
        transition(ui, view, session, units, switches, calls);
    } else if view.three_d {
        let rect = three_d(ui, view, session, calls);
        chrome(ui, view, session, units, switches, rect, true);
    } else {
        let rect = two_d(ui, view, session, calls);
        chrome(ui, view, session, units, switches, rect, false);
    }
}

/// The map in 2D, without its overlays; the rectangle it takes
fn two_d(ui: &mut Ui, view: &mut MapView, session: &Session, calls: &mut Vec<Call>) -> Rect {
    let Some(flight) = session.flight() else {
        return Rect::NOTHING;
    };
    let shown = view.shown();
    let playhead = session.playhead();
    let aircraft = aircraft_at(flight, view.track.as_ref(), playhead);
    let MapView {
        tiles,
        satellite,
        memory,
        track,
        shown: track_shown,
        ..
    } = view;
    let track_shown = *track_shown;
    let Some(track) = track.as_ref() else {
        return Rect::NOTHING;
    };
    let mut seek = None;
    let mut follow = None;

    let center = memory.detached().unwrap_or_else(|| {
        track
            .bounds
            .map_or(lon_lat(0.0, 0.0), |(sw, ne)| middle(sw, ne))
    });
    let map = Map::new(None, memory, center);
    let map = match (shown, tiles, satellite) {
        (Some(Basemap::Map | Basemap::Terrain), Some(tiles), _) => map.with_layer(tiles, 1.0),
        (Some(Basemap::Satellite), _, Some(satellite)) => map.with_layer(satellite, 1.0),
        _ => map,
    };
    let map = map
        .show(ui, |ui, response, projector, _memory| {
            let painter = ui.painter().with_clip_rect(response.rect);
            // Photos are dark and busy: the line keeps a dark edge on them in both themes
            let casing = match shown {
                Some(Basemap::Satellite) => theme::DARK.sunken,
                _ => theme::sunken(),
            };
            match track_shown {
                Shown::Full => draw_track(&painter, projector, track, None, casing),
                Shown::Flown => draw_track(&painter, projector, track, Some(playhead), casing),
                Shown::Trail => draw_trail(&painter, projector, track, playhead, casing),
                Shown::None => {}
            }
            draw_events(&painter, projector, flight, track);
            if let Some(home) = home_at(flight, playhead) {
                draw_home(&painter, projector.project(home).to_pos2());
            }
            if let Some((position, _, ghost)) = aircraft {
                let at = projector.project(position).to_pos2();
                let attitude = super::attitude::attitude_at(flight, playhead, ghost);
                draw_aircraft(&painter, at, attitude.as_ref(), ghost);
                // While playing, the map follows the aircraft once it nears the edge
                if session.is_playing() && !response.rect.shrink(48.0).contains(at) {
                    follow = Some(position);
                }
            }
            if response.clicked() {
                if let Some(pointer) = response.interact_pointer_pos() {
                    seek = pick(projector, track, pointer, |t| {
                        track_shown.shows(t, playhead)
                    });
                }
            } else if let Some(pointer) = response.hover_pos() {
                if pick(projector, track, pointer, |t| {
                    track_shown.shows(t, playhead)
                })
                .is_some()
                {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
            }
        })
        .response
        .rect;
    if let Some(position) = follow {
        view.memory.center_at(position);
    }
    if let Some(t) = seek {
        calls.push(Call::new("playback_seek", json!({ "t": t })));
    }
    map
}

/// The overlays of the map, in 2D or 3D: the legend, the sticks, the credits and the controls
fn chrome(
    ui: &mut Ui,
    view: &mut MapView,
    session: &Session,
    units: Units,
    switches: Switches,
    rect: Rect,
    three_d: bool,
) {
    let (Some(flight), Some(track)) = (session.flight(), view.track.as_ref()) else {
        return;
    };
    legend(ui, rect, track, units);
    if view.sticks {
        super::sticks::overlay(ui, rect, flight, session.playhead());
    }
    let credits: Vec<Attribution> = if three_d {
        view.scene
            .servers()
            .into_iter()
            .map(|server| Urls::new(server).credit)
            .collect()
    } else {
        match view.shown() {
            Some(Basemap::Map | Basemap::Terrain) => view.tiles.as_ref().map(|t| t.attributions()),
            Some(Basemap::Satellite) => view.satellite.as_ref().map(|t| vec![t.attribution()]),
            None => None,
        }
        .unwrap_or_default()
    };
    attribution(ui, rect, &credits);
    controls(ui, view, rect, switches);
}

/// Seconds from 2D to 3D or back
const TRANSITION: f64 = 1.2;

/// From 2D to 3D or back, as on web maps: the 3D camera looks straight down at what the 2D map
/// shows, north up and at its scale, and tilts to the 3D view, or comes back from it; the 2D map
/// fades out once the camera starts tilting, or in once it is back
struct Transition {
    to_3d: bool,
    /// When it started: to 3D, once the ground is there, the 2D map staying until then
    started: Option<f64>,
    /// The camera looking down, as the 2D map shows the ground
    top: Option<flight_scene::OrbitCamera>,
}

/// The map while it goes from 2D to 3D or back: both, the 2D map over the 3D one
fn transition(
    ui: &mut Ui,
    view: &mut MapView,
    session: &Session,
    units: Units,
    switches: Switches,
    calls: &mut Vec<Call>,
) {
    let Some(mut transition) = view.transition.take() else {
        return;
    };
    let rect = ui.available_rect_before_wrap();
    let now = ui.input(|i| i.time);
    // Back to 2D: from where the 3D camera looks, the 2D map set to show the same
    if !transition.to_3d && transition.started.is_none() {
        let from = view.scene.drawn_camera();
        let Some((camera, (at, meters_per_point))) =
            from.and_then(|c| Some((c, view.scene.map_view(&c, rect.height())?)))
        else {
            // Never drawn in 3D: nothing to go from
            let rect = two_d(ui, view, session, calls);
            chrome(ui, view, session, units, switches, rect, false);
            return;
        };
        view.memory.center_at(lon_lat(at.1, at.0));
        let _ = view
            .memory
            .set_zoom(zoom_for(meters_per_point, at.0).clamp(2.0, 21.0));
        transition.top = Some(flight_scene::OrbitCamera::top(
            camera.target,
            camera.distance,
        ));
        transition.started = Some(now);
    }
    let progress = transition.started.map_or(0.0, |started| {
        ((now - started) / TRANSITION).clamp(0.0, 1.0)
    });
    let eased = ease_in_out(progress) as f32;
    view.scene.blend = transition.top.map(|top| {
        let share = if transition.to_3d { 1.0 - eased } else { eased };
        (top, share)
    });
    ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
        three_d(ui, view, session, calls);
    });
    // To 3D: once the ground is there, the camera looking down at what the 2D map shows
    if transition.to_3d && transition.started.is_none() && view.scene.ground().is_some() {
        let center = view.memory.detached().unwrap_or_else(|| {
            view.track
                .as_ref()
                .and_then(|t| t.bounds)
                .map_or(lon_lat(0.0, 0.0), |(sw, ne)| middle(sw, ne))
        });
        let meters_per_point = meters_per_point(view.memory.zoom(), center.y());
        if let Some(top) =
            view.scene
                .top_camera((center.y(), center.x()), meters_per_point, rect.height())
        {
            view.scene.tilt_from(&top);
            view.scene.blend = Some((top, 1.0));
            transition.top = Some(top);
            transition.started = Some(now);
        }
    }
    // The 2D map, fading out as the camera tilts, or in as it comes back down
    let opacity = match (transition.to_3d, transition.started) {
        (true, None) => 1.0,
        (true, Some(_)) => 1.0 - smoothstep(0.0, 0.35, progress),
        (false, _) => smoothstep(0.6, 1.0, progress),
    } as f32;
    if opacity > 0.0 {
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            ui.multiply_opacity(opacity);
            two_d(ui, view, session, calls);
        });
    }
    chrome(ui, view, session, units, switches, rect, transition.to_3d);
    if progress >= 1.0 {
        view.scene.blend = None;
    } else {
        view.transition = Some(transition);
        ui.ctx().request_repaint();
    }
}

/// Meters per point of the 2D map at a latitude: Web Mercator, the world 256 points wide at zoom 0
fn meters_per_point(zoom: f64, lat: f64) -> f32 {
    (EQUATOR * lat.to_radians().cos() / (256.0 * zoom.exp2())) as f32
}

/// The zoom of the 2D map at that many meters per point at a latitude
fn zoom_for(meters_per_point: f32, lat: f64) -> f64 {
    (EQUATOR * lat.to_radians().cos() / (256.0 * f64::from(meters_per_point).max(1e-6))).log2()
}

/// Meters around the equator, in Web Mercator
const EQUATOR: f64 = 40_075_016.686;

fn ease_in_out(t: f64) -> f64 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

fn smoothstep(from: f64, to: f64, t: f64) -> f64 {
    let x = ((t - from) / (to - from)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The map in 3D, without its overlays; the rectangle it takes
fn three_d(ui: &mut Ui, view: &mut MapView, session: &Session, calls: &mut Vec<Call>) -> Rect {
    let rect = ui.available_rect_before_wrap();
    let (Some(flight), Some(track)) = (session.flight(), view.track.as_ref()) else {
        return rect;
    };
    let playhead = session.playhead();
    let dark = theme::palette().dark;
    let path = || -> Vec<flight_scene::PathPoint> {
        track
            .points
            .iter()
            .map(|p| flight_scene::PathPoint {
                t: p.t,
                lat: p.position.y(),
                lon: p.position.x(),
                height: p.height,
                // Continuous, unlike the buckets of the 2D track: the curtain blends them
                color: track
                    .level(p.value)
                    .map_or(theme::ink_3(), ramp)
                    .to_srgba_unmultiplied(),
                breaks: p.breaks,
            })
            .collect()
    };
    let path_key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (Arc::as_ptr(flight) as usize).hash(&mut hasher);
        (track.color_by as u8).hash(&mut hasher);
        track.smooth.hash(&mut hasher);
        dark.hash(&mut hasher);
        hasher.finish()
    };
    let input = scene::Input {
        flight,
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
    };
    let seek = scene::ui(ui, &mut view.scene, rect, &input);
    if let Some(t) = seek {
        calls.push(Call::new("playback_seek", json!({ "t": t })));
    }
    rect
}

/// The choices over the map's top-right corner
fn controls(ui: &mut Ui, view: &mut MapView, map: Rect, switches: Switches) {
    let area = map.shrink(10.0);
    let mut fit_clicked = false;
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(area)
            .layout(Layout::right_to_left(Align::Min)),
        |ui| {
            overlay_frame().show(ui, |ui| {
                // A row as high as its controls, so that the margin is the same on all four sides
                ui.spacing_mut().interact_size.y = widgets::COMPACT_HEIGHT;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    // From the right
                    if switches.sticks {
                        if let Some(index) = widgets::dropdown(
                            ui,
                            "map_sticks",
                            &["Sticks", "No sticks"],
                            usize::from(!view.sticks),
                        ) {
                            view.sticks = index == 0;
                        }
                    }
                    // The whole track, the part flown up to the playhead, its last seconds, or none
                    let labels = Shown::ALL.map(Shown::label);
                    let selected = Shown::ALL
                        .iter()
                        .position(|&s| s == view.shown)
                        .unwrap_or(0);
                    if let Some(index) = widgets::dropdown(ui, "map_track", &labels, selected) {
                        view.shown = Shown::ALL[index];
                    }
                    if let Some(index) = widgets::dropdown(
                        ui,
                        "map_smooth",
                        &["Smooth track", "Raw track"],
                        usize::from(!view.smooth),
                    ) {
                        view.smooth = index == 0;
                    }
                    let labels = ColorBy::ALL.map(ColorBy::label);
                    let selected = ColorBy::ALL
                        .iter()
                        .position(|&c| c == view.color_by)
                        .unwrap_or(0);
                    if let Some(index) = widgets::dropdown(ui, "map_color", &labels, selected) {
                        view.color_by = ColorBy::ALL[index];
                    }
                    let available = view.available();
                    if switches.basemap && available.len() > 1 && !view.three_d {
                        let labels: Vec<_> = available.iter().map(|b| b.label()).collect();
                        let shown = view.shown();
                        let selected = available
                            .iter()
                            .position(|&b| Some(b) == shown)
                            .unwrap_or(0);
                        if let Some(index) = widgets::dropdown(ui, "map_basemap", &labels, selected)
                        {
                            view.basemap = available[index];
                        }
                    }
                    if view.three_d {
                        let labels = MapCamera::ALL.map(MapCamera::label);
                        let selected = MapCamera::ALL
                            .iter()
                            .position(|&c| c == view.scene.mode)
                            .unwrap_or(0);
                        if let Some(index) = widgets::dropdown(ui, "map_camera", &labels, selected)
                        {
                            view.scene.mode = MapCamera::ALL[index];
                        }
                        if let Some(index) = widgets::dropdown(
                            ui,
                            "map_buildings",
                            &["Buildings", "No buildings"],
                            usize::from(!view.scene.show_buildings),
                        ) {
                            view.scene.show_buildings = index == 0;
                        }
                    }
                    if let Some(index) = widgets::dropdown(
                        ui,
                        "map_dimension",
                        &["2D", "3D"],
                        usize::from(view.three_d),
                    ) {
                        view.switch_dimension(index == 1);
                    }
                    if widgets::compact_icon_button(ui, Icon::Fit, "Fit the track").clicked() {
                        fit_clicked = true;
                    }
                });
            });
        },
    );
    if fit_clicked {
        if view.three_d {
            view.scene.reset_camera();
        } else {
            fit(view, map.size());
        }
    }
}

fn overlay_frame() -> Frame {
    Frame::new()
        .fill(theme::panel().gamma_multiply(0.92))
        .stroke(Stroke::new(1.0, theme::line()))
        // The radius of the controls inside, plus the margin, so that their washes follow it
        .corner_radius(CornerRadius::same(theme::CONTROL_RADIUS + 3))
        .inner_margin(Margin::same(3))
}

/// Centers the map on the track, zoomed so that the whole track shows
fn fit(view: &mut MapView, size: egui::Vec2) {
    let Some((sw, ne)) = view.track.as_ref().and_then(|t| t.bounds) else {
        return;
    };
    // Web Mercator at zoom 0: the world is 256 points wide
    let (x0, y0) = mercator(sw);
    let (x1, y1) = mercator(ne);
    let width = ((x1 - x0).abs() * 256.0).max(1e-9);
    let height = ((y1 - y0).abs() * 256.0).max(1e-9);
    let room_x = f64::from((size.x - 2.0 * FIT_PADDING).max(32.0));
    let room_y = f64::from((size.y - 2.0 * FIT_PADDING).max(32.0));
    let zoom = (room_x / width).min(room_y / height).log2();
    let zoom = zoom.clamp(2.0, FIT_MAX_ZOOM);
    // An invalid zoom only happens out of 0–26, which the clamp prevents
    let _ = view.memory.set_zoom(zoom);
    view.memory.center_at(middle(sw, ne));
}

/// Position on the Web Mercator square of side 1
fn mercator(position: Position) -> (f64, f64) {
    let x = (position.x() + 180.0) / 360.0;
    let lat = position.y().to_radians();
    let y = (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / std::f64::consts::PI) / 2.0;
    (x, y)
}

/// The point halfway on the map between two positions
fn middle(a: Position, b: Position) -> Position {
    let (_, ya) = mercator(a);
    let (_, yb) = mercator(b);
    let y = (ya + yb) / 2.0;
    let lat = (std::f64::consts::PI * (1.0 - 2.0 * y))
        .sinh()
        .atan()
        .to_degrees();
    lon_lat((a.x() + b.x()) / 2.0, lat)
}

/// The home point at a time: it can move during a flight
fn home_at(flight: &FlightLog, t: f64) -> Option<Position> {
    let lat = flight.value_at(Channel::HomeLatitude, t)?;
    let lon = flight.value_at(Channel::HomeLongitude, t)?;
    (!lat.is_nan() && !lon.is_nan()).then(|| lon_lat(lon, lat))
}

/// An H in a circle of the size and style of the takeoff and landing points, in the yellow of
/// the DJI apps' home point
fn draw_home(painter: &egui::Painter, at: Pos2) {
    painter.circle(at, 7.0, theme::warning(), Stroke::new(1.5, theme::sunken()));
    let ink = Stroke::new(1.5, theme::sunken());
    let (x0, x1) = (at.x - 2.5, at.x + 2.5);
    let (y0, y1) = (at.y - 3.0, at.y + 3.0);
    painter.line_segment([egui::pos2(x0, y0), egui::pos2(x0, y1)], ink);
    painter.line_segment([egui::pos2(x1, y0), egui::pos2(x1, y1)], ink);
    painter.line_segment([egui::pos2(x0, at.y), egui::pos2(x1, at.y)], ink);
}

/// Where the aircraft is at a time, its heading, and whether it is a ghost: on the track,
/// smoothed as it is; where the log lost it, on the dashes across the break, its heading guessed
fn aircraft_at(
    flight: &FlightLog,
    track: Option<&Track>,
    t: f64,
) -> Option<(Position, Option<f32>, bool)> {
    let located = track.and_then(|track| Some((track.locate(t)?, track.smooth)));
    let ghost = located.is_some_and(|((_, lost), _)| lost);
    let position = match located {
        Some(((position, lost), smooth)) if lost || smooth => position,
        _ => {
            let lat = flight.value_at(Channel::Latitude, t)?;
            let lon = flight.value_at(Channel::Longitude, t)?;
            if lat.is_nan() || lon.is_nan() {
                return None;
            }
            lon_lat(lon, lat)
        }
    };
    let yaw = Channel::Attitude(Angle::Yaw);
    let heading = if ghost {
        flight.value_guessed_at(yaw, t)
    } else {
        flight.value_at(yaw, t)
    }
    .filter(|h| !h.is_nan())
    .map(|h| h as f32);
    Some((position, heading, ghost))
}

/// The track, all of it or up to a time
fn draw_track(
    painter: &egui::Painter,
    projector: &Projector,
    track: &Track,
    until: Option<f64>,
    edge: Color32,
) {
    let width = 3.5;
    let mut shapes = Vec::new();
    let mut casing = Vec::new();
    // Where the log has no position for a while: dashes, under the track
    let mut missing = Vec::new();
    // The line being built, with its color bucket
    let mut line: Vec<Pos2> = Vec::new();
    let mut key: Option<Option<usize>> = None;
    let mut last: Option<Pos2> = None;

    let finish = |line: &mut Vec<Pos2>,
                  key: Option<Option<usize>>,
                  shapes: &mut Vec<Shape>,
                  casing: &mut Vec<Shape>| {
        if line.len() >= 2 {
            if let Some(bucket) = key {
                let color = line_color(bucket);
                // Round ends and round sharp turns, which a polyline leaves notched
                for &at in round_points(line).iter() {
                    casing.push(Shape::circle_filled(at, (width + 3.0) / 2.0, edge));
                    shapes.push(Shape::circle_filled(at, width / 2.0, color));
                }
                casing.push(Shape::line(line.clone(), Stroke::new(width + 3.0, edge)));
                shapes.push(Shape::line(std::mem::take(line), Stroke::new(width, color)));
                return;
            }
        }
        line.clear();
    };

    for (i, point) in track.points.iter().enumerate() {
        if until.is_some_and(|until| point.t > until) {
            break;
        }
        let at = projector.project(point.position).to_pos2();
        if point.breaks {
            finish(&mut line, key, &mut shapes, &mut casing);
            key = None;
            last = None;
            if let Some(before) = i.checked_sub(1).and_then(|i| track.points.get(i)) {
                let from = projector.project(before.position).to_pos2();
                // In the color of the side it leaves
                let color = line_color(track.bucket(before.value));
                missing.extend(dashes(from, at, color, width, edge));
            }
        }
        // Points closer than a point apart add nothing, except the last one
        let is_last = track
            .points
            .get(i + 1)
            .is_none_or(|next| next.breaks || until.is_some_and(|until| next.t > until));
        if let Some(previous) = last {
            if previous.distance_sq(at) < 1.0 && !is_last {
                continue;
            }
        }
        let bucket = track.bucket(point.value);
        if key.is_some_and(|k| k != bucket) {
            // The new line starts where the last one ended, so that they join
            let joint = *line.last().unwrap_or(&at);
            finish(&mut line, key, &mut shapes, &mut casing);
            line.push(joint);
        }
        key = Some(bucket);
        line.push(at);
        last = Some(at);
    }
    finish(&mut line, key, &mut shapes, &mut casing);
    painter.extend(missing);
    painter.extend(casing);
    painter.extend(shapes);
}

/// The last seconds of the track up to `now`, fading out with age: one strip of triangles per run
/// between breaks, so that its joints don't add up where it is transparent
fn draw_trail(
    painter: &egui::Painter,
    projector: &Projector,
    track: &Track,
    now: f64,
    edge: Color32,
) {
    let width = 3.5;
    let from = now - TRAIL;
    let color_of = |value: f32| track.level(value).map_or(theme::ink_3(), ramp);
    let fade = |color: Color32, t: f64| {
        let age = ((now - t) / TRAIL).clamp(0.0, 1.0) as f32;
        color.gamma_multiply(1.0 - age)
    };
    let points = &track.points;
    let start = points.partition_point(|p| p.t <= from);
    let end = points.partition_point(|p| p.t <= now);
    // On the segment that ends at index `next`, at a time; none across a break
    let between = |next: usize, t: f64| {
        let (a, b) = (points.get(next.checked_sub(1)?)?, points.get(next)?);
        if b.breaks || b.t <= a.t {
            return None;
        }
        let f = ((t - a.t) / (b.t - a.t)).clamp(0.0, 1.0);
        let position = lon_lat(
            a.position.x() + (b.position.x() - a.position.x()) * f,
            a.position.y() + (b.position.y() - a.position.y()) * f,
        );
        let color = lerp_color(color_of(a.value), color_of(b.value), f as f32);
        Some((projector.project(position).to_pos2(), color, t, false))
    };
    let mut runs: Vec<Vec<(Pos2, Color32)>> = vec![Vec::new()];
    let all = between(start, from)
        .into_iter()
        .chain(points[start..end.max(start)].iter().map(|p| {
            (
                projector.project(p.position).to_pos2(),
                color_of(p.value),
                p.t,
                p.breaks,
            )
        }));
    for (at, color, t, breaks) in all.chain(between(end, now)) {
        let run = runs.last_mut().expect("a run");
        if breaks && !run.is_empty() {
            runs.push(Vec::new());
        }
        let run = runs.last_mut().expect("a run");
        // Points closer than half a point apart add nothing
        if run
            .last()
            .is_some_and(|&(last, _)| last.distance_sq(at) < 0.25)
        {
            continue;
        }
        run.push((at, fade(color, t)));
    }
    for run in &runs {
        let casing: Vec<_> = run
            .iter()
            .map(|&(at, color)| (at, edge.gamma_multiply(f32::from(color.a()) / 255.0)))
            .collect();
        painter.add(strip(&casing, width + 3.0));
    }
    for run in &runs {
        painter.add(strip(run, width));
    }
}

/// A line of varying color as one mesh, mitered at its joints
fn strip(points: &[(Pos2, Color32)], width: f32) -> Shape {
    let mut mesh = egui::Mesh::default();
    if points.len() < 2 {
        return Shape::Noop;
    }
    let direction = |i: usize, j: usize| (points[j].0 - points[i].0).normalized();
    for (i, &(at, color)) in points.iter().enumerate() {
        let before = (i > 0).then(|| direction(i - 1, i));
        let after = (i + 1 < points.len()).then(|| direction(i, i + 1));
        let (normal, scale) = match (before, after) {
            (Some(b), Some(a)) => {
                let normal = (b + a).normalized().rot90();
                let cos = normal.dot(b.rot90()).max(0.5);
                (normal, 1.0 / cos)
            }
            (Some(d), None) | (None, Some(d)) => (d.rot90(), 1.0),
            (None, None) => (vec2(0.0, 1.0), 1.0),
        };
        let offset = normal * (width / 2.0 * scale);
        mesh.colored_vertex(at + offset, color);
        mesh.colored_vertex(at - offset, color);
        if i > 0 {
            let k = (i as u32) * 2;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k + 1, k);
        }
    }
    Shape::mesh(mesh)
}

fn lerp_color(a: Color32, b: Color32, f: f32) -> Color32 {
    let mix = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * f).round() as u8;
    Color32::from_rgba_premultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

/// The points of a line drawn round: both ends, and the turns sharper than a right angle
fn round_points(line: &[Pos2]) -> Vec<Pos2> {
    let mut points = Vec::new();
    points.extend(line.first());
    for w in line.windows(3) {
        let (a, b) = (w[1] - w[0], w[2] - w[1]);
        if a.dot(b) < 0.0 {
            points.push(w[1]);
        }
    }
    if line.len() > 1 {
        points.extend(line.last());
    }
    points
}

/// The color of a line of the track, by its bucket of the gradient
fn line_color(bucket: Option<usize>) -> Color32 {
    let level = bucket.map(|b| (b as f32 + 0.5) / BUCKETS as f32);
    level.map_or(theme::ink_3(), ramp)
}

/// A dashed line between the positions on both sides of a break in the track: the aircraft went
/// from one to the other, by a way the log doesn't tell
fn dashes(from: Pos2, to: Pos2, color: Color32, width: f32, edge: Color32) -> Vec<Shape> {
    let (dash, gap) = (6.0, 4.0);
    let mut shapes = Shape::dashed_line(&[from, to], Stroke::new(width + 3.0, edge), dash, gap);
    shapes.extend(Shape::dashed_line(
        &[from, to],
        Stroke::new(width, color),
        dash,
        gap,
    ));
    shapes
}

/// Takeoff and landing points. A takeoff before the GNSS fix has no position yet: it is drawn at
/// the first position after it, and a landing without position at the last one before it.
fn draw_events(painter: &egui::Painter, projector: &Projector, flight: &FlightLog, track: &Track) {
    for event in &flight.events {
        let up = match event.kind {
            EventKind::Takeoff => true,
            EventKind::Landing => false,
            _ => continue,
        };
        let nearest = if up {
            track.points.iter().find(|p| p.t >= event.t)
        } else {
            track.points.iter().rev().find(|p| p.t <= event.t)
        };
        let Some(position) = aircraft_at(flight, Some(track), event.t)
            .map(|(position, ..)| position)
            .or(nearest.map(|p| p.position))
        else {
            continue;
        };
        let at = projector.project(position).to_pos2();
        painter.circle(at, 7.0, theme::sunken(), Stroke::new(1.5, theme::ink()));
        let d = if up { -1.0 } else { 1.0 };
        let chevron = vec![
            at + vec2(-3.0, 1.5 * -d),
            at + vec2(0.0, 1.5 * d),
            at + vec2(3.0, 1.5 * -d),
        ];
        painter.add(Shape::line(chevron, Stroke::new(1.5, theme::ink())));
    }
}

/// The aircraft seen from above, as on the 3D map, with its camera; a dot without attitude in
/// the log. Where the log lost it, a ghost: faint, without its halo.
fn draw_aircraft(
    painter: &egui::Painter,
    at: Pos2,
    attitude: Option<&super::attitude::Attitude>,
    ghost: bool,
) {
    if !ghost {
        painter.circle_filled(at, 22.0, theme::accent().gamma_multiply(0.18));
    }
    let Some(attitude) = attitude else {
        if ghost {
            painter.circle_stroke(
                at,
                5.0,
                Stroke::new(2.0, theme::ink().gamma_multiply(GHOST)),
            );
        } else {
            painter.circle(at, 5.0, theme::ink(), Stroke::new(2.0, theme::sunken()));
        }
        return;
    };
    let opacity = if ghost { GHOST } else { 1.0 };
    super::attitude::from_above(painter, at, AIRCRAFT_SCALE, attitude, opacity);
}

/// The time of the track point nearest to the pointer, when close enough
fn pick(
    projector: &Projector,
    track: &Track,
    pointer: Pos2,
    shows: impl Fn(f64) -> bool,
) -> Option<f64> {
    track
        .points
        .iter()
        .filter(|p| shows(p.t))
        .map(|p| {
            (
                p.t,
                projector.project(p.position).to_pos2().distance(pointer),
            )
        })
        .filter(|&(_, d)| d <= PICK_DISTANCE)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(t, _)| t)
}

/// The gradient and its range, bottom left
fn legend(ui: &mut Ui, map: Rect, track: &Track, units: Units) {
    let Some((lo, hi)) = track.range else {
        return;
    };
    let area = map.shrink(10.0);
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(area)
            .layout(Layout::bottom_up(Align::Min)),
        |ui| {
            // As high as the controls at the top, and in their type
            overlay_frame()
                .inner_margin(Margin::symmetric(8, 3))
                .show(ui, |ui| {
                    ui.spacing_mut().interact_size.y = widgets::COMPACT_HEIGHT;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let font = theme::mono(12.0);
                        ui.label(
                            egui::RichText::new(track.color_by.label())
                                .font(font.clone())
                                .color(theme::ink_3()),
                        );
                        let label = |v: f32| match track.quantity {
                            Some(q) => format!(
                                "{} {}",
                                widgets::number(units.convert(q, f64::from(v)), 1),
                                units.unit(q)
                            ),
                            None => widgets::number(f64::from(v), 1),
                        };
                        ui.label(
                            egui::RichText::new(label(lo))
                                .font(font.clone())
                                .color(theme::ink_2()),
                        );
                        let (bar, _) =
                            ui.allocate_exact_size(vec2(96.0, 6.0), egui::Sense::hover());
                        let steps = 32;
                        for i in 0..steps {
                            let f0 = i as f32 / steps as f32;
                            let f1 = (i + 1) as f32 / steps as f32;
                            let cell = Rect::from_x_y_ranges(
                                bar.left() + bar.width() * f0..=bar.left() + bar.width() * f1,
                                bar.y_range(),
                            );
                            ui.painter().rect_filled(cell, 0.0, ramp((f0 + f1) / 2.0));
                        }
                        ui.label(
                            egui::RichText::new(label(hi))
                                .font(font)
                                .color(theme::ink_2()),
                        );
                    });
                });
        },
    );
}

/// Credits of the tiles, bottom right, as their licenses ask
fn attribution(ui: &mut Ui, map: Rect, attributions: &[walkers::sources::Attribution]) {
    let area = map.shrink(4.0);
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(area)
            .layout(Layout::bottom_up(Align::Max)),
        |ui| {
            Frame::new()
                .fill(theme::sunken().gamma_multiply(0.75))
                .corner_radius(CornerRadius::same(theme::CONTROL_RADIUS))
                .inner_margin(Margin::symmetric(6, 2))
                .show(ui, |ui| {
                    // A row as tall as the text, not as a button
                    let font = theme::body(10.0);
                    ui.spacing_mut().interact_size.y = ui.fonts_mut(|f| f.row_height(&font));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        for credit in attributions {
                            credit_link(ui, credit);
                        }
                    });
                });
        },
    );
}

/// A credit that opens its page: lighter under the pointer, without the underline of a link
fn credit_link(ui: &mut Ui, credit: &walkers::sources::Attribution) {
    let galley =
        ui.painter()
            .layout_no_wrap(credit.text.to_owned(), theme::body(10.0), theme::ink_3());
    let (rect, response) = ui.allocate_exact_size(galley.size(), egui::Sense::click());
    let color = if response.hovered() {
        theme::ink()
    } else {
        theme::ink_3()
    };
    ui.painter().galley(rect.min, galley, color);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, credit.text));
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(credit.url));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothing_takes_the_noise_away_but_not_across_a_break() {
        // Along a parallel, back and forth across it at each frame, and a jump after a break
        let mut points: Vec<TrackPoint> = (0..100)
            .map(|i| TrackPoint {
                t: f64::from(i) * 0.1,
                position: lon_lat(
                    f64::from(i) * 1e-5 + if i >= 50 { 1.0 } else { 0.0 },
                    45.0 + if i % 2 == 0 { 1e-5 } else { -1e-5 },
                ),
                height: if i % 2 == 0 { 11.0 } else { 9.0 },
                value: 0.0,
                breaks: i == 0 || i == 50,
            })
            .collect();
        smoothed(&mut points);
        for p in &points[10..40] {
            assert!((p.position.y() - 45.0).abs() < 1e-6, "{}", p.position.y());
            assert!((p.height - 10.0).abs() < 0.1, "{}", p.height);
        }
        // Each side of the break keeps its place, and its ends stay where the aircraft was: a
        // mean would pull them back into their runs, by about half a second of flight
        assert!(points[49].position.x() < 0.1 && points[50].position.x() > 0.9);
        assert!(
            (points[49].position.x() - 49e-5).abs() < 2e-7,
            "{}",
            points[49].position.x()
        );
        assert!((points[50].position.x() - (1.0 + 50e-5)).abs() < 2e-7);
        assert!(
            (points[49].height - 10.0).abs() < 1.0,
            "{}",
            points[49].height
        );
    }

    #[test]
    fn the_aircraft_is_a_ghost_where_the_log_lost_it() {
        use flight_model::{FlightData, Series, Timeline};
        use std::collections::BTreeMap;
        // Four frames, ten seconds lost between the second and the third, heading through north
        let mut series = BTreeMap::new();
        series.insert(
            Channel::Latitude,
            Series::F64(vec![45.0, 45.0, 45.001, 45.001]),
        );
        series.insert(Channel::Longitude, Series::F64(vec![6.0; 4]));
        series.insert(
            Channel::Attitude(Angle::Yaw),
            Series::F32(vec![350.0, 350.0, 30.0, 30.0]),
        );
        let flight = Arc::new(FlightLog::new(FlightData {
            timeline: Timeline::new(None, vec![0.0, 0.1, 10.1, 10.2]),
            series,
            ..FlightData::default()
        }));
        let track = Track::new(&flight, ColorBy::Speed, false);
        let (position, heading, ghost) = aircraft_at(&flight, Some(&track), 5.1).unwrap();
        assert!(ghost);
        assert!((position.y() - 45.0005).abs() < 1e-9, "{}", position.y());
        assert!((heading.unwrap() - 10.0).abs() < 1e-3, "{heading:?}");
        // Where the log has it
        let (position, heading, ghost) = aircraft_at(&flight, Some(&track), 0.05).unwrap();
        assert!(!ghost);
        assert_eq!((position.y(), heading), (45.0, Some(350.0)));
    }

    #[test]
    fn a_server_puts_the_tile_in_its_url() {
        let urls = Urls::new(&TileServer::esri_world_imagery());
        let url = urls.tile_url(TileId {
            x: 3,
            y: 5,
            zoom: 7,
        });
        assert!(url.ends_with("/tile/7/5/3"), "{url}");
    }

    #[test]
    fn the_basemaps_are_those_whose_sources_are_given() {
        let ctx = egui::Context::default();
        let all = MapView::new(&ctx, &MapSources::default());
        assert_eq!(all.available(), Basemap::ALL);
        let flat = MapView::new(
            &ctx,
            &MapSources {
                elevation: None,
                ..MapSources::default()
            },
        );
        assert_eq!(flat.available(), [Basemap::Map, Basemap::Satellite]);
        // Terrain chosen, the map shown instead
        assert_eq!(flat.shown(), Some(Basemap::Map));
        let none = MapView::new(&ctx, &MapSources::none());
        assert_eq!(none.shown(), None);
    }

    #[test]
    fn a_host_gives_its_own_servers() {
        let sources: MapSources = serde_json::from_str(
            r#"{"vector": null, "satellite": {"url": "https://tiles.example/{z}/{x}/{y}.jpg", "credit": "Example", "credit_url": "https://example.com"}}"#,
        )
        .unwrap();
        assert_eq!(sources.vector, None);
        assert_eq!(sources.elevation, Some(TileServer::mapterhorn()));
        let satellite = sources.satellite.unwrap();
        assert_eq!((satellite.tile_size, satellite.max_zoom), (256, 19));
    }
}
