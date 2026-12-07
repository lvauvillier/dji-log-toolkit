//! The map in 3D: the ground of the flight's area from the elevation tiles, the aerial imagery
//! draped on it, the track at its height and the aircraft as it was turned, drawn by
//! `flight-scene` into an image of its own. The tiles are fetched once per flight, off the UI
//! thread. As on web maps, the user pans with a drag, zooms with the wheel or a pinch, and turns
//! and tilts the camera with a drag and Shift, Ctrl or Cmd, or with the right button, panning
//! within the flight's area only. The follow and chase cameras stay on the aircraft: there a
//! drag turns and tilts. Rings of land go on to the horizon, where they fade into the
//! background; each comes as soon as its tiles are there, then its buildings.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use egui::{Align2, Color32, CursorIcon, PointerButton, Pos2, Rect, Sense, Ui};
use flight_model::{Angle, Channel, FlightLog};
use flight_scene::geo::{mercator_inverse, Area, TileId};
use flight_scene::imagery::Imagery;
use flight_scene::terrain::{ElevationTiles, Heightmap};
use flight_scene::{
    Buildings, Footprint, Frame, Ground, OrbitCamera, PathPoint, Pose, Renderer, Ring, Style,
    Track, TrackShown,
};

use super::map::{MapCamera, TileServer};
use crate::jobs::Jobs;
use crate::theme;

/// Pixels of imagery across the area, at most: a texture every GPU takes
const IMAGERY_PIXELS: f64 = 2048.0;
/// Pixels of elevation across the area, at most
const ELEVATION_PIXELS: f64 = 512.0;
/// Rings of land around the area, each three times as wide as the last, and the pixels of
/// elevation across each: the grid of a ring has about a hundred points on a side
const RINGS: usize = 3;
const RING_ELEVATION_PIXELS: f64 = 256.0;
/// The zoom of the vector tiles whose buildings are raised, and the walls' color: a light stone,
/// that reads on the imagery in both themes
const BUILDINGS_ZOOM: u8 = 14;
/// On each ring: the zoom of its vector tiles, the lowest that gives the heights, and the meters
/// a building must reach to be seen from that far
const RING_BUILDINGS: [(u8, f32); RINGS] = [(14, 0.0), (14, 12.0), (14, 40.0)];
/// Where the land fades into the background, in shares of the half width of the outer ring,
/// from the middle of the ground: its edge is gone before it shows
const FOG: [f32; 2] = [0.25, 0.9];
const WALLS: [u8; 4] = [0xe2, 0xde, 0xd6, 0xff];
/// Meters high of a building whose tiles don't tell
const BUILDING_HEIGHT: f32 = 8.0;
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
/// The tilt the free camera takes from a 2D map
const TILT: f32 = 0.7;
/// Seconds the buildings take to rise from the ground, or to sink into it
const RISE: f32 = 0.8;

/// How far the buildings have risen, from how far into their rise they are: fast, then slowing
/// down to their heights
fn rise(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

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
    /// The vector tiles, for the buildings
    vector: Option<TileServer>,
    jobs: Jobs<Result<Ground, String>>,
    /// The buildings of the ground and of its rings, as they come, for the ground they stand on
    building_jobs: Jobs<(usize, Buildings)>,
    /// each with how far it has risen since it came, from 0 to 1
    buildings: Vec<(Arc<Buildings>, f32)>,
    /// Whether the buildings are shown, and how far they have risen since they were shown, or sunk
    /// since they were hidden, from 0 to 1
    pub show_buildings: bool,
    risen: f32,
    /// The tiles of the rings around a ground, all fetched at once once it is there, for the
    /// ground they surround; each ring is built on the one inside it, as soon as their tiles are
    /// there
    ring_jobs: Jobs<RingTiles>,
    ring_tiles: Vec<Option<RingTiles>>,
    rings: Vec<Arc<Ring>>,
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
    /// While the map goes from 2D to 3D or back: another camera, and the share of it in the
    /// camera drawn; the user doesn't move the camera meanwhile
    pub(super) blend: Option<(OrbitCamera, f32)>,
    /// The camera last drawn
    drawn: Option<OrbitCamera>,
}

impl SceneView {
    pub fn new(
        ctx: &egui::Context,
        elevation: Option<TileServer>,
        imagery: Option<TileServer>,
        vector: Option<TileServer>,
    ) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        SceneView {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            elevation,
            imagery,
            vector,
            jobs: Jobs::new(ctx),
            building_jobs: Jobs::new(ctx),
            buildings: Vec::new(),
            show_buildings: true,
            risen: 1.0,
            ring_jobs: Jobs::new(ctx),
            ring_tiles: Vec::new(),
            rings: Vec::new(),
            flight: None,
            status: Status::Loading,
            track: None,
            camera: None,
            mode: MapCamera::default(),
            applied: MapCamera::default(),
            heading: None,
            offset: 0.0,
            blend: None,
            drawn: None,
        }
    }

    /// The ground shown, once fetched
    pub(super) fn ground(&self) -> Option<&Arc<Ground>> {
        match &self.status {
            Status::Ready(ground) => Some(ground),
            _ => None,
        }
    }

    /// The camera last drawn
    pub(super) fn drawn_camera(&self) -> Option<OrbitCamera> {
        self.drawn
    }

    /// Looking straight down at a position, north up, at a map's scale on a view `height` points
    /// high, as a 2D map shows it
    pub(super) fn top_camera(
        &self,
        (lat, lon): (f64, f64),
        meters_per_point: f32,
        height: f32,
    ) -> Option<OrbitCamera> {
        let ground = self.ground()?;
        let target = ground.position(lat, lon, ground.ground_at(lat, lon));
        let distance = OrbitCamera::distance_for(meters_per_point, height);
        // Not so far that the view leaves the scene behind
        Some(OrbitCamera::top(
            target,
            distance.min(ground.radius() * 40.0),
        ))
    }

    /// Where a camera looks, and its scale on a view `height` points high, for a 2D map
    pub(super) fn map_view(&self, camera: &OrbitCamera, height: f32) -> Option<((f64, f64), f32)> {
        let ground = self.ground()?;
        let at = ground
            .local
            .to_geo(f64::from(camera.target[0]), f64::from(camera.target[1]));
        Some((at, camera.meters_per_point(height)))
    }

    /// The free camera tilted from one looking down: over the same point of the flight's area,
    /// as far, north up
    pub(super) fn tilt_from(&mut self, top: &OrbitCamera) {
        let Some(ground) = self.ground().cloned() else {
            return;
        };
        let target = within_area(&ground, top.target);
        self.camera = Some(OrbitCamera {
            target: [target[0], target[1], ground.ground_at_local(target)],
            yaw: 0.0,
            pitch: TILT,
            distance: top.distance.clamp(5.0, ground.radius() * 8.0),
        });
    }

    /// Whether the ground or the rings around it are being fetched
    pub fn is_loading(&self) -> bool {
        self.flight.is_some() && matches!(self.status, Status::Loading)
            || self.ring_jobs.is_busy()
            || self.building_jobs.is_busy()
            || self.is_moving()
    }

    /// Whether buildings are rising or sinking
    fn is_moving(&self) -> bool {
        let target = if self.show_buildings { 1.0 } else { 0.0 };
        self.risen != target || self.show_buildings && self.buildings.iter().any(|(_, r)| *r < 1.0)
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
        view.rings = Vec::new();
        view.ring_tiles = Vec::new();
        view.buildings = Vec::new();
        view.jobs
            .spawn(load(flight, view.elevation.clone(), view.imagery.clone()));
    }
    for ended in view.jobs.poll() {
        view.status = match ended {
            Ok(Ok(ground)) => {
                let ground = Arc::new(ground);
                if let Some(vector) = &view.vector {
                    view.building_jobs
                        .spawn(load_buildings(ground.clone(), vector.clone()));
                }
                let mut area = ground.heightmap.area;
                for index in 0..RINGS {
                    area = Ring::around(area);
                    view.ring_jobs.spawn(load_ring_tiles(
                        Arc::as_ptr(&ground) as usize,
                        index,
                        area,
                        view.elevation.clone(),
                        view.imagery.clone(),
                    ));
                }
                view.ring_tiles = (0..RINGS).map(|_| None).collect();
                Status::Ready(ground)
            }
            Ok(Err(error)) | Err(error) => Status::Failed(error),
        };
    }
    for ended in view.building_jobs.poll() {
        if let (Ok((of, buildings)), Status::Ready(ground)) = (ended, &view.status) {
            if of == Arc::as_ptr(ground) as usize && !buildings.mesh.indices.is_empty() {
                view.buildings.push((Arc::new(buildings), 0.0));
            }
        }
    }
    for ended in view.ring_jobs.poll() {
        // Those of the ground shown only: another flight may have been opened meanwhile
        if let (Ok(tiles), Status::Ready(ground)) = (ended, &view.status) {
            if tiles.of == Arc::as_ptr(ground) as usize {
                if let Some(slot) = view.ring_tiles.get_mut(tiles.index) {
                    *slot = Some(tiles);
                }
            }
        }
    }
    if let Status::Ready(ground) = &view.status {
        // Each ring as soon as its tiles and the ring inside it are there
        while let Some(tiles) = view
            .ring_tiles
            .get_mut(view.rings.len())
            .and_then(Option::take)
        {
            let inside = view
                .rings
                .last()
                .map_or(&ground.heightmap, |ring| &ring.heightmap);
            let ring = Arc::new(Ring::new(
                ground,
                inside,
                tiles.elevation.as_ref(),
                tiles.imagery,
            ));
            if let Some(vector) = &view.vector {
                view.building_jobs.spawn(load_ring_buildings(
                    ground.clone(),
                    ring.clone(),
                    vector.clone(),
                    RING_BUILDINGS[tiles.index],
                ));
            }
            view.rings.push(ring);
        }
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
    let still = view.blend.is_some();
    if still {
        // The map goes from 2D to 3D or back: no move of the user's
    } else if response.dragged_by(PointerButton::Secondary)
        || response.dragged_by(PointerButton::Middle)
        || (response.dragged_by(PointerButton::Primary) && (modifier || !free))
    {
        let delta = response.drag_delta();
        camera.orbit(delta.x, delta.y, size.y);
    } else if response.dragged_by(PointerButton::Primary) {
        let delta = response.drag_delta();
        camera.pan(delta.x, delta.y, size.y);
        // Within the flight's area: the land around it is only there to be seen
        camera.target = within_area(&ground, camera.target);
    }
    let limits = (5.0, ground.radius() * 8.0);
    if response.hovered() && !still {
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
    if response.double_clicked() && free && !still {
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
    let camera = match view.blend {
        Some((other, share)) => camera.between(&other, share),
        None => *camera,
    };
    view.drawn = Some(camera);

    // The buildings rise as they come and as they are shown, and sink as they are hidden
    if view.is_moving() {
        let step = ui.input(|i| i.stable_dt).min(0.1) / RISE;
        let target = if view.show_buildings { 1.0 } else { 0.0 };
        view.risen += (target - view.risen).clamp(-step, step);
        for (_, risen) in &mut view.buildings {
            *risen = (*risen + step).min(1.0);
        }
        ui.ctx().request_repaint();
    }

    let pixels_per_point = ui.ctx().pixels_per_point();
    let pixels = [
        (size.x * pixels_per_point).round().max(1.0) as u32,
        (size.y * pixels_per_point).round().max(1.0) as u32,
    ];
    let (width, height) = ground.area.size();
    let outer = (width.min(height) / 2.0) as f32 * 3f32.powi(RINGS as i32);
    let frame = Frame {
        aircraft,
        home: home_at(&ground, flight, input.playhead),
        fog: Some(FOG.map(|share| share * outer)),
        ground,
        rings: view.rings.clone(),
        buildings: view
            .buildings
            .iter()
            .map(|(buildings, risen)| (buildings.clone(), rise(risen.min(view.risen))))
            .filter(|(_, risen)| *risen > 0.0)
            .collect(),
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

/// A point of the scene moved into the flight's area, at its height
fn within_area(ground: &Ground, point: [f32; 3]) -> [f32; 3] {
    let (south_west, north_east) = (
        ground.position(ground.area.south, ground.area.west, 0.0),
        ground.position(ground.area.north, ground.area.east, 0.0),
    );
    [
        point[0].clamp(south_west[0], north_east[0]),
        point[1].clamp(south_west[1], north_east[1]),
        point[2],
    ]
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

/// The aircraft at a time, in the scene: on the track, smoothed as it is; a ghost where the log
/// lost it, between the points around the break
fn pose_at(ground: &Ground, track: &Track, flight: &FlightLog, t: f64) -> Option<Pose> {
    // Where the log lost the aircraft: on the dashes across the break, its angles guessed too
    let located = track.locate(t);
    let ghost = located.is_some_and(|(_, lost)| lost.is_some());
    let value = |channel| {
        if ghost {
            flight.value_guessed_at(channel, t)
        } else {
            flight.value_at(channel, t)
        }
        .filter(|v| !v.is_nan())
    };
    let position = match located {
        Some((position, _)) => position,
        None => {
            let (lat, lon) = (value(Channel::Latitude)?, value(Channel::Longitude)?);
            let height = value(Channel::HeightAboveTakeoff)
                .map_or_else(|| ground.ground_at(lat, lon), |h| h as f32);
            ground.position(lat, lon, height)
        }
    };
    let angle = |a| value(Channel::Attitude(a)).map_or(0.0, |v| (v as f32).to_radians());
    Some(Pose {
        position,
        yaw: angle(Angle::Yaw),
        pitch: angle(Angle::Pitch),
        roll: angle(Angle::Roll),
        gimbal: value(Channel::Gimbal(Angle::Pitch))
            .zip(value(Channel::Gimbal(Angle::Yaw)))
            .map(|(pitch, yaw)| ((pitch as f32).to_radians(), (yaw as f32).to_radians())),
        ghost,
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
            Some(server) => mosaic(area, server).await,
            None => None,
        };
        Ok(Ground::new(area, heightmap, imagery, takeoff))
    }
}

/// The tiles of a ring of land around a ground: its elevation and imagery, from tiles of its own
/// zooms
struct RingTiles {
    /// The ground it surrounds, and its place from the nearest ring out
    of: usize,
    index: usize,
    elevation: Option<ElevationTiles>,
    imagery: Option<Imagery>,
}

async fn load_ring_tiles(
    of: usize,
    index: usize,
    area: Area,
    elevation: Option<TileServer>,
    imagery: Option<TileServer>,
) -> RingTiles {
    let elevation = match &elevation {
        Some(server) => elevation_tiles(area, server, RING_ELEVATION_PIXELS).await,
        None => None,
    };
    let imagery = match &imagery {
        Some(server) => mosaic(area, server).await,
        None => None,
    };
    RingTiles {
        of,
        index,
        elevation,
        imagery,
    }
}

/// The buildings of the vector tiles over the ground's area
async fn load_buildings(ground: Arc<Ground>, vector: TileServer) -> (usize, Buildings) {
    let area = ground.area;
    let z = BUILDINGS_ZOOM.min(vector.max_zoom);
    let mut footprints = Vec::new();
    for (id, bytes) in fetch(area.tiles(z), &vector.url).await {
        if let Ok(bytes) = bytes {
            footprints.extend(building_footprints(id, bytes, area, None, 0.0));
        }
    }
    let buildings = Buildings::new(&ground, &footprints, WALLS);
    (Arc::as_ptr(&ground) as usize, buildings)
}

/// The buildings of the vector tiles over a ring, at least `lowest` meters high: those of its
/// hole are the ground's or the inner ring's
async fn load_ring_buildings(
    ground: Arc<Ground>,
    ring: Arc<Ring>,
    vector: TileServer,
    (z, lowest): (u8, f32),
) -> (usize, Buildings) {
    let (area, hole) = (ring.area, ring.hole);
    let z = z.min(vector.max_zoom);
    // Not the tiles all in the hole
    let tiles: Vec<TileId> = area
        .tiles(z)
        .into_iter()
        .filter(|id| {
            let n = f64::from(1u32 << z);
            let (north, west) = mercator_inverse(f64::from(id.x) / n, f64::from(id.y) / n);
            let (south, east) = mercator_inverse(f64::from(id.x + 1) / n, f64::from(id.y + 1) / n);
            !(south >= hole.south && north <= hole.north && west >= hole.west && east <= hole.east)
        })
        .collect();
    let mut footprints = Vec::new();
    for (id, bytes) in fetch(tiles, &vector.url).await {
        if let Ok(bytes) = bytes {
            footprints.extend(building_footprints(id, bytes, area, Some(hole), lowest));
        }
    }
    let buildings = Buildings::on_ring(&ground, &ring, &footprints, WALLS);
    (Arc::as_ptr(&ground) as usize, buildings)
}

/// The buildings of a vector tile in the OpenMapTiles schema that stand in the area and not in
/// its hole, at least `lowest` meters high: each part cut at the tile's edge, where the next
/// tile takes it on
fn building_footprints(
    id: TileId,
    bytes: Vec<u8>,
    area: Area,
    hole: Option<Area>,
    lowest: f32,
) -> Vec<Footprint> {
    use mvt_reader::feature::Value;

    let Ok(reader) = mvt_reader::Reader::new(bytes) else {
        return Vec::new();
    };
    let Some(layer) = reader
        .get_layer_metadata()
        .ok()
        .and_then(|layers| layers.into_iter().find(|l| l.name == "building"))
    else {
        return Vec::new();
    };
    let Ok(features) = reader.get_features(layer.layer_index) else {
        return Vec::new();
    };
    let extent = f64::from(layer.extent.max(1));
    let tiles = f64::from(1u32 << id.z);
    let number = |value: Option<&Value>| match value? {
        Value::Float(v) => Some(f64::from(*v)),
        Value::Double(v) => Some(*v),
        Value::Int(v) | Value::SInt(v) => Some(*v as f64),
        Value::UInt(v) => Some(*v as f64),
        _ => None,
    };
    let mut footprints = Vec::new();
    for feature in features {
        let properties = feature.properties.unwrap_or_default();
        if properties.get("hide_3d") == Some(&Value::Bool(true)) {
            continue;
        }
        let height = number(properties.get("render_height")).map_or(BUILDING_HEIGHT, |h| h as f32);
        if height < lowest {
            continue;
        }
        let min_height = number(properties.get("render_min_height")).map_or(0.0, |h| h as f32);
        let polygons = match feature.geometry {
            geo_types::Geometry::Polygon(polygon) => vec![polygon],
            geo_types::Geometry::MultiPolygon(polygons) => polygons.0,
            _ => continue,
        };
        for polygon in polygons {
            let ring: Vec<[f64; 2]> = polygon
                .exterior()
                .coords()
                .map(|c| [f64::from(c.x), f64::from(c.y)])
                .collect();
            let ring = clip_to_square(&ring, extent);
            let outline: Vec<(f64, f64)> = ring
                .iter()
                .map(|&[x, y]| {
                    mercator_inverse(
                        (f64::from(id.x) + x / extent) / tiles,
                        (f64::from(id.y) + y / extent) / tiles,
                    )
                })
                .collect();
            let within = |area: &Area, (lat, lon): (f64, f64)| {
                (area.south..=area.north).contains(&lat) && (area.west..=area.east).contains(&lon)
            };
            // A building on the edge of the hole is the one of what the ring surrounds
            let inside = outline.iter().any(|&p| within(&area, p))
                && !hole.is_some_and(|hole| outline.iter().any(|&p| within(&hole, p)));
            if outline.len() >= 3 && inside {
                footprints.push(Footprint {
                    outline,
                    height,
                    min_height,
                });
            }
        }
    }
    footprints
}

/// A polygon cut to the square from 0 to `side`, by each of its edges in turn
fn clip_to_square(polygon: &[[f64; 2]], side: f64) -> Vec<[f64; 2]> {
    let mut points = polygon.to_vec();
    if points.first() == points.last() {
        points.pop();
    }
    // Inside of an edge: an axis, a limit, and whether the inside is below it
    for (axis, limit, below) in [
        (0, 0.0, false),
        (0, side, true),
        (1, 0.0, false),
        (1, side, true),
    ] {
        let inside = |p: [f64; 2]| {
            if below {
                p[axis] <= limit
            } else {
                p[axis] >= limit
            }
        };
        let cut = |a: [f64; 2], b: [f64; 2]| {
            let t = (limit - a[axis]) / (b[axis] - a[axis]);
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
        };
        let mut kept = Vec::with_capacity(points.len() + 4);
        for i in 0..points.len() {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            match (inside(a), inside(b)) {
                (true, true) => kept.push(b),
                (true, false) => kept.push(cut(a, b)),
                (false, true) => {
                    kept.push(cut(a, b));
                    kept.push(b);
                }
                (false, false) => {}
            }
        }
        points = kept;
        if points.is_empty() {
            break;
        }
    }
    points
}

/// The imagery of an area, at the highest zoom that keeps it within [`IMAGERY_PIXELS`]
async fn mosaic(area: Area, server: &TileServer) -> Option<Imagery> {
    let z = area.zoom_for(IMAGERY_PIXELS, f64::from(server.tile_size), server.max_zoom);
    let tiles: Vec<(TileId, Vec<u8>)> = fetch(area.tiles(z), &server.url)
        .await
        .into_iter()
        .filter_map(|(id, bytes)| Some((id, bytes.ok()?)))
        .collect();
    Imagery::mosaic(area, z, &tiles)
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
    best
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_building_is_cut_at_the_edge_of_its_tile() {
        // A square astride the right edge of a tile of 4096
        let square = [
            [4000.0, 100.0],
            [4200.0, 100.0],
            [4200.0, 300.0],
            [4000.0, 300.0],
        ];
        let cut = clip_to_square(&square, 4096.0);
        assert_eq!(cut.len(), 4);
        assert!(cut.iter().all(|p| p[0] <= 4096.0));
        assert!(cut.iter().any(|p| p[0] == 4096.0));
        // Out of the tile: nothing
        let out = [[5000.0, 0.0], [5100.0, 0.0], [5100.0, 100.0]];
        assert!(clip_to_square(&out, 4096.0).is_empty());
    }
}
