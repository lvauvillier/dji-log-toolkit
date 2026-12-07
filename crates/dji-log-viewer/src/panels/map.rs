//! The map: the flight's land in aerial imagery, the track colored by a channel, the home
//! point and the aircraft at the playhead, all drawn by the 3D scene.
//! In 2D, its camera looks straight down, north up; in 3D, it tilts and turns. A click on the
//! track moves the playhead.

use std::sync::Arc;

use egui::{
    vec2, Align, Color32, CornerRadius, Frame, Layout, Margin, Rect, Stroke, Ui, UiBuilder,
};
use flight_model::{Channel, FlightLog, Quantity};
use flight_session::{Call, Session};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::scene::{self, SceneView};
use crate::theme;
use crate::ui::icons::Icon;
use crate::ui::widgets;
use crate::units::Units;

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
    /// Vector tiles of OpenMapTiles' schema, for the buildings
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
            Shown::Full => "Full track",
            Shown::Flown => "Flown track",
            Shown::Trail => "Trail",
            Shown::None => "No track",
        }
    }
}

/// Seconds of the trail
const TRAIL: f64 = 5.0;

/// The map's state between frames
pub struct MapView {
    color_by: ColorBy,
    /// How much of the track is drawn
    shown: Shown,
    /// The track without the noise of the position
    smooth: bool,
    /// The sticks of the remote controller over the map
    pub sticks: bool,
    scene: SceneView,
    track: Option<Track>,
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
            smooth: true,
            sticks: true,
            scene,
            track: None,
        }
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

    /// To 3D or back to 2D, the camera going from one to the other
    fn switch_dimension(&mut self, three_d: bool) {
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
    smooth: bool,
    points: Vec<TrackPoint>,
    /// The lowest and highest values, for the gradient
    range: Option<(f32, f32)>,
    /// What the values are, for their unit
    quantity: Option<Quantity>,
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
                    lat: p.latitude,
                    lon: p.longitude,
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
        Track {
            flight: flight.clone(),
            color_by,
            smooth,
            points,
            range,
            quantity: channel.map(|c| c.info().quantity),
        }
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
    let stale = !view.track.as_ref().is_some_and(|track| {
        Arc::ptr_eq(&track.flight, flight)
            && track.color_by == view.color_by
            && track.smooth == view.smooth
    });
    if stale {
        view.track = Some(Track::new(flight, view.color_by, view.smooth));
    }
    let rect = ui.available_rect_before_wrap();
    draw_scene(ui, view, session, rect, calls);
    chrome(ui, view, session, units, switches, rect);
}

/// The overlays of the map: the legend, the sticks, the credits and the controls
fn chrome(
    ui: &mut Ui,
    view: &mut MapView,
    session: &Session,
    units: Units,
    switches: Switches,
    rect: Rect,
) {
    let (Some(flight), Some(track)) = (session.flight(), view.track.as_ref()) else {
        return;
    };
    legend(ui, rect, track, units);
    if view.sticks {
        super::sticks::overlay(ui, rect, flight, session.playhead());
    }
    let credits: Vec<TileServer> = view.scene.servers().into_iter().cloned().collect();
    attribution(ui, rect, &credits);
    controls(ui, view, rect, switches);
}

/// The scene in the map's rectangle
fn draw_scene(
    ui: &mut Ui,
    view: &mut MapView,
    session: &Session,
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
        playing: session.is_playing(),
    };
    let seek = scene::ui(ui, &mut view.scene, rect, &input);
    if let Some(t) = seek {
        calls.push(Call::new("playback_seek", json!({ "t": t })));
    }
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
                    let three_d = view.three_d();
                    {
                        let labels = MapCamera::ALL.map(MapCamera::label);
                        let selected = MapCamera::ALL
                            .iter()
                            .position(|&c| c == view.scene.mode)
                            .unwrap_or(0);
                        if let Some(index) = widgets::dropdown(ui, "map_camera", &labels, selected)
                        {
                            view.scene.mode = MapCamera::ALL[index];
                        }
                    }
                    if three_d {
                        if let Some(index) = widgets::dropdown(
                            ui,
                            "map_buildings",
                            &["Buildings", "No buildings"],
                            usize::from(!view.scene.show_buildings),
                        ) {
                            view.scene.show_buildings = index == 0;
                        }
                    }
                    if view.scene.has_map() {
                        let labels = Basemap::ALL.map(Basemap::label);
                        let selected = Basemap::ALL
                            .iter()
                            .position(|&b| b == view.scene.basemap)
                            .unwrap_or(0);
                        if let Some(index) = widgets::dropdown(ui, "map_basemap", &labels, selected)
                        {
                            view.scene.basemap = Basemap::ALL[index];
                        }
                    }
                    if let Some(index) =
                        widgets::dropdown(ui, "map_dimension", &["2D", "3D"], usize::from(three_d))
                    {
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
        view.scene.reset_camera();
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
fn attribution(ui: &mut Ui, map: Rect, servers: &[TileServer]) {
    if servers.is_empty() {
        return;
    }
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
                        for server in servers {
                            credit_link(ui, server);
                        }
                    });
                });
        },
    );
}

/// A credit that opens its page, if it has one: lighter under the pointer, without the
/// underline of a link
fn credit_link(ui: &mut Ui, server: &TileServer) {
    let text = server.credit.clone();
    let galley = ui
        .painter()
        .layout_no_wrap(text.clone(), theme::body(10.0), theme::ink_3());
    let link = !server.credit_url.is_empty();
    let sense = if link {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(galley.size(), sense);
    let color = if link && response.hovered() {
        theme::ink()
    } else {
        theme::ink_3()
    };
    ui.painter().galley(rect.min, galley, color);
    if !link {
        return;
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, &text));
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        ui.ctx()
            .open_url(egui::OpenUrl::new_tab(server.credit_url.clone()));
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
        assert!(url.ends_with("/tile/7/5/3"), "{url}");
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
