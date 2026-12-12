//! The map's scene: the land around the camera from elevation tiles, with aerial imagery or the
//! map painted from vector tiles draped on it, the buildings near where it looks, the track at
//! its height and the aircraft as it was turned, drawn by `flight-scene` into an image of its
//! own. As on web maps, the tiles are chosen from the camera each frame, fetched as the view
//! needs them, the nearest first, and forgotten once no longer seen: the view starts over the
//! flight and goes anywhere, the land fading into the background toward the horizon. The user
//! pans with a drag, zooms with the wheel or a pinch toward the pointer, and turns and tilts
//! the camera with a drag and Shift, Ctrl or Cmd, or with the right button, never under the
//! land. The follow camera stays on the aircraft and turns with it: there a drag turns and
//! tilts; the FPV camera is the aircraft's, a drag looking around from its place until it is let
//! go, when the view turns back to where the camera looked. The map in 2D is the same scene with the camera
//! tilted all the way up, looking straight down: as it nears the top the buildings sink into
//! the ground and the curtain under the track fades. The user tilts to it and away from it as
//! to any tilt.
//!
//! The scene is measured as the 2D map is, in Web Mercator, in meters at the scale of where the
//! camera looks: its frame is set there again each frame, the land, the buildings and the track
//! each in a frame of their own placed in it, and heights are above the sea. The tiles are the
//! world's, not the flight's: they stay from one flight to the next.
//!
//! The land's heights are those of its tiles, as drawn: the curtain's foot, the home point and
//! the names stand on the land drawn there, else on the tiles kept along the track, and are
//! placed again as it changes. The flight shows once the land at its takeoff came, which its
//! heights are above; the map shows from the first frame.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use egui::{CursorIcon, PointerButton, Pos2, Rect, Sense, Ui};
use flight_model::FlightLog;
use flight_scene::camera::TOP;
use flight_scene::geo::{mercator, Local};
use flight_scene::globe::{self, Globe};
use flight_scene::math;
use flight_scene::tiles::Sight;
use flight_scene::vector::style::Palette;
use flight_scene::{
    FlightArc, FlightLayer, Frame, OrbitCamera, PathPoint, Renderer, Track, TrackShown,
};

use self::flown::Flown;
use self::store::{Skin, Sources, Store};
use super::map::{Basemap, MapCamera, TileServer};
use crate::theme;

mod coast;
pub(crate) mod fetch;
mod flown;
mod labels;
mod look;
mod overlay;
mod store;
mod traffic;

/// How far the land goes from the camera's target before it is gone into the background, in
/// times the camera's distance, and in meters at the least and at the most; and where it
/// starts to fade, in shares of that and in times the distance at the least: never in view from
/// the top
const HORIZON: (f32, f32, f32) = (14.0, 4000.0, 100_000_000.0);
const FADE: (f32, f32) = (0.3, 1.2);
/// The nearest the camera goes to its target, in meters; the farthest, the whole globe in the
/// view (`globe::farthest`)
const NEAREST: f32 = 5.0;
/// Seconds the follow camera takes to turn most of the way to the aircraft's heading: it
/// follows the turns without the jitter of the heading
const TURN_LAG: f32 = 0.5;
/// The farthest the follow camera starts from the aircraft, in meters
const FOLLOW_DISTANCE: f32 = 200.0;
/// Meters ahead of the aircraft the FPV camera looks at, and its tilt down where the log has no
/// gimbal; its steepest tilt down, short of the top, where the scene would flatten as a 2D map
const FPV_AHEAD: f32 = 100.0;
/// The field of view on the height of the view: a drag of the view's height turns it by as much
const FOV_PER_POINT: f32 = flight_scene::FOV_Y;
const FPV_PITCH: f32 = 0.1;
const FPV_STEEPEST: f32 = TOP - 2.0 * FLAT;
/// Meters the FPV camera keeps above the land under it, where the aircraft would be under it
const FPV_CLEARANCE: f32 = 1.5;
/// Seconds the FPV view takes to turn most of the way back to the aircraft's camera once let go
const FPV_BACK: f32 = 0.12;
/// Meters the pilot stands behind the takeoff, against the aircraft's heading there, and the
/// height of their eyes above the land
const PILOT_BACK: f32 = 8.0;
const PILOT_EYES: f32 = 1.7;
/// The aircraft's width from the pilot's eyes, in meters: as wide as a folding DJI aircraft
/// with its propellers, seen at its size
const AIRCRAFT_WIDTH: f32 = 0.45;
/// Meters the camera keeps above the ground under it
const CLEARANCE: f32 = 4.0;
/// The tilt the camera takes from a 2D map
const TILT: f32 = 0.7;
/// Radians under the top where the buildings start to sink and the curtain to fade
const FLATTEN: f32 = 0.25;
/// Radians under the top where the camera is taken as looking straight down, and where a
/// tilt let go so near the top ends at the top
const FLAT: f32 = 0.01;
const SNAP: f32 = 0.06;
/// Seconds from 2D to 3D or back
const GLIDE: f64 = 1.2;
/// Seconds the camera takes to fly to the whole track, at the least
const FLY: f64 = 1.2;
/// The pace of a flight along an arc, in its lengths a second, as web maps fly; and the longest
/// it takes, in seconds, from across the world
const ARC_PACE: f64 = 1.2;
const LONGEST_FLY: f64 = 5.0;
/// Seconds the view takes from one camera to another
const SWITCH: f64 = 0.9;
/// Seconds a step of the zoom buttons takes
const STEP: f64 = 0.3;
/// How long the wheel or a pinch stops for, in seconds, before its next step starts another
/// zoom, as MapLibre's wheel
const ZOOM_END: f64 = 0.2;
/// How high the land under the pointer may be, as a share of the eye's height over the target,
/// for a zoom to keep its height: higher, the level of the target, as MapLibre's
const ZOOM_HIGHEST: f32 = 0.9;

/// How flat the scene is drawn for a tilt: 0 as it stands, 1 from the top, as a 2D map
fn flatness(pitch: f32) -> f32 {
    let t = ((pitch - (TOP - FLATTEN)) / (FLATTEN - FLAT)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn ease_in_out(t: f64) -> f64 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// The camera tilting to 2D or to 3D, as on web maps; the user doesn't move it meanwhile
#[derive(Debug, Clone, Copy, PartialEq)]
struct Glide {
    /// When it started: at its first frame
    started: Option<f64>,
    /// The tilt it started from, and the one it goes to
    pitch: (f32, f32),
    /// The turn it started from and the one it goes to; none leaves the turn as it is
    yaw: Option<(f32, f32)>,
}
/// The camera flying to another view, as web maps ease to one: its target in a line, its distance
/// by the same factor at each step, its turn the short way round. The user's first move stops it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fly {
    /// When it started: at its first frame
    started: Option<f64>,
    from: OrbitCamera,
    to: OrbitCamera,
    /// How long it takes
    seconds: f64,
    /// Only nearer or further: the rest of the camera goes on moving as it does, with the
    /// aircraft or the user
    zoom_only: bool,
    /// Up, across and down to a place far from where it starts; none goes in a line
    arc: Option<FlightArc>,
}

impl Fly {
    /// A flight to a camera far or near: along an arc where it goes across the land, as long
    /// as the arc is
    fn to(from: OrbitCamera, to: OrbitCamera, farthest: f32) -> Fly {
        let arc = FlightArc::new(&from, &to, farthest);
        let seconds = arc.map_or(FLY, |arc| (arc.length() / ARC_PACE).clamp(FLY, LONGEST_FLY));
        Fly {
            started: None,
            from,
            to,
            seconds,
            zoom_only: false,
            arc,
        }
    }
}

/// Seconds the buildings take to rise from the ground, or to sink into it
const RISE: f32 = 0.8;
/// The meters per point at the target beyond which the buildings are specks, sunk and not
/// fetched: about the zoom 13 of web maps in middle latitudes, 3.8 km away in a view 640 points
/// high, looking straight down
const BUILDINGS_SCALE: f32 = 5.0;

/// How far the buildings have risen, from how far into their rise they are: fast, then slowing
/// down to their heights
fn rise(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// The 3D view's state between frames
pub struct SceneView {
    /// Names its image in the renderer
    id: u64,
    elevation: Option<TileServer>,
    imagery: Option<TileServer>,
    /// The vector tiles, for the buildings
    vector: Option<TileServer>,
    /// Whether the buildings are shown, and how far they have risen since they were shown, or sunk
    /// since they were hidden, from 0 to 1
    pub show_buildings: bool,
    risen: f32,
    /// Whether the view is near enough for the buildings, as last drawn
    buildings_near: bool,
    /// What the land is painted with
    pub basemap: Basemap,
    /// The tiles of the land around the camera, and its buildings, each with how far it has
    /// risen since it came, from 0 to 1
    store: Store,
    /// The flight opened, and its layer over the map: none without a position
    opened: Option<Arc<FlightLog>>,
    flight: Option<Flown>,
    /// Whether the user moved the camera since the flight was opened: else it flies to the
    /// flight once it is drawn
    moved: bool,
    /// The farthest the camera goes from its target on the view as last drawn
    farthest: f32,
    camera: Option<OrbitCamera>,
    /// The frame the cameras are in: around where the camera looked at the start of the frame,
    /// set there again each frame, so that the scene is measured at the scale of where the view
    /// is, and near it in full precision
    local: Local,
    /// How the camera moves with the aircraft, and the mode its camera was last set for
    pub mode: MapCamera,
    applied: MapCamera,
    /// The follow camera's heading, smoothed, and how far the user turned it from there
    heading: Option<f32>,
    offset: f32,
    /// While the camera tilts to 2D or to 3D, or turns north up
    glide: Option<Glide>,
    /// The names of the map, as they were in the last frames
    labels: labels::Labels,
    /// While the camera flies to the whole track, and whether it is asked to
    fly: Option<Fly>,
    fit: bool,
    /// Whether a new camera looks straight down, as a 2D map, or is tilted
    flat: bool,
    /// The tilt shown in the last frame: the camera's, or more where the land would have it
    /// under it. The camera keeps the user's, so that it comes back once away from the land.
    shown_pitch: Option<f32>,
    /// The camera shown in the last frame, and while the camera changes, the one shown when it
    /// changed and when the change started: the view eases from it to the new camera
    shown: Option<OrbitCamera>,
    switch: Option<(OrbitCamera, Option<f64>)>,
    /// How much the track, its curtain and the aircraft show, from 0 to 1: they fade out on
    /// the way into the aircraft's camera, and in on the way out
    outside: f32,
    /// In the FPV, how far a drag turned the view from the aircraft's camera, right and down,
    /// in radians: back to none once let go
    look: [f32; 2],
    /// While the wheel or a pinch zooms: the height of the land it zooms toward
    zooming: Option<Zooming>,
    /// The last moves of a pan, and once let go, the pan going on by itself
    pans: coast::Moves,
    coast: Option<coast::Coast>,
}

/// A zoom of the wheel or a pinch, from its first step until it stops for [`ZOOM_END`]
#[derive(Debug, Clone, Copy)]
struct Zooming {
    /// When its last step was, in seconds
    last: f64,
    /// The height of the land under the pointer at its first step, where it was there: the
    /// level each step finds the place under the pointer at, as MapLibre's terrain gestures
    height: Option<f32>,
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
            show_buildings: true,
            risen: 1.0,
            buildings_near: true,
            basemap: Basemap::default(),
            store: Store::new(ctx),
            opened: None,
            flight: None,
            moved: false,
            farthest: globe::farthest([1600.0, 1000.0]),
            camera: None,
            mode: MapCamera::default(),
            applied: MapCamera::default(),
            heading: None,
            offset: 0.0,
            glide: None,
            labels: labels::Labels::default(),
            fly: None,
            fit: false,
            flat: false,
            shown_pitch: None,
            shown: None,
            switch: None,
            outside: 1.0,
            look: [0.0; 2],
            zooming: None,
            pans: coast::Moves::default(),
            coast: None,
            local: Local::default(),
        }
    }

    /// The frame set again where the camera looks, the cameras kept and those it eases from or
    /// to moved into it
    fn follow_camera(&mut self) {
        let Some(camera) = self.camera else {
            return;
        };
        let from = self.local;
        let at = from.to_world(camera.target[0], camera.target[1]);
        // Back into the world: across the antimeridian, and short of the poles, where
        // Mercator stops at 85.05°
        let at = [at[0].rem_euclid(1.0), at[1].clamp(0.0, 1.0)];
        if at == from.world() {
            return;
        }
        let to = Local::at_world(at);
        // Each camera on its copy of the world nearest the new frame: the short way round
        let moved = |camera: &mut OrbitCamera| {
            let world = from.to_world(camera.target[0], camera.target[1]);
            let [x, y] = to.from_world(to.nearest([world[0], world[1].clamp(0.0, 1.0)]));
            camera.target[0] = x;
            camera.target[1] = y;
        };
        // A flight's ends were set in the frame it started from: their distances, in its
        // meters, widened as what they look at, to the new frame's. Left as they were, a flight
        // to a track from a view far from it, the frame following the camera there, ended as
        // much too near or too far as the meters of the two latitudes differ.
        let scale = (to.meters() / from.meters()) as f32;
        if let Some(fly) = &mut self.fly {
            fly.from.distance *= scale;
            fly.to.distance *= scale;
        }
        let fly = self.fly.as_mut().map(|fly| [&mut fly.from, &mut fly.to]);
        for camera in [self.camera.as_mut(), self.shown.as_mut()]
            .into_iter()
            .chain([self.switch.as_mut().map(|(from, _)| from)])
            .flatten()
            .chain(fly.into_iter().flatten())
        {
            moved(camera);
        }
        self.local = to;
    }

    /// Whether the camera looks straight down, as a 2D map, or is going there
    pub(super) fn is_flat(&self) -> bool {
        match (&self.glide, &self.camera) {
            (Some(glide), _) => glide.pitch.1 >= TOP - FLAT,
            (None, Some(camera)) => camera.pitch >= TOP - FLAT,
            (None, None) => self.flat,
        }
    }

    /// Straight down and north up as a 2D map, or tilted, at once
    pub(super) fn set_flat(&mut self, flat: bool) {
        self.flat = flat;
        self.glide = None;
        self.fly = None;
        if let Some(camera) = &mut self.camera {
            if flat {
                (camera.pitch, camera.yaw) = (TOP, 0.0);
            } else if camera.pitch >= TOP - FLAT {
                camera.pitch = TILT;
            }
        }
        if flat && self.mode.from_eyes() {
            self.mode = MapCamera::Free;
        }
    }

    /// To 2D or to 3D, the camera tilting from where it is: to the top and north up, or down
    /// from the top. The FPV and pilot cameras are someone's eyes: 2D leaves them for the free
    /// one.
    pub(super) fn glide_flat(&mut self, flat: bool) {
        let Some(camera) = self.camera else {
            return self.set_flat(flat);
        };
        self.flat = flat;
        if flat && self.mode.from_eyes() {
            self.mode = MapCamera::Free;
        }
        self.fly = None;
        self.glide = Some(Glide {
            started: None,
            pitch: (camera.pitch, if flat { TOP } else { TILT }),
            yaw: flat.then_some((camera.yaw, 0.0)),
        });
    }

    /// Where the camera looks, in radians clockwise from the north
    pub(super) fn heading(&self) -> Option<f32> {
        self.camera.map(|camera| camera.yaw)
    }

    /// The camera turning north up, as tilted as it is. The follow and FPV cameras turn with
    /// the aircraft: north up leaves them for the free one.
    pub(super) fn face_north(&mut self) {
        let Some(camera) = self.camera else {
            return;
        };
        if self.mode != MapCamera::Free {
            self.mode = MapCamera::Free;
        }
        self.fly = None;
        let pitch = self.glide.map_or(camera.pitch, |glide| glide.pitch.1);
        self.glide = Some(Glide {
            started: None,
            pitch: (camera.pitch, pitch),
            yaw: Some((camera.yaw, 0.0)),
        });
    }

    /// Nearer for a factor below 1, further above, as the zoom buttons of web maps: in a short
    /// glide, from where the last step goes when steps come one after the other
    pub(super) fn zoom_by(&mut self, factor: f32) {
        let Some(camera) = self.camera else {
            return;
        };
        let mut to = self.fly.map_or(camera, |fly| fly.to);
        to.zoom(factor, (NEAREST, self.farthest));
        self.fly = Some(Fly {
            started: None,
            from: camera,
            to,
            seconds: STEP,
            zoom_only: true,
            arc: None,
        });
    }

    /// The imagery draped on the land
    pub(super) fn imagery(&self) -> Option<&TileServer> {
        self.imagery.as_ref()
    }

    /// Another imagery, or none: its tiles come as the view needs them
    pub(super) fn set_imagery(&mut self, imagery: Option<TileServer>) {
        if imagery != self.imagery {
            self.imagery = imagery;
            self.store.clear_imagery();
        }
    }

    /// Other vector tiles, or none: the map and the buildings made of them again as they come
    pub(super) fn set_vector(&mut self, vector: Option<TileServer>) {
        if vector != self.vector {
            self.vector = vector;
            self.store.clear_vectors();
        }
    }

    /// The vector tiles of the map and the buildings
    pub(super) fn vector(&self) -> Option<&TileServer> {
        self.vector.as_ref()
    }

    /// Whether the ground of the flight, tiles or buildings are on their way
    pub fn is_loading(&self) -> bool {
        self.flight
            .as_ref()
            .is_some_and(|flight| flight.takeoff().is_none())
            || self.store.is_busy()
            || self.is_moving()
            || self.glide.is_some()
            || self.fly.is_some()
            || self.fit
    }

    /// Whether the buildings stand: shown, at any tilt, as MapLibre's extrusions; they rise and
    /// sink only as they are switched
    fn buildings_up(&self) -> bool {
        self.show_buildings
    }

    /// Whether buildings are rising or sinking
    fn is_moving(&self) -> bool {
        let up = self.buildings_up();
        let target = if up { 1.0 } else { 0.0 };
        self.risen != target
            || up
                && self.store.standing().any(|built| {
                    // Rising near, sinking from too high
                    if self.buildings_near {
                        built.risen < 1.0
                    } else {
                        built.risen > 0.0
                    }
                })
    }

    /// Back to the view of the whole track, in 2D or tilted as it was, the camera free again:
    /// flying there from where it is
    pub fn reset_camera(&mut self) {
        self.flat = self.is_flat();
        self.glide = None;
        self.fly = None;
        self.fit = self.camera.is_some();
        self.mode = MapCamera::Free;
    }

    /// Whether the land can be painted as a map: with vector tiles to paint it from
    pub(super) fn has_map(&self) -> bool {
        self.vector.is_some()
    }

    /// Whether the land is painted as a map: asked for, with vector tiles to paint it from
    fn is_map(&self) -> bool {
        self.basemap == Basemap::Map && self.vector.is_some()
    }

    /// The servers whose tiles the scene shows, for their credits: the imagery unless the land
    /// is a map, and the vector tiles once the map or buildings come from them
    pub fn servers(&self) -> Vec<&TileServer> {
        let map = self.is_map();
        let vector = self.vector.as_ref().filter(|_| self.store.has_vectors());
        self.imagery
            .iter()
            .filter(|_| !map)
            .chain(self.elevation.iter())
            .chain(vector)
            .collect()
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
    /// The flight over the map; none: the map alone
    pub flight: Option<&'a Arc<FlightLog>>,
    /// The track's points, and a key that changes with them
    pub path: &'a dyn Fn() -> Vec<PathPoint>,
    pub path_key: u64,
    pub playhead: f64,
    /// How much of the track is drawn, and can be picked
    pub shown: TrackShown,
    /// The nearby obstacles around the aircraft, their distances in these units; none hidden
    pub obstacles: Option<crate::units::Units>,
    /// The manned aircraft around, their values in these units; none hidden
    pub traffic: Option<crate::units::Units>,
}

/// Draws the scene in `rect`: the map, and the flight over it when there is one; gives the time
/// of the track's point the user clicked
#[profiling::function]
pub fn ui(ui: &mut Ui, view: &mut SceneView, rect: Rect, input: &Input) -> Option<f64> {
    let same = match (&view.opened, input.flight) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    };
    if !same {
        // Another flight: the camera flies to it once it is placed; closed, the map stays
        view.opened = input.flight.cloned();
        view.flight = input.flight.and_then(Flown::of);
        view.moved = false;
        view.store.forget_along();
    }
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    let painter = ui.painter().with_clip_rect(rect);
    // The flight out of the view while it is drawn, back after
    let mut flight = view.flight.take();
    let picked = draw(ui, view, flight.as_mut(), rect, input, &response, &painter);
    view.flight = flight;
    picked
}

/// Draws the map and the flight over it; gives the time of the track's point the user clicked
fn draw(
    ui: &mut Ui,
    view: &mut SceneView,
    mut flight: Option<&mut Flown>,
    rect: Rect,
    input: &Input,
    response: &egui::Response,
    painter: &egui::Painter,
) -> Option<f64> {
    // The land along the track, whatever the view; once the takeoff's came, the flight is
    // drawn, and the camera flies to it, unless the user moved it
    let placed = flight.as_mut().is_some_and(|flight| {
        flight.keep_land(
            &mut view.store,
            view.elevation.as_ref(),
            input.path_key,
            input.path,
        )
    });
    if placed && view.camera.is_some() && !view.moved {
        view.fit = true;
    }
    let track = flight
        .as_mut()
        .map(|flight| flight.track(&view.store, input.path_key, input.path));
    let flight = flight.map(|flight| &*flight);
    // A new camera in the flight's frame, or around 0° north and 0° east without one; else the
    // frame where the camera looks
    if view.camera.is_none() {
        view.local = flight.map_or_else(Local::default, Flown::local);
    }
    view.follow_camera();
    let local = view.local;
    view.farthest = globe::farthest([rect.width(), rect.height()]);
    let farthest = view.farthest;
    let store = &view.store;
    // The land under a point of the view: none where it isn't there yet
    let land_under = |east: f64, north: f64| store.land_at(local.to_world(east, north));
    // The whole track, or the flight's area until it is drawn: tilted, or straight down as a
    // 2D map. Without a flight, the whole world straight down.
    let whole = |flat: bool| {
        let mut camera = match (flight, &track) {
            (Some(flight), Some(track)) => fit(&local, flight, track, &land_under),
            _ => {
                let [east, north] = local.to_local(0.0, 0.0);
                OrbitCamera::top([east, north, 0.0], farthest)
            }
        };
        if flat || flight.is_none() {
            camera.pitch = TOP;
        }
        camera
    };
    let start_flat = view.flat;
    // Where the land isn't there yet, nothing stands in the way
    let land_at = |point: [f32; 3]| {
        land_under(f64::from(point[0]), f64::from(point[1])).unwrap_or(f32::NEG_INFINITY)
    };
    // The target on the land under it; held where the land isn't there yet
    let target_on_land = |camera: &mut OrbitCamera| {
        if let Some(height) = land_under(camera.target[0], camera.target[1]) {
            camera.target[2] = f64::from(height);
        }
    };
    let camera = view.camera.get_or_insert_with(|| whole(start_flat));
    // Never farther than the whole globe, the view grown smaller or not
    camera.distance = camera.distance.min(farthest);
    let size = rect.size();
    // As on web maps: a drag pans, and turns and tilts with a modifier or another button, up to
    // the top where the map is in 2D. Locked on the aircraft, the camera doesn't pan: every
    // drag turns it around the aircraft.
    let free = view.mode == MapCamera::Free;
    // In the aircraft's place, or the pilot's: a drag looks around from there
    let fpv = view.mode == MapCamera::Fpv;
    let eyes = view.mode.from_eyes();
    let modifier = ui.input(|i| i.modifiers.shift || i.modifiers.ctrl || i.modifiers.command);
    let still = view.glide.is_some();
    // A move of the user's stops the camera's flight where it is
    let touched = response.dragged()
        || response.hovered()
            && ui.input(|i| i.smooth_scroll_delta.y != 0.0 || i.zoom_delta() != 1.0);
    if touched && !still {
        view.fly = None;
        view.coast = None;
        view.moved = true;
    }
    if !eyes {
        view.look = [0.0; 2];
    }
    if eyes {
        if response.dragged() && !still {
            // Looking around from where the eyes are: the land follows the pointer
            let delta = response.drag_delta();
            let per_point = FOV_PER_POINT / size.y.max(1.0);
            view.look[0] = (view.look[0] - delta.x * per_point)
                .clamp(-std::f32::consts::PI, std::f32::consts::PI);
            view.look[1] = (view.look[1] - delta.y * per_point).clamp(-TOP, TOP);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if view.look != [0.0; 2] {
            // Let go: back to where its camera looks, or to the aircraft
            let dt = ui.input(|i| i.stable_dt).min(0.1);
            let keep = (-dt / FPV_BACK).exp();
            view.look = view
                .look
                .map(|a| if a.abs() < 1e-3 { 0.0 } else { a * keep });
            ui.ctx().request_repaint();
        }
    } else if still {
        // The map goes from 2D to 3D or back: no move of the user's
    } else if response.dragged_by(PointerButton::Secondary)
        || response.dragged_by(PointerButton::Middle)
        || (response.dragged_by(PointerButton::Primary) && (modifier || !free))
    {
        let delta = response.drag_delta();
        // Tilting up from where the land held it: at once, not after the tilt it was kept from
        if delta.y > 0.0 {
            camera.pitch = camera.pitch.max(view.shown_pitch.unwrap_or(camera.pitch));
        }
        camera.orbit(delta.x, delta.y, size.y);
    } else if response.dragged_by(PointerButton::Primary) {
        // At the height it had when the drag started, so that the view doesn't bob over the
        // relief: on the land there once let go, as MapLibre holds its center's
        let delta = response.drag_delta();
        camera.pan(delta.x, delta.y, size.y);
        view.pans.record(ui.input(|i| i.time), [delta.x, delta.y]);
    } else if response.drag_stopped() {
        // A pan goes on by itself, as fast as it went at the end, slowing down to a stop; the
        // target on the land once it is over. Never as far as the horizon up the view, as
        // tilted as it is shown.
        let shown = view
            .shown
            .map_or(camera.pitch, |shown| shown.pitch)
            .min(TOP);
        let horizon = shown.tan() / (flight_scene::FOV_Y / 2.0).tan() * size.y / 2.0;
        view.coast = view.pans.release(ui.input(|i| i.time), horizon);
        if view.coast.is_none() {
            target_on_land(camera);
        }
        // Let go near the top: the top, a 2D map
        if camera.pitch > TOP - SNAP {
            camera.pitch = TOP;
        }
    }
    if let (Some(coast), false) = (&mut view.coast, still || eyes) {
        let (step, over) = coast.step(ui.input(|i| i.time));
        camera.pan(step[0], step[1], size.y);
        if over {
            view.coast = None;
            target_on_land(camera);
        } else {
            ui.ctx().request_repaint();
        }
    }
    let limits = (NEAREST, farthest);
    if response.hovered() && !still && !eyes {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        let factor = (-scroll * 0.002).exp() / pinch;
        if factor != 1.0 {
            // Toward the land under the pointer, as web maps zoom; locked on the aircraft,
            // toward it
            let pointer = response
                .hover_pos()
                .filter(|_| free)
                .map(|at| at - rect.min);
            let pointer = pointer.map(|at| [at.x, at.y]);
            let now = ui.input(|i| i.time);
            let zooming = view
                .zooming
                .filter(|zooming| now - zooming.last <= ZOOM_END);
            let size = [size.x, size.y];
            let height = zoom_view(
                camera,
                factor,
                limits,
                pointer,
                size,
                &local,
                &land_under,
                zooming.map(|zooming| zooming.height),
            );
            view.zooming = Some(Zooming { last: now, height });
        }
    }
    // The whole track, in the free camera only: the others stay on the aircraft until the user
    // leaves them from the controls
    if response.double_clicked() && free && !still {
        view.flat = camera.pitch >= TOP - FLAT;
        view.fit = true;
    }
    if std::mem::take(&mut view.fit) {
        view.coast = None;
        view.fly = Some(Fly::to(*camera, whole(view.flat), view.farthest));
    }
    if let Some(fly) = &mut view.fly {
        let now = ui.input(|i| i.time);
        let started = *fly.started.get_or_insert(now);
        let progress = ((now - started) / fly.seconds).clamp(0.0, 1.0);
        let share = ease_in_out(progress) as f32;
        let between = match &fly.arc {
            Some(arc) => arc.at(&fly.from, &fly.to, share),
            None => fly.from.between(&fly.to, share),
        };
        if fly.zoom_only {
            camera.distance = between.distance;
        } else {
            *camera = between;
        }
        if progress >= 1.0 {
            view.fly = None;
        } else {
            ui.ctx().request_repaint();
        }
    }
    // A step to 2D or to 3D
    if let Some(glide) = &mut view.glide {
        let now = ui.input(|i| i.time);
        let started = *glide.started.get_or_insert(now);
        let progress = ((now - started) / GLIDE).clamp(0.0, 1.0);
        let share = ease_in_out(progress) as f32;
        camera.pitch = glide.pitch.0 + (glide.pitch.1 - glide.pitch.0) * share;
        if let Some((from, to)) = glide.yaw {
            camera.yaw = flight_scene::camera::turn_toward(from, to, share);
        }
        if progress >= 1.0 {
            view.glide = None;
        } else {
            ui.ctx().request_repaint();
        }
    }
    if response.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }

    // The flight at the playhead, once it is placed on the land: in its track's frame for
    // its layer, in the view's for the camera
    let flown = flight.zip(track.as_ref());
    let mut pose =
        flown.and_then(|(flight, track)| flight.pose(&view.store, track, input.playhead));
    let home = flown.and_then(|(flight, track)| flight.home(&view.store, track, input.playhead));
    // The nearby obstacles as arcs of the aircraft, but from its own camera
    let obstacles = input
        .obstacles
        .filter(|_| view.mode != MapCamera::Fpv)
        .zip(flight)
        .map(|(units, flight)| (units, look::obstacles_at(&flight.log, input.playhead)));
    if let (Some(pose), Some((_, sides))) = (&mut pose, &obstacles) {
        pose.obstacles = sides.map(|side| side.map(|(_, color)| color.to_srgba_unmultiplied()));
    }
    let aircraft = pose.zip(track.as_ref()).map(|(mut pose, track)| {
        pose.position = local.place(&track.origin).apply(pose.position);
        pose
    });
    if view.applied != view.mode {
        // The camera of the new mode, from where the old one left it, the view easing there.
        // The free camera stays where the view is: nothing to ease, and easing between two
        // targets of the same view would move the eye in and out on the way
        view.fly = None;
        view.switch = view
            .shown
            .filter(|_| view.mode != MapCamera::Free)
            .map(|shown| (shown, None));
        match view.mode {
            MapCamera::Free => {
                // The target from the aircraft, or ahead of it, to the land in the middle of the
                // view, the eye where it is: the view doesn't move, and the first pan, which
                // keeps the target on the land, doesn't drop it there
                let view_size = [size.x, size.y];
                let middle = camera.ray([size.x / 2.0, size.y / 2.0], view_size);
                if let Some(on_land) = camera.hit(middle, land_at) {
                    let eye = camera.eye();
                    let distance = math::length(math::between(eye, on_land));
                    if (NEAREST..=farthest).contains(&distance) {
                        camera.target = on_land;
                        camera.distance = distance;
                    }
                }
            }
            MapCamera::Fpv | MapCamera::Pilot => {}
            MapCamera::Follow => {
                // Turning from where it looks: at the angle it is from the aircraft's heading
                camera.distance = camera.distance.min(FOLLOW_DISTANCE);
                view.heading = aircraft.map(|pose| pose.yaw);
            }
        }
        view.applied = view.mode;
    }
    if let (Some(pose), true) = (aircraft, view.mode != MapCamera::Free) {
        camera.target = math::wide(pose.position);
        if view.mode == MapCamera::Follow && (still || camera.pitch >= TOP - FLAT) {
            // In 2D, or on the way: north up stays, the heading kept to turn from in 3D
            view.heading = Some(pose.yaw);
        } else if view.mode == MapCamera::Follow {
            let dt = ui.input(|i| i.stable_dt).min(0.1);
            let heading = view.heading.unwrap_or(pose.yaw);
            // What the user turned since the last frame turns the camera from the heading
            view.offset = camera.yaw - heading;
            let share = 1.0 - (-dt / TURN_LAG).exp();
            let next = flight_scene::camera::turn_toward(heading, pose.yaw, share);
            view.heading = Some(next);
            camera.yaw = (next + view.offset).rem_euclid(std::f32::consts::TAU);
            let left = flight_scene::camera::turn_toward(next, pose.yaw, 1.0) - next;
            if left.abs() > 1e-3 && left.abs() < std::f32::consts::TAU - 1e-3 {
                ui.ctx().request_repaint();
            }
        }
    }
    if free && !still && !response.dragged() && camera.pitch >= TOP - FLAT {
        // As a 2D map: on the ground under the target
        target_on_land(camera);
    }
    // In the aircraft's place, looking where its camera looks, else ahead of it
    if let (Some(pose), true) = (aircraft, fpv) {
        let (pitch, yaw) = pose
            .gimbal
            .map_or((FPV_PITCH, pose.yaw), |(pitch, yaw)| (-pitch, yaw));
        // Never under the land, where the log or the elevation is off: on it, where it was
        let at = pose.position;
        let eye = [at[0], at[1], at[2].max(land_at(at) + FPV_CLEARANCE)];
        *camera = OrbitCamera::looking_from(
            math::wide(eye),
            (yaw + view.look[0]).rem_euclid(std::f32::consts::TAU),
            (pitch + view.look[1]).clamp(-FPV_STEEPEST, FPV_STEEPEST),
            FPV_AHEAD,
        );
    }
    // Where the pilot stands: behind the takeoff, against the aircraft's heading there, on the
    // land, or on the takeoff's height until the land there came
    let pilot = flown
        .filter(|_| view.mode == MapCamera::Pilot)
        .and_then(|(flight, track)| {
            let first = track.points.first()?;
            let start = flight.pose(&view.store, track, first.t)?;
            let (east, north) = start.yaw.sin_cos();
            let [x, y, z] = first.position;
            let at = [x - east * PILOT_BACK, y - north * PILOT_BACK, z];
            let at = local.place(&track.origin).apply(at);
            let ground = Some(land_at(at)).filter(|h| h.is_finite());
            Some([at[0], at[1], ground.unwrap_or(start.floor) + PILOT_EYES])
        });
    // From the pilot's eyes, looking at the aircraft
    if let (Some(pose), Some(eye)) = (aircraft, pilot) {
        let to = math::between(math::wide(eye), math::wide(pose.position));
        let yaw = to[0].atan2(to[1]);
        let pitch = (-to[2]).atan2(to[0].hypot(to[1]));
        *camera = OrbitCamera::looking_from(
            math::wide(eye),
            (yaw + view.look[0]).rem_euclid(std::f32::consts::TAU),
            (pitch + view.look[1]).clamp(-FPV_STEEPEST, FPV_STEEPEST),
            math::length(to).max(NEAREST),
        );
    }
    // Never under the land: against it, as MapLibre's camera stops on the terrain. Only the
    // view is tilted: zooming into a slope and out again, the camera is tilted as it was. The
    // aircraft's own camera is where the aircraft was, only raised onto the land.
    let camera = {
        let mut shown = *camera;
        if !eyes {
            shown.keep_above(land_at, CLEARANCE);
            view.shown_pitch = Some(shown.pitch);
            // Zoomed out, less and less of the tilt, as on Google Maps: straight down at the
            // globe at the farthest, the tilt kept to zoom back in
            let kept = globe::tilt_shown(&local, shown.distance, [size.x, size.y]);
            shown.pitch = TOP - (TOP - shown.pitch).max(0.0) * kept;
        }
        // From the last camera to the new one, never under the land on the way
        if let Some((from, started)) = &mut view.switch {
            let now = ui.input(|i| i.time);
            let progress = ((now - *started.get_or_insert(now)) / SWITCH).clamp(0.0, 1.0);
            if progress < 1.0 {
                shown = from.between(&shown, ease_in_out(progress) as f32);
                shown.keep_above(land_at, CLEARANCE);
                ui.ctx().request_repaint();
            } else {
                view.switch = None;
            }
        }
        shown
    };
    view.shown = Some(camera);
    // The track and the aircraft fade out on the way into the aircraft's place, in on the way
    // out, as long as the view takes
    let goal = if fpv { 0.0 } else { 1.0 };
    if view.outside != goal {
        let step = ui.input(|i| i.stable_dt).min(0.1) / SWITCH as f32;
        view.outside += (goal - view.outside).clamp(-step, step);
        ui.ctx().request_repaint();
    }
    let outside = ease_in_out(f64::from(view.outside)) as f32;
    // In the aircraft's place, once the view has come there
    let inside = fpv && view.outside <= 0.0;
    if eyes {
        view.shown_pitch = Some(camera.pitch);
    }
    // Near the top the scene flattens into a 2D map
    let stands = if inside {
        1.0
    } else {
        1.0 - flatness(camera.pitch)
    };

    // Seen from too high, the buildings are specks: they sink, and none is fetched. Those
    // built are kept, to rise again as the view comes near
    view.buildings_near = camera.meters_per_point(size.y) <= BUILDINGS_SCALE;
    // The buildings rise as they come and as they are shown, and sink as they are hidden
    if view.is_moving() {
        let step = ui.input(|i| i.stable_dt).min(0.1) / RISE;
        let target = if view.buildings_up() { 1.0 } else { 0.0 };
        view.risen += (target - view.risen).clamp(-step, step);
        let towards = if view.buildings_near { step } else { -step };
        for built in view.store.standing_mut() {
            built.risen = (built.risen + towards).clamp(0.0, 1.0);
        }
        ui.ctx().request_repaint();
    }

    let pixels_per_point = ui.ctx().pixels_per_point();
    let pixels = [
        (size.x * pixels_per_point).round().max(1.0) as u32,
        (size.y * pixels_per_point).round().max(1.0) as u32,
    ];
    // The land the camera sees, painted with the map or imagery, and the buildings near it
    let palette = if theme::palette().dark {
        Palette::Dark
    } else {
        Palette::Light
    };
    let map = view.is_map().then_some(palette);
    let skin = match (map, &view.vector, &view.imagery) {
        (Some(palette), Some(server), _) => Skin::Map(server, palette, pixels_per_point),
        (None, _, Some(server)) => Skin::Imagery(server),
        _ => Skin::Bare,
    };
    let sources = Sources {
        elevation: view.elevation.as_ref(),
        skin,
    };
    let fog = fog(&camera);
    // Far out, the globe, as MapLibre's turns into Mercator between zooms 11 and 12
    let globe = Globe {
        local,
        transition: globe::transition(&local, camera.meters_per_point(size.y)),
        at: [camera.target[0], camera.target[1]],
    };
    let sight = Sight {
        camera: &camera,
        size: pixels,
        local: &local,
        reach: fog[1],
        globe: globe.transition,
    };
    let land = view.store.land(&sight, &sources);
    if let (Some(vector), true) = (&view.vector, view.show_buildings && view.buildings_near) {
        view.store
            .raise(&local, &camera, vector, view.elevation.as_ref());
    }
    let names = if map.is_some() {
        view.store.labels(&land)
    } else {
        Vec::new()
    };
    // From the aircraft, the view as from its camera: no track
    let shown = if inside {
        TrackShown::Hidden
    } else {
        input.shown
    };
    let frame = Frame {
        flight: track.clone().map(|track| FlightLayer {
            track,
            shown,
            // Not in its own camera's view
            aircraft: pose.filter(|_| !inside),
            home,
        }),
        fog: Some(fog),
        local,
        map,
        land,
        buildings: view
            .store
            .standing()
            .filter(|built| !built.buildings.mesh.indices.is_empty())
            .map(|built| {
                let risen = rise(built.risen.min(view.risen));
                (built.buildings.clone(), risen)
            })
            .filter(|(_, risen)| *risen > 0.0)
            .collect(),
        camera,
        size: pixels,
        globe: globe.transition,
        style: {
            let mut style = look::style(pixels_per_point);
            style.curtain_shown = if inside { 0.0 } else { stands * outside };
            style.track_shown = outside;
            if view.mode == MapCamera::Pilot {
                style.model_meters = Some(AIRCRAFT_WIDTH);
            }
            // Over the imagery, the land seen from the air under its sky; from far, the globe
            // in black space, its air a band around it
            if map.is_none() {
                style.sky = Some(look::sky());
            }
            style
        },
    };
    painter.add(egui_wgpu::Callback::new_paint_callback(
        rect,
        SceneCallback {
            id: view.id,
            host_frame: ui.ctx().cumulative_pass_nr(),
            frame,
        },
    ));

    if let Some(palette) = map {
        let height = |lat: f64, lon: f64| {
            let (x, y) = mercator(lat, lon);
            view.store.land_at([x, y])
        };
        let now = ui.input(|i| i.time);
        let fading = view.labels.draw(
            painter, rect, &camera, &globe, &height, fog, palette, &names, now,
        );
        if fading {
            ui.ctx().request_repaint();
        }
    }

    // The distances of the nearby obstacles, by their arcs
    if let (Some((units, sides)), Some(pose), false) = (obstacles, aircraft, inside) {
        // Near the aircraft only, off the globe
        if globe.transition <= 0.0 {
            overlay::obstacles(ui, painter, rect, &camera, &pose, &sides, units);
        }
    }

    // The manned aircraft around
    let placed = flight.and_then(|flight| Some((flight, flight.takeoff()?)));
    if let (Some(units), Some((flight, height))) = (input.traffic, placed) {
        let planes = traffic::planes(&flight.log, input.playhead);
        traffic::draw(ui, painter, rect, &camera, &globe, height, &planes, units);
    }

    let pointer = response
        .interact_pointer_pos()
        .filter(|_| response.clicked());
    let hover = response.hover_pos().filter(|_| !response.dragged());
    let track = track?;
    let picked = |at: Pos2| overlay::pick(&camera, &globe, &track, rect, at, shown);
    if let Some(at) = pointer {
        return picked(at);
    }
    if hover.and_then(picked).is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    None
}

/// Zooms a camera by `factor`, within `limits`, on a view `size` points wide and high: toward
/// the land under `pointer`, as web maps zoom, else toward the middle of the view. `land_under`
/// gives the height of the land at a point east and north in `local`, where it is there. As
/// MapLibre's, a zoom keeps the height of the land it started toward, `held` from its last
/// step, and gives it for its next: each step finds the place under the pointer at that level,
/// so that the land coming in under it as the zoom goes doesn't change where it zooms to.
#[allow(clippy::too_many_arguments)]
fn zoom_view(
    camera: &mut OrbitCamera,
    factor: f32,
    limits: (f32, f32),
    pointer: Option<[f32; 2]>,
    view_size: [f32; 2],
    local: &Local,
    land_under: &impl Fn(f64, f64) -> Option<f32>,
    held: Option<Option<f32>>,
) -> Option<f32> {
    // Where the land isn't there yet, nothing stands in the way
    let land_at = |point: [f32; 3]| {
        land_under(f64::from(point[0]), f64::from(point[1])).unwrap_or(f32::NEG_INFINITY)
    };
    let flat = globe::transition(local, camera.meters_per_point(view_size[1])) <= 0.0;
    // On the globe, the land under the pointer as the globe is drawn, the camera tilted as
    // shown, at the target's height
    if let (Some(at), false) = (pointer, flat) {
        let shown = |camera: &OrbitCamera| {
            let mut seen = *camera;
            let kept = globe::tilt_shown(local, seen.distance, view_size);
            seen.pitch = TOP - (TOP - seen.pitch).max(0.0) * kept;
            seen
        };
        globe::zoom_toward(camera, factor, limits, at, view_size, local, shown);
        return held.flatten();
    }
    // Where the land isn't there yet, as zooming out shows more of it, at the target's height:
    // over none, a way from the eye would meet the first tile there under its land, and take
    // its edge for the land
    let level = camera.target[2] as f32;
    let ground =
        |point: [f32; 3]| land_under(f64::from(point[0]), f64::from(point[1])).unwrap_or(level);
    // From the view as shown, tilted over the land where it holds it
    let mut seen = *camera;
    seen.keep_above(land_at, CLEARANCE);
    let way = pointer.map(|at| seen.ray(at, view_size));
    // The height of the land under the pointer, at the zoom's first step: none where it isn't
    // there yet
    let height = held.unwrap_or_else(|| {
        let place = seen.hit(way?, ground)?;
        land_under(place[0], place[1]).map(|_| place[2] as f32)
    });
    // That level, where it is lower than most of the way up to the eye: else the target's
    let eye = seen.eye();
    let level = height
        .filter(|&height| height - level < ZOOM_HIGHEST * (eye[2] as f32 - level))
        .unwrap_or(level);
    let anchor = way.and_then(|way| {
        let along = (f64::from(level) - eye[2]) / f64::from(way[2]);
        (along > 0.0).then(|| [0, 1, 2].map(|k| eye[k] + f64::from(way[k]) * along))
    });
    let Some(anchor) = anchor else {
        camera.zoom(factor, limits);
        return height;
    };
    camera.zoom_at(factor, limits, anchor);
    // The target back on the land in the middle of the view, the eye where it is: the view
    // doesn't move, and the camera turns around the land
    let middle = camera.ray([view_size[0] / 2.0, view_size[1] / 2.0], view_size);
    if let Some(on_land) = camera.hit(middle, ground) {
        let eye = camera.eye();
        let distance = math::length(math::between(eye, on_land));
        if (limits.0..=limits.1).contains(&distance) {
            camera.target = on_land;
            camera.distance = distance;
        }
    }
    height
}

/// The two distances from the camera's target between which the land fades into the
/// background: farther as the camera goes up, never nearer than the horizon the eye sees, so
/// that the air fades the land, not the end of it
fn fog(camera: &OrbitCamera) -> [f32; 2] {
    let (times, least, most) = HORIZON;
    let height = f64::from(camera.distance * camera.pitch.sin().max(0.0));
    let horizon = (2.0 * flight_scene::geo::EARTH_RADIUS * height).sqrt() as f32;
    let end = (camera.distance * times).max(horizon).clamp(least, most);
    [(end * FADE.0).max(camera.distance * FADE.1).min(end), end]
}

/// The camera that shows the whole track, from the south, in `local`; without a point, the
/// flight's area, on the land at its middle where it came, `land` giving it at a point of
/// `local`
fn fit(
    local: &Local,
    flown: &Flown,
    track: &Track,
    land: &dyn Fn(f64, f64) -> Option<f32>,
) -> OrbitCamera {
    let points = &track.points;
    if points.is_empty() {
        let (lat, lon) = flown.area.center();
        let [east, north] = local.to_local(lat, lon);
        let height = land(east, north).unwrap_or_default();
        let center = [east, north, f64::from(height)];
        return OrbitCamera::fit(center, flown.radius() * 0.6);
    }
    fit_track(local, track)
}

/// The camera that fits a track's points, from the land under them up, in `local`
fn fit_track(local: &Local, track: &Track) -> OrbitCamera {
    let points = &track.points;
    let placed = local.place(&track.origin);
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for p in points {
        let position = placed.apply(p.position);
        for axis in 0..3 {
            lo[axis] = lo[axis].min(position[axis]);
            hi[axis] = hi[axis].max(position[axis]);
        }
        // Down to the land under it: a height, never east nor north. Taken on every axis, it
        // stretched the box from the track to the middle of a frame far from it, and the fit
        // went only part of the way there, each click a little more.
        lo[2] = lo[2].min(p.ground);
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
    OrbitCamera::fit(math::wide(center), radius.max(40.0))
}

/// Draws the scene's image in `prepare`, then copies it into egui's frame in `paint`
struct SceneCallback {
    id: u64,
    host_frame: u64,
    frame: Frame,
}

impl egui_wgpu::CallbackTrait for SceneCallback {
    #[profiling::function]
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

    #[profiling::function]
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

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> SceneView {
        SceneView::new(&egui::Context::default(), None, None, None)
    }

    #[test]
    fn the_scene_flattens_as_the_camera_nears_the_top() {
        assert_eq!(flatness(TILT), 0.0);
        assert_eq!(flatness(TOP - FLATTEN), 0.0);
        assert_eq!(flatness(TOP), 1.0);
        let half = flatness(TOP - FLATTEN / 2.0);
        assert!(half > 0.3 && half < 0.7);
    }

    #[test]
    fn the_land_goes_farther_as_the_camera_goes_up() {
        let near = fog(&OrbitCamera::fit([0.0; 3], 20.0));
        let far = fog(&OrbitCamera::top([0.0; 3], 20_000.0));
        assert!(near[1] >= HORIZON.1);
        assert!(far[1] > near[1] && far[1] <= HORIZON.2);
        // It fades out of the view from the top
        assert!(far[0] > 20_000.0);
        assert!(near[0] < near[1] && far[0] < far[1]);
    }

    #[test]
    fn the_land_goes_on_to_the_horizon_the_eye_sees() {
        // A kilometer away, looking down at 30°: the eye 500 m up sees 80 km away
        let camera = OrbitCamera {
            target: [0.0; 3],
            yaw: 0.0,
            pitch: 0.52,
            distance: 1000.0,
        };
        let [start, end] = fog(&camera);
        assert!(end > 75_000.0, "{end}");
        assert!(start < end);
    }

    #[test]
    fn the_tilt_of_the_camera_tells_2d_from_3d() {
        let mut view = view();
        // Without a camera yet: as the next one will be
        assert!(!view.is_flat());
        view.set_flat(true);
        assert!(view.is_flat());
        view.camera = Some(OrbitCamera::top([0.0; 3], 100.0));
        assert!(view.is_flat());
        // Tilted by the user
        view.camera.as_mut().unwrap().pitch = 1.0;
        assert!(!view.is_flat());
        // To 2D from the controls: the camera goes to the top and north up, the FPV is left
        view.camera.as_mut().unwrap().yaw = 1.0;
        view.mode = MapCamera::Fpv;
        view.glide_flat(true);
        assert!(view.is_flat() && view.mode == MapCamera::Free);
        let glide = view.glide.unwrap();
        assert_eq!((glide.pitch, glide.yaw), ((1.0, TOP), Some((1.0, 0.0))));
        // And back at once: tilted from the top
        view.camera.as_mut().unwrap().pitch = TOP;
        view.set_flat(false);
        assert!(!view.is_flat() && view.glide.is_none());
        assert_eq!(view.camera.unwrap().pitch, TILT);
        // The whole track again keeps the dimension, the camera flying there
        view.set_flat(true);
        view.reset_camera();
        assert!(view.is_flat() && view.fit && view.camera.is_some());
    }

    #[test]
    fn the_compass_turns_the_map_north_up_as_tilted_as_it_is() {
        let ctx = egui::Context::default();
        let mut view = SceneView::new(&ctx, None, None, None);
        // No camera yet: nothing to turn
        view.face_north();
        assert!(view.glide.is_none() && view.heading().is_none());
        let mut camera = OrbitCamera::top([0.0; 3], 100.0);
        (camera.yaw, camera.pitch) = (2.0, 0.9);
        view.camera = Some(camera);
        view.mode = MapCamera::Follow;
        view.face_north();
        let glide = view.glide.unwrap();
        assert_eq!((glide.pitch, glide.yaw), ((0.9, 0.9), Some((2.0, 0.0))));
        assert_eq!(view.mode, MapCamera::Free);
        assert!(!view.is_flat());
        // The aircraft's own camera too
        view.mode = MapCamera::Fpv;
        view.face_north();
        assert_eq!(view.mode, MapCamera::Free);
        // In 2D the follow camera stays, north up
        view.mode = MapCamera::Follow;
        view.glide_flat(true);
        assert_eq!(view.mode, MapCamera::Follow);
    }

    #[test]
    fn the_track_is_fitted_alike_from_a_view_far_from_it() {
        // A track 400 m long over land 300 m up, at 45° north: fitted from a view at the
        // equator, the same place, as far as the track is wide in that view's meters
        let origin = Local::new(45.0, 6.0);
        let point = |east: f32| flight_scene::track::TrackPoint {
            t: 0.0,
            position: [east, 0.0, 350.0],
            ground: 300.0,
            color: [0; 4],
            breaks: false,
        };
        let track = Track {
            origin,
            points: vec![point(-200.0), point(200.0)],
        };
        let near = fit_track(&origin, &track);
        let far = Local::new(0.0, 6.0);
        let seen = fit_track(&far, &track);
        let world = |local: &Local, camera: &OrbitCamera| {
            local.to_world(camera.target[0], camera.target[1])
        };
        let (a, b) = (world(&origin, &near), world(&far, &seen));
        assert!(
            (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9,
            "{a:?} {b:?}"
        );
        let widened = (far.meters() / origin.meters()) as f32;
        assert!(
            (seen.distance / (near.distance * widened) - 1.0).abs() < 0.05,
            "{} for {}",
            seen.distance,
            near.distance * widened
        );
    }

    #[test]
    fn a_flight_ends_as_it_would_have_been_set_where_it_ends() {
        // A flight set from a view at the equator to a track 1 km wide at 60° north: the track,
        // twice as wide in the meters there, fitted twice as far. Once the frame has followed
        // the camera there, it ends as fitted from there.
        let at = |local: &Local| {
            let [east, north] = local.to_local(60.0, 10.0);
            [east, north, 0.0]
        };
        let mut view = view();
        view.local = Local::new(0.0, 10.0);
        let widened = (view.local.meters() / Local::new(60.0, 10.0).meters()) as f32;
        let from = OrbitCamera::top([0.0; 3], 5_000_000.0);
        let to = OrbitCamera::fit(at(&view.local), 500.0 * widened);
        view.fly = Some(Fly {
            started: None,
            from,
            to,
            seconds: FLY,
            zoom_only: false,
            arc: None,
        });
        view.camera = Some(to);
        view.follow_camera();
        let there = OrbitCamera::fit(at(&view.local), 500.0);
        let fly = view.fly.unwrap();
        assert!(
            (fly.to.distance / there.distance - 1.0).abs() < 1e-3,
            "{} for {}",
            fly.to.distance,
            there.distance
        );
    }

    /// A tilted camera 2 km from a target 100 m up, close up, and a zoom toward a point low on
    /// the view: where the place at `height` under the pointer is on the view after a step
    fn zoomed(
        land: impl Fn(f64, f64) -> Option<f32>,
        held: Option<Option<f32>>,
        height: f32,
    ) -> (Option<f32>, f32) {
        let local = Local::new(45.0, 6.0);
        let size = [1600.0, 1000.0];
        let pointer = [500.0, 800.0];
        let mut camera = OrbitCamera::top([0.0, 0.0, 100.0], 2000.0);
        camera.pitch = 0.6;
        // The place under the pointer at that height, before
        let eye = camera.eye();
        let way = camera.ray(pointer, size);
        let along = (f64::from(height) - eye[2]) / f64::from(way[2]);
        let place = [0, 1, 2].map(|k| (eye[k] + f64::from(way[k]) * along) as f32);
        let kept = zoom_view(
            &mut camera,
            0.8,
            (1.0, 1e7),
            Some(pointer),
            size,
            &local,
            &land,
            held,
        );
        let seen = camera.project(place, size).unwrap();
        (kept, (seen[0] - pointer[0]).hypot(seen[1] - pointer[1]))
    }

    #[test]
    fn a_zoom_keeps_the_height_of_the_land_it_started_toward() {
        // Its first step over land 300 m up: the place there stays under the pointer
        let (kept, off) = zoomed(|_, _| Some(300.0), None, 300.0);
        assert_eq!(kept, Some(300.0));
        assert!(off < 0.5, "{off} points off");
        // A later step, finer land come in at 120 m: still the place at 300 m
        let (kept, off) = zoomed(|_, _| Some(120.0), Some(kept), 300.0);
        assert_eq!(kept, Some(300.0));
        assert!(off < 0.5, "{off} points off");
    }

    #[test]
    fn a_zoom_over_land_not_there_yet_goes_toward_the_target_s_level() {
        let (kept, off) = zoomed(|_, _| None, None, 100.0);
        assert_eq!(kept, None);
        assert!(off < 0.5, "{off} points off");
        // Land nearly as high as the eye, 1229 m up: the target's level too
        let (_, off) = zoomed(|_, _| Some(1150.0), Some(Some(1150.0)), 100.0);
        assert!(off < 0.5, "{off} points off");
    }
}
