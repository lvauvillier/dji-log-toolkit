//! The map in 3D: the ground of the flight's area from the elevation tiles, the aerial imagery
//! draped on it, the track at its height and the aircraft as it was turned, drawn by
//! `flight-scene` into an image of its own. The tiles are fetched once per flight, off the UI
//! thread. As on web maps, the user pans with a drag, zooms with the wheel or a pinch, and turns
//! and tilts the camera with a drag and Shift, Ctrl or Cmd, or with the right button. The follow
//! and chase cameras stay on the aircraft: there a drag turns and tilts.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use egui::{Align2, Color32, CursorIcon, PointerButton, Pos2, Rect, Sense, Ui};
use flight_model::{Angle, Channel, FlightLog};
use flight_scene::geo::{Area, TileId};
use flight_scene::imagery::Imagery;
use flight_scene::terrain::{ElevationTiles, Heightmap};
use flight_scene::{
    Frame, Ground, OrbitCamera, PathPoint, Pose, Renderer, Style, Track, TrackShown,
};

use super::map::{MapCamera, TileServer};
use crate::jobs::Jobs;
use crate::theme;

/// Pixels of imagery across the area, at most: a texture every GPU takes
const IMAGERY_PIXELS: f64 = 2048.0;
/// Pixels of elevation across the area, at most
const ELEVATION_PIXELS: f64 = 512.0;
/// Points of the terrain's grid on its longer side
const GRID: usize = 256;
/// Room around the track, in meters, and the smallest area
const MARGIN: f64 = 150.0;
const MIN_SIZE: f64 = 600.0;
/// Requests at once to a tile server
const PARALLEL: usize = 12;
/// Lower zooms tried when tiles are missing at the first one
const FALLBACKS: u8 = 6;
/// How far from the track a click still picks it, in points
const PICK_DISTANCE: f32 = 10.0;
/// Seconds the chase camera takes to turn most of the way to the aircraft's heading: it follows
/// the turns without the jitter of the heading
const CHASE_LAG: f32 = 0.5;
/// Meters behind the aircraft and tilt when the chase starts
const CHASE_DISTANCE: f32 = 45.0;
const CHASE_PITCH: f32 = 0.3;
/// The farthest the follow camera starts from the aircraft, in meters
const FOLLOW_DISTANCE: f32 = 200.0;
/// Meters the camera keeps above the ground under it
const CLEARANCE: f32 = 4.0;

/// The ground of a flight: being fetched, there, or failed
enum Status {
    Loading,
    Ready(Arc<Ground>),
    Failed(String),
}

/// The 3D view's state between frames
pub struct SceneView {
    /// Names its image in the renderer
    id: u64,
    elevation: Option<TileServer>,
    imagery: Option<TileServer>,
    jobs: Jobs<Result<Ground, String>>,
    /// The flight whose ground is shown, and its ground
    flight: Option<Arc<FlightLog>>,
    status: Status,
    /// The track in the scene, for the key of what it was built from
    track: Option<(u64, Arc<Track>)>,
    camera: Option<OrbitCamera>,
    /// How the camera moves with the aircraft, and the mode its camera was last set for
    pub mode: MapCamera,
    applied: MapCamera,
    /// The chase camera's heading, smoothed, and how far the user turned it from there
    heading: Option<f32>,
    offset: f32,
}

impl SceneView {
    pub fn new(
        ctx: &egui::Context,
        elevation: Option<TileServer>,
        imagery: Option<TileServer>,
    ) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        SceneView {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            elevation,
            imagery,
            jobs: Jobs::new(ctx),
            flight: None,
            status: Status::Loading,
            track: None,
            camera: None,
            mode: MapCamera::default(),
            applied: MapCamera::default(),
            heading: None,
            offset: 0.0,
        }
    }

    /// Whether the ground is being fetched
    pub fn is_loading(&self) -> bool {
        self.flight.is_some() && matches!(self.status, Status::Loading)
    }

    /// Back to the view of the whole track
    pub fn reset_camera(&mut self) {
        self.camera = None;
        self.mode = MapCamera::Free;
    }

    /// The servers whose tiles the scene shows, for their credits
    pub fn servers(&self) -> Vec<&TileServer> {
        self.elevation.iter().chain(self.imagery.iter()).collect()
    }
}

/// Gives the 3D view its renderer, with the render state of egui's wgpu backend
pub fn install_renderer(render_state: &egui_wgpu::RenderState) {
    let renderer = Renderer::new(
        &render_state.device,
        &render_state.queue,
        render_state.target_format,
    );
    render_state
        .renderer
        .write()
        .callback_resources
        .insert(renderer);
}

/// What the 3D view is given each frame
pub struct Input<'a> {
    pub flight: &'a Arc<FlightLog>,
    /// The track's points, and a key that changes with them
    pub path: &'a dyn Fn() -> Vec<PathPoint>,
    pub path_key: u64,
    pub playhead: f64,
    /// How much of the track is drawn, and can be picked
    pub shown: TrackShown,
}

/// Draws the scene in `rect`; gives the time of the track's point the user clicked
pub fn ui(ui: &mut Ui, view: &mut SceneView, rect: Rect, input: &Input) -> Option<f64> {
    let flight = input.flight;
    if !view.flight.as_ref().is_some_and(|f| Arc::ptr_eq(f, flight)) {
        view.flight = Some(flight.clone());
        view.status = Status::Loading;
        view.track = None;
        view.camera = None;
        view.jobs
            .spawn(load(flight, view.elevation.clone(), view.imagery.clone()));
    }
    for ended in view.jobs.poll() {
        view.status = match ended {
            Ok(Ok(ground)) => Status::Ready(Arc::new(ground)),
            Ok(Err(error)) | Err(error) => Status::Failed(error),
        };
    }
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    let painter = ui.painter().with_clip_rect(rect);
    let ground = match &view.status {
        Status::Ready(ground) => ground.clone(),
        Status::Loading => {
            painter.rect_filled(rect, 0.0, theme::bg());
            note(&painter, rect, "Loading the terrain…");
            return None;
        }
        Status::Failed(error) => {
            painter.rect_filled(rect, 0.0, theme::bg());
            note(&painter, rect, &format!("No 3D view: {error}"));
            return None;
        }
    };

    let key = input.path_key ^ (Arc::as_ptr(&ground) as u64).rotate_left(17);
    let track = match &view.track {
        Some((built, track)) if *built == key => track.clone(),
        _ => {
            let track = Arc::new(Track::new(&ground, &(input.path)()));
            view.track = Some((key, track.clone()));
            track
        }
    };
    let camera = view.camera.get_or_insert_with(|| fit(&ground, &track));
    let size = rect.size();
    // As on web maps: a drag pans, and turns and tilts with a modifier or another button. Locked
    // on the aircraft, the camera doesn't pan: every drag turns it around the aircraft.
    let free = view.mode == MapCamera::Free;
    let modifier = ui.input(|i| i.modifiers.shift || i.modifiers.ctrl || i.modifiers.command);
    if response.dragged_by(PointerButton::Secondary)
        || response.dragged_by(PointerButton::Middle)
        || (response.dragged_by(PointerButton::Primary) && (modifier || !free))
    {
        let delta = response.drag_delta();
        camera.orbit(delta.x, delta.y, size.y);
    } else if response.dragged_by(PointerButton::Primary) {
        let delta = response.drag_delta();
        camera.pan(delta.x, delta.y, size.y);
    }
    let limits = (5.0, ground.radius() * 8.0);
    if response.hovered() {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        if scroll != 0.0 {
            camera.zoom((-scroll * 0.002).exp(), limits);
        }
        if pinch != 1.0 {
            camera.zoom(1.0 / pinch, limits);
        }
    }
    // The whole track, in the free camera only: the others stay on the aircraft until the user
    // leaves them from the controls
    if response.double_clicked() && free {
        *camera = fit(&ground, &track);
    }
    if response.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }

    let aircraft = pose_at(&ground, &track, flight, input.playhead);
    if view.applied != view.mode {
        // The camera of the new mode, from where the old one left it
        match view.mode {
            MapCamera::Free => {}
            MapCamera::Follow => camera.distance = camera.distance.min(FOLLOW_DISTANCE),
            MapCamera::Chase => {
                camera.distance = CHASE_DISTANCE;
                camera.pitch = CHASE_PITCH;
                view.offset = 0.0;
                view.heading = aircraft.map(|pose| pose.yaw);
                if let Some(pose) = aircraft {
                    camera.yaw = pose.yaw.rem_euclid(std::f32::consts::TAU);
                }
            }
        }
        view.applied = view.mode;
    }
    if let (Some(pose), true) = (aircraft, view.mode != MapCamera::Free) {
        camera.target = pose.position;
        if view.mode == MapCamera::Chase {
            let dt = ui.input(|i| i.stable_dt).min(0.1);
            let heading = view.heading.unwrap_or(pose.yaw);
            // What the user turned since the last frame turns the camera from the heading
            view.offset = camera.yaw - heading;
            let share = 1.0 - (-dt / CHASE_LAG).exp();
            let next = flight_scene::camera::turn_toward(heading, pose.yaw, share);
            view.heading = Some(next);
            camera.yaw = (next + view.offset).rem_euclid(std::f32::consts::TAU);
            let left = flight_scene::camera::turn_toward(next, pose.yaw, 1.0) - next;
            if left.abs() > 1e-3 && left.abs() < std::f32::consts::TAU - 1e-3 {
                ui.ctx().request_repaint();
            }
        }
        camera.keep_above(|eye| ground.ground_at_local(eye), CLEARANCE);
    }
    let camera = *camera;

    let pixels_per_point = ui.ctx().pixels_per_point();
    let pixels = [
        (size.x * pixels_per_point).round().max(1.0) as u32,
        (size.y * pixels_per_point).round().max(1.0) as u32,
    ];
    let frame = Frame {
        aircraft,
        home: home_at(&ground, flight, input.playhead),
        ground,
        track: track.clone(),
        shown: input.shown,
        camera,
        size: pixels,
        style: style(pixels_per_point),
    };
    painter.add(egui_wgpu::Callback::new_paint_callback(
        rect,
        SceneCallback {
            id: view.id,
            host_frame: ui.ctx().cumulative_pass_nr(),
            frame,
        },
    ));

    let pointer = response
        .interact_pointer_pos()
        .filter(|_| response.clicked());
    let hover = response.hover_pos().filter(|_| !response.dragged());
    let picked = |at: Pos2| pick(&camera, &track, rect, at, input.shown);
    if let Some(at) = pointer {
        return picked(at);
    }
    if hover.and_then(picked).is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    None
}

/// A line of text in the middle of the view
fn note(painter: &egui::Painter, rect: Rect, text: &str) {
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(13.0),
        theme::ink_3(),
    );
}

/// The camera that shows the whole track, from the south
fn fit(ground: &Ground, track: &Track) -> OrbitCamera {
    let points = &track.points;
    if points.is_empty() {
        return OrbitCamera::fit(ground.center(), ground.radius() * 0.6);
    }
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for p in points {
        for axis in 0..3 {
            lo[axis] = lo[axis].min(p.position[axis].min(p.ground));
            hi[axis] = hi[axis].max(p.position[axis]);
        }
    }
    let center = [
        (lo[0] + hi[0]) / 2.0,
        (lo[1] + hi[1]) / 2.0,
        (lo[2] + hi[2]) / 2.0,
    ];
    let half = [
        (hi[0] - lo[0]) / 2.0,
        (hi[1] - lo[1]) / 2.0,
        (hi[2] - lo[2]) / 2.0,
    ];
    let radius = (half[0] * half[0] + half[1] * half[1] + half[2] * half[2]).sqrt();
    OrbitCamera::fit(center, radius.max(40.0))
}

fn pick(
    camera: &OrbitCamera,
    track: &Track,
    rect: Rect,
    pointer: Pos2,
    shown: TrackShown,
) -> Option<f64> {
    let size = [rect.width(), rect.height()];
    let shows = |t: f64| match shown {
        TrackShown::All => true,
        TrackShown::Until(until) => t <= until,
        TrackShown::Trail { now, seconds } => t <= now && t >= now - seconds,
        TrackShown::Hidden => false,
    };
    track
        .points
        .iter()
        .filter(|p| shows(p.t))
        .filter_map(|p| {
            let [x, y] = camera.project(p.position, size)?;
            Some((p.t, (rect.min + egui::vec2(x, y)).distance(pointer)))
        })
        .filter(|&(_, d)| d <= PICK_DISTANCE)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(t, _)| t)
}

fn rgba(color: Color32) -> [u8; 4] {
    color.to_srgba_unmultiplied()
}

/// The scene in the theme's colors
fn style(pixels_per_point: f32) -> Style {
    Style {
        background: rgba(theme::bg()),
        ground: rgba(theme::panel()),
        // The imagery is dark and busy in both themes, like the satellite map
        casing: rgba(theme::DARK.sunken),
        // The aircraft and its camera as the attitude panel draws them
        aircraft: super::attitude::aircraft_colors(),
        camera: rgba(theme::accent()),
        home: rgba(theme::warning()),
        stem: [0xf4, 0xf5, 0xf7, 0xb0],
        line_width: 3.5 * pixels_per_point,
        curtain: 0.32,
        model_pixels: 24.0 * pixels_per_point,
    }
}

/// The aircraft at a time, in the scene: on the track, smoothed as it is
fn pose_at(ground: &Ground, track: &Track, flight: &FlightLog, t: f64) -> Option<Pose> {
    let value = |channel| flight.value_at(channel, t).filter(|v| !v.is_nan());
    let (lat, lon) = (value(Channel::Latitude)?, value(Channel::Longitude)?);
    let height =
        value(Channel::HeightAboveTakeoff).map_or_else(|| ground.ground_at(lat, lon), |h| h as f32);
    let angle = |a| value(Channel::Attitude(a)).map_or(0.0, |v| (v as f32).to_radians());
    Some(Pose {
        position: track
            .position_at(t)
            .unwrap_or_else(|| ground.position(lat, lon, height)),
        yaw: angle(Angle::Yaw),
        pitch: angle(Angle::Pitch),
        roll: angle(Angle::Roll),
        gimbal: value(Channel::Gimbal(Angle::Pitch))
            .zip(value(Channel::Gimbal(Angle::Yaw)))
            .map(|(pitch, yaw)| ((pitch as f32).to_radians(), (yaw as f32).to_radians())),
    })
}

/// The home point at a time, on the ground
fn home_at(ground: &Ground, flight: &FlightLog, t: f64) -> Option<[f32; 3]> {
    let value = |channel| flight.value_at(channel, t).filter(|v| !v.is_nan());
    let (lat, lon) = (
        value(Channel::HomeLatitude)?,
        value(Channel::HomeLongitude)?,
    );
    Some(ground.position(lat, lon, ground.ground_at(lat, lon)))
}

/// Draws the scene's image in `prepare`, then copies it into egui's frame in `paint`
struct SceneCallback {
    id: u64,
    host_frame: u64,
    frame: Frame,
}

impl egui_wgpu::CallbackTrait for SceneCallback {
    fn prepare(
        &self,
        device: &egui_wgpu::wgpu::Device,
        queue: &egui_wgpu::wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut egui_wgpu::wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<egui_wgpu::wgpu::CommandBuffer> {
        // Put there by `install_map_renderer` when the host started
        if let Some(renderer) = resources.get_mut::<Renderer>() {
            renderer.prepare(
                device,
                queue,
                encoder,
                self.id,
                self.host_frame,
                &self.frame,
            );
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut egui_wgpu::wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(renderer) = resources.get::<Renderer>() {
            renderer.paint(render_pass, self.id);
        }
    }
}

/// The ground of the flight's area: its elevation and imagery fetched and put together
fn load(
    flight: &FlightLog,
    elevation: Option<TileServer>,
    imagery: Option<TileServer>,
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
        }
        .unwrap_or_else(|| Heightmap::flat(area, GRID));
        let imagery = match &imagery {
            Some(server) => {
                let z = area.zoom_for(IMAGERY_PIXELS, f64::from(server.tile_size), server.max_zoom);
                let tiles: Vec<(TileId, Vec<u8>)> = fetch(area.tiles(z), &server.url)
                    .await
                    .into_iter()
                    .filter_map(|(id, bytes)| Some((id, bytes.ok()?)))
                    .collect();
                Imagery::mosaic(area, z, &tiles)
            }
            None => None,
        };
        Ok(Ground::new(area, heightmap, imagery, takeoff))
    }
}

/// The heights of the area, from the highest zoom whose tiles are all there
async fn heights(area: Area, server: &TileServer) -> Option<Heightmap> {
    let first = area.zoom_for(
        ELEVATION_PIXELS,
        f64::from(server.tile_size),
        server.max_zoom,
    );
    let mut best: Option<ElevationTiles> = None;
    for z in (first.saturating_sub(FALLBACKS)..=first).rev() {
        let mut tiles = ElevationTiles::new(z);
        let mut complete = true;
        for (id, bytes) in fetch(area.tiles(z), &server.url).await {
            if bytes.and_then(|bytes| tiles.add(id, &bytes)).is_err() {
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
    best.map(|tiles| Heightmap::sample(&tiles, area, GRID))
}

/// The tiles from a server, a few at a time, in the order asked
async fn fetch(tiles: Vec<TileId>, template: &str) -> Vec<(TileId, Result<Vec<u8>, String>)> {
    let mut fetched = Vec::with_capacity(tiles.len());
    for batch in tiles.chunks(PARALLEL) {
        let (sender, receiver) = async_channel::unbounded();
        for (index, id) in batch.iter().enumerate() {
            let sender = sender.clone();
            ehttp::fetch(ehttp::Request::get(id.url(template)), move |result| {
                let bytes = result.and_then(|response| {
                    if response.ok {
                        Ok(response.bytes)
                    } else {
                        Err(format!("{} {}", response.status, response.status_text))
                    }
                });
                // The receiver waits for every tile
                let _ = sender.try_send((index, bytes));
            });
        }
        drop(sender);
        let mut results: Vec<Option<Result<Vec<u8>, String>>> = vec![None; batch.len()];
        while let Ok((index, bytes)) = receiver.recv().await {
            results[index] = Some(bytes);
        }
        for (id, result) in batch.iter().zip(results) {
            fetched.push((*id, result.unwrap_or_else(|| Err("no answer".to_owned()))));
        }
    }
    fetched
}
