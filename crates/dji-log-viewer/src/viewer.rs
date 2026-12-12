//! The viewer: the session it shows, its layouts and its panels, and what happens to them
//! between frames. Its host draws its parts (the layouts' tabs, the panels, the timeline, the
//! toasts) where it wants them, commands it, and reads its events.

use std::ops::Range;

use egui::{Rect, Stroke, Ui};
use flight_model::FlightLog;
use flight_session::{Apply, Call, Caller, CommandError, Dispatched, ErrorCode, Session};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::features::{Feature, Features, Fixed};
use crate::ground::Ground;
use crate::jobs::Jobs;
use crate::layouts::{self, LayoutSpec, Layouts, Removed};
use crate::panels::charts::ChartsView;
use crate::panels::frames::FramesView;
use crate::panels::map::{
    self, Basemap, ColorBy, MapCamera, MapOverlays, MapSources, MapView, TileServer,
};
use crate::panels::{self, Edit, Pane, Panels, Template};
use crate::shortcuts::NEW_LAYOUT;
use crate::theme;
use crate::timeline;
use crate::toasts::{self, Toast};
use crate::ui::widgets::Tone;
use crate::units::Units;

/// The time between the frames of the playback: under a 60th of a second, so that the next one
/// is on the screen's next frame at 60 Hz, and on its second at 120 Hz
const PLAYBACK_FRAME: std::time::Duration = std::time::Duration::from_micros(14_000);
/// How far an arrow moves the playhead, in seconds
const ARROW_STEP: f64 = 10.0;

/// How a viewer starts: what its host chose, and the state it kept from the last time
#[derive(Default)]
pub struct ViewerOptions {
    /// The colors of the host, one palette per theme: the viewer's own by default
    pub palettes: theme::Palettes,
    pub state: ViewerState,
    /// What the host switched off
    pub features: Features,
    /// The settings the host chose for its users: they win over the state
    pub fixed: Fixed,
    /// The layouts of the first launch, and of a reset: the default ones without. The state's
    /// win while the user may change them ([`Feature::LayoutEdit`]).
    pub layouts: Option<Vec<LayoutSpec>>,
    /// The templates the user may add a layout from: all of them without
    pub templates: Option<Vec<Template>>,
    /// The panels the user may add: all of them without
    pub panels: Option<Vec<Pane>>,
    /// Where the map's tiles come from
    pub map: MapSources,
}

/// What a user changes in a viewer and finds again next time: the host keeps it where it wants,
/// from [`Viewer::state`], and gives it back in [`ViewerOptions::state`]
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewerState {
    pub theme: theme::Choice,
    pub units: Units,
    /// The layouts as they were left: the host's when none, or saved by another version
    pub layouts: Option<Layouts>,
    /// How the 3D map's camera moves with the aircraft
    pub map_camera: MapCamera,
    /// The buildings on the 3D map
    pub map_buildings: bool,
    /// What the map's land is painted with: aerial imagery, or a map of roads and land
    pub map_basemap: Basemap,
    /// What the track's colors show
    pub map_colors: ColorBy,
    /// The parts over the map named as the pointer goes over them
    pub hints: bool,
    /// The serial numbers shown only by their ends, and left out of the exports
    pub hide_serials: bool,
    /// The lines the user hid in the charts, as `chart/channel`
    pub hidden_lines: Vec<String>,
    /// The columns of the frames table, by channel id: the default ones when none
    pub frame_columns: Option<Vec<String>>,
    /// The widths the user gave the columns of the frames table, by channel id
    pub frame_widths: std::collections::BTreeMap<String, f32>,
}

impl Default for ViewerState {
    fn default() -> Self {
        ViewerState {
            theme: theme::Choice::default(),
            units: Units::default(),
            layouts: None,
            map_camera: MapCamera::default(),
            map_buildings: true,
            map_basemap: Basemap::default(),
            map_colors: ColorBy::default(),
            hints: true,
            hide_serials: false,
            hidden_lines: Vec::new(),
            frame_columns: None,
            frame_widths: Default::default(),
        }
    }
}

/// What happened in the viewer, for its host: drained once per frame with [`Viewer::events`]
#[derive(Debug)]
#[non_exhaustive]
pub enum Event {
    /// A command whose work ran off the UI thread (opening a log, an export) ended
    Finished {
        id: String,
        result: Result<Value, CommandError>,
    },
    /// A message for the user, when the host shows them itself ([`Feature::Toasts`] off)
    Notified {
        message: String,
        tone: Tone,
    },
    /// A flight opened: imported, or given by the host
    FlightLoaded,
    FlightClosed,
    /// A log couldn't be opened
    FlightFailed {
        error: CommandError,
    },
    /// An encrypted log waits for its keychains: open it again with them, or with a way to get
    /// them
    KeychainsNeeded {
        error: CommandError,
    },
    /// The playhead moved, at most once per frame: seconds since the flight's first frame
    PlayheadChanged {
        t: f64,
    },
    PlayingChanged {
        playing: bool,
    },
    SpeedChanged {
        speed: f64,
    },
    SelectionChanged {
        selection: Option<Range<f64>>,
    },
    /// Another layout opened
    LayoutChanged {
        index: usize,
        name: String,
    },
    /// What [`Viewer::state`] gives changed: the time to save it. Once a change is done, not
    /// while a panel is dragged.
    StateChanged,
}

/// The end of a command's work, with the command's id
type Ran = (String, Result<Apply, CommandError>);

pub struct Viewer {
    pub session: Session,
    layouts: Layouts,
    map: MapView,
    /// Chosen in the settings
    units: Units,
    /// The parts over the map named on hover
    hints: bool,
    /// The serial numbers shown only by their ends, and left out of the exports
    hide_serials: bool,
    theme: theme::Choice,
    palettes: theme::Palettes,
    charts: ChartsView,
    frames: FramesView,
    /// The ground under the open flight, from the elevation tiles
    ground: Ground,
    /// The open layout's tab, and the panels' open tabs, drawn this frame: joined once the
    /// frame is drawn
    layout_tab: Option<Rect>,
    panel_tabs: Vec<Rect>,
    toasts: Vec<Toast>,
    features: Features,
    fixed: Fixed,
    /// The host's layouts, for a reset
    default_layouts: Layouts,
    templates: Vec<Template>,
    catalog: Option<Vec<Pane>>,
    /// The layout whose map shows, by its id, and what it showed when it was last kept there
    map_of: Option<(u64, MapOverlays)>,
    /// The state given at creation, whose settings the host fixed are kept for when it no
    /// longer does
    given: ViewerState,
    /// The open layout, as last told to the host
    open_layout: (usize, String),
    /// Whether the state may have changed since it was last compared, and its hash then
    state_dirty: bool,
    state_hash: u64,
    ctx: egui::Context,
    /// The work of the commands, off the UI thread
    jobs: Jobs<Ran>,
    /// What happened, until the host reads it
    events: Vec<Event>,
}

impl Viewer {
    /// A viewer of this session. The map's renderer must be installed before
    /// ([`crate::install_map_renderer`]).
    pub fn new(ctx: &egui::Context, session: Session, options: ViewerOptions) -> Self {
        let fixed = options.fixed;
        let given = options.state;
        let theme = fixed.theme.unwrap_or(given.theme);
        theme::apply(ctx, &options.palettes, theme);
        let default_layouts = Layouts::from_specs(options.layouts.as_deref().unwrap_or_default());
        let layouts = given
            .layouts
            .clone()
            .filter(|_| options.features.has(Feature::LayoutEdit))
            .and_then(Layouts::loaded)
            .unwrap_or_else(|| default_layouts.clone());
        let open_layout = (layouts.active, layouts.tabs[layouts.active].name.clone());
        let mut map = MapView::new(ctx, &options.map);
        map.set_camera(given.map_camera);
        map.set_buildings(given.map_buildings);
        map.set_basemap(given.map_basemap);
        map.set_color_by(given.map_colors);
        let mut viewer = Viewer {
            session,
            layouts,
            map,
            units: fixed.units.unwrap_or(given.units),
            hints: given.hints,
            hide_serials: given.hide_serials,
            theme,
            palettes: options.palettes,
            charts: ChartsView::with_hidden(given.hidden_lines.iter().cloned().collect()),
            ground: Ground::new(ctx, options.map.elevation.clone()),
            frames: FramesView::with_columns(
                given.frame_columns.clone(),
                given.frame_widths.clone(),
            ),
            layout_tab: None,
            panel_tabs: Vec::new(),
            toasts: Vec::new(),
            features: options.features,
            fixed,
            default_layouts,
            templates: options.templates.unwrap_or_else(|| Template::ALL.to_vec()),
            catalog: options.panels,
            map_of: None,
            given,
            open_layout,
            state_dirty: false,
            state_hash: 0,
            ctx: ctx.clone(),
            jobs: Jobs::new(ctx),
            events: Vec::new(),
        };
        viewer.sync_map();
        viewer.state_hash = viewer.state_hash();
        viewer
    }

    /// First in a frame: the theme chosen, then the palette of the theme egui resolved from it
    /// and from the system, for everything drawn in this frame
    pub fn begin_frame(&mut self, ctx: &egui::Context) {
        if ctx.options(|o| o.theme_preference) != self.theme.into() {
            ctx.set_theme(self.theme);
        }
        theme::follow(ctx, &self.palettes);
        crate::ui::hint::set_shown(ctx, self.hints);
    }

    /// What to keep for next time: what the user chose, not what the host fixed
    pub fn state(&self) -> ViewerState {
        fn mine<T>(fixed: bool, given: T, current: T) -> T {
            if fixed {
                given
            } else {
                current
            }
        }
        let (fixed, given) = (&self.fixed, &self.given);
        ViewerState {
            theme: mine(fixed.theme.is_some(), given.theme, self.theme),
            units: mine(fixed.units.is_some(), given.units, self.units),
            // Not those of the host while the user may not change them
            layouts: if self.has(Feature::LayoutEdit) {
                let mut layouts = self.layouts.clone();
                // What the map shows, kept in its layout from the next frame on
                if let Some((id, loaded)) = self.map_of {
                    if let Some(layout) = layouts.by_id_mut(id) {
                        layout.map = self.live_overlays(loaded);
                    }
                }
                Some(layouts)
            } else {
                given.layouts.clone()
            },
            map_camera: self.map.camera(),
            map_buildings: self.map.buildings(),
            map_basemap: self.map.basemap(),
            map_colors: self.map.color_by(),
            hints: self.hints,
            hide_serials: self.hide_serials,
            hidden_lines: self.charts.hidden.iter().cloned().collect(),
            frame_columns: self.frames.columns.clone(),
            frame_widths: self.frames.widths.clone(),
        }
    }

    /// What the map shows now, as its layout keeps it: the sticks the host fixed aren't the
    /// layout's
    fn live_overlays(&self, kept: MapOverlays) -> MapOverlays {
        let mut live = self.map.overlays();
        if self.fixed.sticks.is_some() {
            live.sticks = kept.sticks;
        }
        live
    }

    /// Keeps what the user changed on the map in its layout, then shows what the open layout
    /// shows: when another one opened, or its own changed (a reset)
    fn sync_map(&mut self) {
        if let Some((id, kept)) = self.map_of {
            let live = self.live_overlays(kept);
            if live != kept {
                if let Some(layout) = self.layouts.by_id_mut(id) {
                    layout.map = live;
                }
                self.map_of = Some((id, live));
            }
        }
        let active = self.layouts.active();
        let open = (active.id(), active.map);
        if self.map_of != Some(open) {
            self.map.set_overlays(open.1);
            if let Some(sticks) = self.fixed.sticks {
                self.map.sticks = sticks;
            }
            self.map_of = Some(open);
        }
    }

    /// What the map of the open layout shows
    pub fn map_overlays(&self) -> MapOverlays {
        let active = self.layouts.active();
        match self.map_of {
            Some((id, _)) if id == active.id() => self.map.overlays(),
            _ => MapOverlays {
                sticks: self.fixed.sticks.unwrap_or(active.map.sticks),
                ..active.map
            },
        }
    }

    pub fn theme(&self) -> theme::Choice {
        self.theme
    }

    /// Follows from the next frame on; nothing when the host fixed the theme
    pub fn set_theme(&mut self, theme: theme::Choice) {
        if self.fixed.theme.is_none() && theme != self.theme {
            self.theme = theme;
            self.state_changed();
        }
    }

    /// Whether the parts over the map are named as the pointer goes over them
    pub fn hints(&self) -> bool {
        self.hints
    }

    pub fn set_hints(&mut self, hints: bool) {
        if hints != self.hints {
            self.hints = hints;
            self.state_changed();
        }
    }

    /// Whether the serial numbers are shown only by their ends, and left out of the exports
    pub fn hide_serials(&self) -> bool {
        self.hide_serials
    }

    pub fn set_hide_serials(&mut self, hide: bool) {
        if hide != self.hide_serials {
            self.hide_serials = hide;
            self.state_changed();
        }
    }

    pub fn units(&self) -> Units {
        self.units
    }

    /// Nothing when the host fixed the units
    /// The imagery draped on the map's land, none for a plain color: the land is fetched again
    pub fn set_map_imagery(&mut self, imagery: Option<TileServer>) {
        self.map.set_imagery(imagery);
    }

    /// The imagery draped on the map's land
    pub fn map_imagery(&self) -> Option<&TileServer> {
        self.map.imagery()
    }

    /// The vector tiles the map and its buildings are made of, none to leave them out: what was
    /// made of the others is made again
    pub fn set_map_vector(&mut self, vector: Option<TileServer>) {
        self.map.set_vector(vector);
    }

    /// The vector tiles the map and its buildings are made of
    pub fn map_vector(&self) -> Option<&TileServer> {
        self.map.vector()
    }

    pub fn set_units(&mut self, units: Units) {
        if self.fixed.units.is_none() && units != self.units {
            self.units = units;
            self.state_changed();
        }
    }

    /// The state may have changed: it is compared on a frame with no button held
    fn state_changed(&mut self) {
        self.state_dirty = true;
        self.ctx.request_repaint();
    }

    fn state_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        serde_json::to_vec(&self.state())
            .unwrap_or_default()
            .hash(&mut hasher);
        hasher.finish()
    }

    /// Tells the host when the state changed, once a change is done
    fn compare_state(&mut self, ctx: &egui::Context) {
        if !self.state_dirty || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        self.state_dirty = false;
        let hash = self.state_hash();
        if hash != self.state_hash {
            self.state_hash = hash;
            self.events.push(Event::StateChanged);
        }
    }

    pub fn features(&self) -> &Features {
        &self.features
    }

    /// Whether a feature is on, for the host's own controls around the viewer
    pub fn has(&self, feature: Feature) -> bool {
        self.features.has(feature)
    }

    /// Switches features on and off from the next frame on
    pub fn set_features(&mut self, features: Features) {
        self.features = features;
    }

    /// The settings the host fixed, which its settings leave out
    pub fn fixed(&self) -> &Fixed {
        &self.fixed
    }

    /// Draws in other colors from the next frame on
    pub fn set_palettes(&mut self, ctx: &egui::Context, palettes: theme::Palettes) {
        theme::set_palettes(ctx, &palettes);
        self.palettes = palettes;
    }

    /// Between frames, before drawing: the work that ended, the shortcuts, the playback, the
    /// toasts
    #[profiling::function]
    pub fn logic(&mut self, ctx: &egui::Context) {
        for ended in self.jobs.poll() {
            // A job that panics ends with an error of its command: `spawn_or` below
            let Ok((id, done)) = ended else { continue };
            let result = self.session.apply(done);
            if let ("flight_open", Err(error)) = (id.as_str(), &result) {
                let error = error.clone();
                self.events.push(if error.code == ErrorCode::Pending {
                    Event::KeychainsNeeded { error }
                } else {
                    Event::FlightFailed { error }
                });
            }
            self.events.push(Event::Finished { id, result });
        }
        self.ground.update(self.session.flight());
        self.compare_state(ctx);
        self.shortcuts(ctx);
        if self.session.is_playing() {
            // A long frame (the window was hidden) doesn't jump the playhead
            let dt = ctx.input(|i| i.stable_dt).min(0.1);
            self.session.tick(f64::from(dt));
            // At 60 frames a second, not at the screen's 120: the log has ten values a second,
            // the frames between them only cost. Asked a little early, so that a 120 Hz screen
            // draws every other frame rather than missing one in two.
            ctx.request_repaint_after(PLAYBACK_FRAME);
        }
        toasts::expire(&mut self.toasts, ctx);
    }

    /// Runs a command for the host, the session's or the viewer's ([`crate::commands`]): its
    /// result when it ran at once, `None` when its work runs off the UI thread, whose result
    /// comes as [`Event::Finished`]
    pub fn execute(&mut self, call: Call) -> Option<Result<Value, CommandError>> {
        self.dispatch(call.from(Caller::Host))
    }

    fn dispatch(&mut self, mut call: Call) -> Option<Result<Value, CommandError>> {
        // The exports leave the serial numbers out when they are hidden, unless the caller says
        if self.hide_serials && call.id == "flight_export" {
            if let Some(params) = call.params.as_object_mut() {
                params.entry("serials").or_insert(Value::Bool(false));
            }
        }
        if let Some(result) = self.view_command(&call) {
            // Only a command that changes the view: a question asked each frame, as the menu
            // bar's, would otherwise draw the next one, and so on
            let changes = crate::commands::COMMANDS
                .iter()
                .find(|spec| spec.id == call.id)
                .is_none_or(|spec| spec.effects.contains(flight_session::Effects::VIEW));
            if result.is_ok() && changes {
                self.state_changed();
            }
            return Some(result);
        }
        // The host's own controls follow it, the host does not
        if call.caller == Caller::Ui && call.id == "flight_export" && !self.has(Feature::Export) {
            let message = "Exports are switched off in this viewer.";
            return Some(Err(CommandError::new(ErrorCode::Unavailable, message)));
        }
        let id = call.id.clone();
        match self.session.dispatch(call) {
            Dispatched::Done(result) => Some(result),
            Dispatched::Work(work) => {
                let failed_id = id.clone();
                self.jobs
                    .spawn_or(async move { (id, work.await) }, move |message| {
                        (
                            failed_id,
                            Err(CommandError::new(ErrorCode::Internal, message)),
                        )
                    });
                None
            }
        }
    }

    /// The viewer's own commands, `None` for the others
    fn view_command(&mut self, call: &Call) -> Option<Result<Value, CommandError>> {
        let invalid = |message: &str| CommandError::new(ErrorCode::InvalidParams, message);
        let name = |key: &str| {
            call.params
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
        };
        Some(match call.id.as_str() {
            "layout_list" => {
                let layouts: Vec<Value> = self
                    .layouts
                    .tabs
                    .iter()
                    .map(|layout| json!({ "name": layout.name, "template": layout.template }))
                    .collect();
                Ok(json!({ "layouts": layouts, "active": self.layouts.active }))
            }
            "layout_open" => match call.params.get("index").and_then(Value::as_u64) {
                Some(index) if (index as usize) < self.layouts.tabs.len() => {
                    self.layouts.open(index as usize);
                    Ok(json!({}))
                }
                Some(_) => Err(
                    CommandError::new(ErrorCode::NotFound, "no layout at `index`")
                        .with_fix("See layout_list for the layouts."),
                ),
                None => Err(invalid("`index` must be a layout's index")),
            },
            "layout_add" => match serde_json::from_value::<LayoutSpec>(call.params.clone()) {
                Ok(spec) => {
                    self.layouts.add_spec(&spec);
                    Ok(json!({ "index": self.layouts.active }))
                }
                Err(error) => Err(invalid(&format!("not a layout: {error}"))),
            },
            // The host may change what it fixed: the value it fixes changes with it
            "theme_set" => match theme::Choice::from_name(name("theme")) {
                Some(choice) => {
                    self.fixed.theme = self.fixed.theme.map(|_| choice);
                    self.theme = choice;
                    Ok(json!({}))
                }
                None => Err(invalid("`theme` must be dark, light or system")),
            },
            "units_set" => match Units::from_name(name("units")) {
                Some(units) => {
                    self.fixed.units = self.fixed.units.map(|_| units);
                    self.units = units;
                    Ok(json!({}))
                }
                None => Err(invalid("`units` must be metric, kmh or imperial")),
            },
            "map_imagery_set" => match call.params.get("imagery") {
                Some(Value::Null) => {
                    self.map.set_imagery(None);
                    Ok(json!({}))
                }
                Some(server) => match serde_json::from_value::<TileServer>(server.clone()) {
                    Ok(server) => {
                        self.map.set_imagery(Some(server));
                        Ok(json!({}))
                    }
                    Err(error) => Err(invalid(&format!("not a tile server: {error}"))),
                },
                None => Err(invalid("`imagery` must be a tile server or null")),
            },
            "map_view_set" => self.set_map_view(&call.params),
            _ => return None,
        })
    }

    /// The map's view as `map_view_set` asks, all of it or nothing when a value is wrong
    fn set_map_view(&mut self, params: &Value) -> Result<Value, CommandError> {
        // To the open layout
        self.sync_map();
        let invalid = |message: String| CommandError::new(ErrorCode::InvalidParams, message);
        let camera = match params.get("camera") {
            None => None,
            Some(name) => Some(
                name.as_str()
                    .and_then(MapCamera::from_name)
                    .ok_or_else(|| invalid("`camera` must be free, follow or fpv".into()))?,
            ),
        };
        let mut switches = Vec::new();
        for key in std::iter::once("three_d").chain(crate::commands::MAP_OVERLAYS) {
            if let Some(value) = params.get(key) {
                let on = value
                    .as_bool()
                    .ok_or_else(|| invalid(format!("`{key}` must be true or false")))?;
                switches.push((key, on));
            }
        }
        if self.fixed.sticks.is_some() && params.get("sticks").is_some() {
            let message = "The host shows or hides the sticks in this viewer.";
            return Err(CommandError::new(ErrorCode::Unavailable, message));
        }
        if let Some(camera) = camera {
            self.map.set_camera(camera);
        }
        for (key, on) in switches {
            let map = &mut self.map;
            match key {
                "three_d" => map.switch_dimension(on),
                "status" => map.status = on,
                "values" => map.values = on,
                "attitude" => map.attitude = on,
                "battery" => map.battery = on,
                "obstacles" => map.obstacles = on,
                "gimbal" => map.gimbal = on,
                "traffic" => map.traffic = on,
                _ => map.sticks = on,
            }
        }
        Ok(json!({}))
    }

    /// What happened since the last time: the host reads it once per frame
    pub fn events(&mut self) -> Vec<Event> {
        let changes = self.session.changes();
        if changes.flight {
            self.events.push(match self.session.flight() {
                Some(_) => Event::FlightLoaded,
                None => Event::FlightClosed,
            });
        }
        if changes.playhead {
            let t = self.session.playhead();
            self.events.push(Event::PlayheadChanged { t });
        }
        if changes.playing {
            let playing = self.session.is_playing();
            self.events.push(Event::PlayingChanged { playing });
        }
        if changes.speed {
            let speed = self.session.speed();
            self.events.push(Event::SpeedChanged { speed });
        }
        if changes.selection {
            let selection = self.session.selection();
            self.events.push(Event::SelectionChanged { selection });
        }
        let open = (
            self.layouts.active,
            self.layouts.tabs[self.layouts.active].name.clone(),
        );
        if open != self.open_layout {
            self.open_layout = open.clone();
            let (index, name) = open;
            self.events.push(Event::LayoutChanged { index, name });
        }
        std::mem::take(&mut self.events)
    }

    /// Runs a command the viewer's own controls asked for: an error is a toast
    fn run(&mut self, call: Call) {
        if let Some(Err(error)) = self.dispatch(call) {
            self.toast(error.for_people(), Tone::Error);
        }
    }

    /// A message for the user: a toast, or an event for the host to show it
    pub fn toast(&mut self, message: String, tone: Tone) {
        if !self.has(Feature::Toasts) {
            self.events.push(Event::Notified { message, tone });
            return;
        }
        self.toasts.push(Toast {
            message,
            tone,
            // Set on the next frame, which knows the time
            until: f64::NAN,
            undo: None,
        });
    }

    /// Back to the layouts of the first launch
    pub fn reset_layouts(&mut self) {
        self.layouts = self.default_layouts.clone();
        self.state_changed();
        self.toast("The default layouts are back.".into(), Tone::Neutral);
    }

    /// Whether work of a command runs, or the map or the ground still loads what it shows
    pub fn is_busy(&self) -> bool {
        self.jobs.is_busy() || self.map.is_loading() || self.ground.is_loading()
    }

    /// A layout was removed: a toast offers to put it back
    fn removed(&mut self, removed: Removed) {
        if !self.has(Feature::Toasts) {
            let message = format!("The layout {} was deleted.", removed.name());
            self.toast(message, Tone::Neutral);
            return;
        }
        self.toasts.push(Toast {
            message: format!("The layout {} was deleted.", removed.name()),
            tone: Tone::Neutral,
            until: f64::NAN,
            undo: Some(removed),
        });
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if !self.has(Feature::Shortcuts) {
            return;
        }
        if self.session.flight().is_some()
            && self.has(Feature::LayoutEdit)
            && ctx.input_mut(|i| i.consume_shortcut(&NEW_LAYOUT))
        {
            self.layouts.add(None);
        }
        // ⌘1 to ⌘9 open a layout
        const DIGITS: [egui::Key; 9] = [
            egui::Key::Num1,
            egui::Key::Num2,
            egui::Key::Num3,
            egui::Key::Num4,
            egui::Key::Num5,
            egui::Key::Num6,
            egui::Key::Num7,
            egui::Key::Num8,
            egui::Key::Num9,
        ];
        for (index, key) in DIGITS.into_iter().enumerate() {
            let shortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key);
            if ctx.input_mut(|i| i.consume_shortcut(&shortcut)) {
                self.layouts.open(index);
            }
        }
        let typing = ctx.egui_wants_keyboard_input();
        if !typing
            && self.session.flight().is_some()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space))
        {
            let id = if self.session.is_playing() {
                "playback_pause"
            } else {
                "playback_play"
            };
            self.run(Call::new(id, json!({})));
        }
        // The arrows move the playhead by a few seconds, with Shift to the events, with Alt to the
        // changes of flight mode
        if typing || self.session.flight().is_none() {
            return;
        }
        for (key, direction, sign) in [
            (egui::Key::ArrowLeft, "previous", -1.0),
            (egui::Key::ArrowRight, "next", 1.0),
        ] {
            let params = json!({ "direction": direction });
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) {
                let t = self.session.playhead() + sign * ARROW_STEP;
                self.run(Call::new("playback_seek", json!({ "t": t })));
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, key)) {
                self.run(Call::new("playback_step_event", params));
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, key)) {
                self.run(Call::new("playback_step_flight_mode", params));
            }
        }
    }

    /// The tabs of the layouts, in `max_width` at most, for the host's top bar: the main
    /// navigation. Nothing without a flight.
    pub fn layout_bar(&mut self, ui: &mut Ui, max_width: f32) {
        self.layout_tab = None;
        if self.session.flight().is_none() || !self.has(Feature::LayoutTabs) {
            return;
        }
        let editable = self.has(Feature::LayoutEdit);
        let bar = layouts::bar(ui, &mut self.layouts, max_width, editable, &self.templates);
        if ui.input(|i| !i.events.is_empty()) {
            self.state_changed();
        }
        self.layout_tab = bar.open;
        if let Some(removed) = bar.removed {
            self.removed(removed);
        }
    }

    /// Joins the open layout's tab to the frame of the panels: once that frame is drawn
    pub fn join_layout_tab(&self, ui: &Ui) {
        if let Some(tab) = self.layout_tab {
            layouts::join_to_frame(ui, tab, &self.panel_tabs);
        }
    }

    /// The panels of the open layout, or the catalog when it has none, in the host's frame
    pub fn panels(&mut self, ui: &mut Ui) {
        self.panel_tabs.clear();
        self.sync_map();
        let others = self.layouts.others();
        let layout = self.layouts.active_mut();
        // The group shown alone was closed or moved: everything shows again
        if let Some(tile) = layout.maximized {
            if layout.tree.tiles.get(tile).is_none() {
                layout.maximized = None;
                panels::restore(&mut layout.tree);
            }
        }
        let maximized = layout.maximized;
        let tree = &mut layout.tree;
        let present = panels::panes(tree);
        if present.is_empty() {
            if !self.features.has(Feature::PanelAdd) {
                return;
            }
            let flight = self.session.flight().map(|f| &**f);
            if let Some(pane) = panels::catalog_grid(ui, flight, self.catalog.as_deref()) {
                panels::add_pane(tree, None, pane);
            }
            return;
        }
        let mut calls = Vec::new();
        let mut edits = Vec::new();
        let mut behavior = Panels {
            session: &self.session,
            map: &mut self.map,
            charts: &mut self.charts,
            ground: self.ground.log(),
            frames: &mut self.frames,
            units: self.units,
            hide_serials: self.hide_serials,
            features: &self.features,
            catalog: self.catalog.as_deref(),
            switches: map::Switches {
                sticks: self.fixed.sticks.is_none(),
            },
            calls: &mut calls,
            present,
            others,
            edits: &mut edits,
            maximized,
            open_tabs: Vec::new(),
        };
        let area = ui.max_rect();
        tree.ui(&mut behavior, ui);
        let open_tabs = std::mem::take(&mut behavior.open_tabs);
        // The frame's edge is around its line (1 point): the tiles touch it, with no margin
        round_corners(ui, area.expand(1.0));
        self.charts.end_frame(ui.ctx());
        if self.charts.take_hidden_changed() | self.frames.take_changed() {
            self.state_changed();
        }
        self.panel_tabs = open_tabs;
        for edit in edits {
            match edit {
                Edit::Add { to, pane } => {
                    panels::add_pane(&mut self.layouts.active_mut().tree, Some(to), pane)
                }
                Edit::Show(pane) => panels::show_pane(&mut self.layouts.active_mut().tree, pane),
                Edit::Move { tile, to } => self.layouts.move_pane(tile, to),
                Edit::Maximize(tile) => {
                    let layout = self.layouts.active_mut();
                    panels::maximize(&mut layout.tree, tile);
                    layout.maximized = Some(tile);
                }
                Edit::Restore => {
                    let layout = self.layouts.active_mut();
                    panels::restore(&mut layout.tree);
                    layout.maximized = None;
                }
            }
        }
        for call in calls {
            self.run(call);
        }
        // Panels moved, resized, added: compared once the pointer is up
        if ui.input(|i| !i.events.is_empty()) {
            self.state_changed();
        }
    }

    /// The whole viewer in `ui`, for a host that gives it a canvas and no frame of its own: the
    /// layouts' tabs and the flight's title above, the panels, the timeline below, the toasts
    /// over them. A host with its own frame draws the parts instead: [`Viewer::layout_bar`],
    /// [`Viewer::panels`], [`Viewer::timeline`], [`Viewer::toasts`].
    #[profiling::function]
    pub fn ui(&mut self, ui: &mut Ui) {
        use egui::{Frame, Margin};
        let chrome = Frame::new().fill(theme::chrome());
        let gap = theme::PANEL_GAP;
        let flight = self.session.flight().cloned();
        // The tabs reach down to the panels' frame: no margin below
        if self.has(Feature::LayoutTabs) && flight.is_some() {
            egui::Panel::top("viewer_top")
                .frame(chrome.inner_margin(Margin {
                    left: gap,
                    right: gap,
                    top: 6,
                    bottom: 0,
                }))
                .show_separator_line(false)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_height(layouts::TAB_HEIGHT);
                        let max_width = ui.available_width() - 16.0;
                        self.layout_bar(ui, max_width);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(flight) = &flight {
                                flight_title(ui, flight);
                            }
                        });
                    });
                });
        } else {
            self.layout_tab = None;
        }
        if self.has(Feature::Timeline) {
            egui::Panel::bottom("viewer_timeline")
                .frame(chrome.inner_margin(Margin::symmetric(gap, 8)))
                .show_separator_line(false)
                .show(ui, |ui| self.timeline(ui));
        }
        let top = if self.layout_tab.is_some() { 0 } else { gap };
        egui::CentralPanel::no_frame()
            .frame(chrome.inner_margin(Margin {
                left: gap,
                right: gap,
                top,
                bottom: if self.has(Feature::Timeline) { 0 } else { gap },
            }))
            .show(ui, |ui| {
                Frame::new()
                    .fill(theme::bg())
                    .stroke(Stroke::new(1.0, theme::line()))
                    .corner_radius(egui::CornerRadius::same(theme::PANEL_RADIUS))
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        if self.session.flight().is_some() {
                            self.panels(ui);
                        } else {
                            let detail = if self.is_busy() {
                                "Opening the flight…"
                            } else {
                                "The host opens one"
                            };
                            crate::ui::widgets::placeholder(
                                ui,
                                crate::ui::icons::Icon::Aircraft,
                                "No flight open",
                                detail,
                            );
                        }
                    });
            });
        self.join_layout_tab(ui);
        self.toasts(ui);
    }

    /// The timeline: the playback controls and the time bar
    pub fn timeline(&mut self, ui: &mut Ui) {
        if !self.has(Feature::Timeline) {
            return;
        }
        for call in timeline::ui(&self.session, ui) {
            self.run(call);
        }
    }

    /// The toasts, over everything
    pub fn toasts(&mut self, ui: &Ui) {
        match toasts::ui(&self.toasts, ui) {
            Some(toasts::Action::Undo(index)) => {
                let toast = self.toasts.remove(index);
                if let Some(removed) = toast.undo {
                    self.layouts.restore(removed);
                    self.state_changed();
                }
            }
            Some(toasts::Action::Close(index)) => {
                self.toasts.remove(index);
            }
            None => {}
        }
    }
}

/// The aircraft's name, else its model
pub fn title(flight: &FlightLog) -> String {
    let aircraft = &flight.meta.aircraft;
    aircraft
        .name
        .clone()
        .or_else(|| aircraft.model.clone())
        .unwrap_or_else(|| "Flight".to_owned())
}

/// The open flight's name, then its date, in what room is left: the date goes first, then the name
pub fn flight_title(ui: &mut Ui, flight: &FlightLog) {
    let width = |text: &str, font: egui::FontId| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font, theme::ink())
            .size()
            .x
            + ui.spacing().item_spacing.x
    };
    let mut room = ui.available_width() - 16.0;
    let name = Some(title(flight)).filter(|text| {
        room -= width(text, theme::semibold(14.0));
        room >= 0.0
    });
    let date = flight
        .summary
        .start
        .map(|start| start.format("%Y-%m-%d %H:%M UTC").to_string())
        .filter(|text| {
            room -= width(text, theme::body(13.0));
            room >= 0.0
        });
    let label = |ui: &mut Ui, text: String, font: egui::FontId, color| {
        ui.add(
            egui::Label::new(egui::RichText::new(text).font(font).color(color)).selectable(false),
        );
    };
    if let Some(date) = date {
        label(ui, date, theme::body(13.0), theme::ink_3());
    }
    if let Some(name) = name {
        label(ui, name, theme::semibold(14.0), theme::ink());
    }
}

/// The tiles are square: what they draw in the corners of the rounded frame is covered with the
/// color around it, and the frame's line drawn again there
fn round_corners(ui: &Ui, frame: Rect) {
    const STEPS: usize = 16;
    let r = f32::from(theme::PANEL_RADIUS);
    let painter = ui.painter();
    let corners = [
        (frame.left_top(), egui::vec2(r, r), 180.0_f32),
        (frame.right_top(), egui::vec2(-r, r), 270.0),
        (frame.right_bottom(), egui::vec2(-r, -r), 0.0),
        (frame.left_bottom(), egui::vec2(r, -r), 90.0),
    ];
    for (corner, offset, from) in corners {
        let center = corner + offset;
        let arc = |radius: f32| -> Vec<egui::Pos2> {
            (0..=STEPS)
                .map(|i| {
                    let angle = (from + 90.0 * i as f32 / STEPS as f32).to_radians();
                    center + radius * egui::vec2(angle.cos(), angle.sin())
                })
                .collect()
        };
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(corner, theme::chrome());
        for point in arc(r) {
            mesh.colored_vertex(point, theme::chrome());
        }
        for i in 1..=STEPS as u32 {
            mesh.add_triangle(0, i, i + 1);
        }
        painter.add(mesh);
        // Opaque: drawn over the frame's own line where nothing covered it, a translucent one
        // would show twice as strong
        let line = theme::over(theme::line(), theme::bg());
        // A little along the straight edges at both ends, so that no pixel is left between
        // them and the arc
        let mut points = arc(r - 0.5);
        let tangent = |degrees: f32| {
            let angle = degrees.to_radians();
            egui::vec2(-angle.sin(), angle.cos())
        };
        let (first, last) = (points[0], points[STEPS]);
        points.insert(0, first - 1.5 * tangent(from));
        points.push(last + 1.5 * tangent(from + 90.0));
        painter.line(points, Stroke::new(1.0, line));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_keeps_what_was_chosen() {
        let state = ViewerState {
            theme: theme::Choice::Light,
            units: Units::Imperial,
            map_camera: MapCamera::Fpv,
            map_buildings: false,
            map_basemap: Basemap::Map,
            map_colors: ColorBy::Video,
            ..ViewerState::default()
        };
        let json = serde_json::to_string(&state).unwrap();
        let back: ViewerState = serde_json::from_str(&json).unwrap();
        assert_eq!(back.theme, theme::Choice::Light);
        assert_eq!(back.units, Units::Imperial);
        assert_eq!(back.map_camera, MapCamera::Fpv);
        assert!(!back.map_buildings);
        assert_eq!(back.map_basemap, Basemap::Map);
        assert_eq!(back.map_colors, ColorBy::Video);
        assert!(back.layouts.is_none());
    }

    #[test]
    fn what_a_state_lacks_is_the_default() {
        let state: ViewerState = serde_json::from_str(r#"{"units": "Imperial"}"#).unwrap();
        assert_eq!(state.units, Units::Imperial);
        assert!(state.layouts.is_none());
    }

    #[test]
    fn the_hosts_layouts_show_unless_the_user_may_change_them() {
        let saved = ViewerState {
            layouts: Some(Layouts::of(&[None])),
            ..ViewerState::default()
        };
        let host = Some(vec![LayoutSpec::template(Template::Battery)]);
        let editable = viewer(ViewerOptions {
            state: saved.clone(),
            layouts: host.clone(),
            ..ViewerOptions::default()
        });
        assert_eq!(editable.layouts.tabs[0].name, "Layout");
        let fixed = viewer(ViewerOptions {
            state: saved,
            layouts: host,
            features: Features::without([Feature::LayoutEdit]),
            ..ViewerOptions::default()
        });
        assert_eq!(fixed.layouts.tabs[0].name, "Battery");
        // What the user had is kept for when the host lets them change it again
        assert_eq!(fixed.state().layouts.unwrap().tabs[0].name, "Layout");
    }

    fn viewer(options: ViewerOptions) -> Viewer {
        Viewer::new(&egui::Context::default(), Session::new(), options)
    }

    #[test]
    fn what_the_host_fixed_wins_and_the_users_choice_is_kept() {
        let mut viewer = viewer(ViewerOptions {
            state: ViewerState {
                units: Units::Imperial,
                ..ViewerState::default()
            },
            fixed: Fixed {
                units: Some(Units::Metric),
                ..Fixed::default()
            },
            ..ViewerOptions::default()
        });
        assert_eq!(viewer.units(), Units::Metric);
        viewer.set_units(Units::Imperial);
        assert_eq!(viewer.units(), Units::Metric);
        let state = viewer.state();
        assert_eq!(state.units, Units::Imperial);
    }

    #[test]
    fn without_toasts_messages_go_to_the_host() {
        let mut viewer = viewer(ViewerOptions {
            features: Features::without([Feature::Toasts]),
            ..ViewerOptions::default()
        });
        viewer.toast("Hello".into(), Tone::Neutral);
        assert!(viewer.toasts.is_empty());
        assert!(matches!(
            viewer.events().as_slice(),
            [Event::Notified { message, .. }] if message == "Hello"
        ));
    }

    #[test]
    fn without_exports_the_viewers_controls_may_not_export_but_the_host_may() {
        let mut viewer = viewer(ViewerOptions {
            features: Features::without([Feature::Export]),
            ..ViewerOptions::default()
        });
        let call = Call::new("flight_export", json!({ "format": "gpx" }));
        let error = viewer.dispatch(call.clone()).unwrap().unwrap_err();
        assert_eq!(error.code, ErrorCode::Unavailable);
        // The host's call goes on, to find no flight open
        let error = viewer.execute(call).unwrap().unwrap_err();
        assert_eq!(error.fix.as_deref(), Some("Open a flight log first."));
    }

    #[test]
    fn a_host_lists_opens_and_adds_layouts() {
        let mut viewer = viewer(ViewerOptions::default());
        let list = viewer
            .execute(Call::new("layout_list", json!({})))
            .unwrap()
            .unwrap();
        assert_eq!(list["layouts"][1]["template"], "battery");
        assert_eq!(list["active"], 0);
        viewer
            .execute(Call::new("layout_open", json!({ "index": 2 })))
            .unwrap()
            .unwrap();
        let added = viewer
            .execute(Call::new(
                "layout_add",
                json!({ "name": "Mine", "panels": { "row": ["map", "telemetry"] } }),
            ))
            .unwrap()
            .unwrap();
        assert_eq!(added["index"], 5);
        let error = viewer
            .execute(Call::new("layout_open", json!({ "index": 9 })))
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
        let events = viewer.events();
        assert!(matches!(
            events.as_slice(),
            [Event::LayoutChanged { index: 5, name }] if name == "Mine"
        ));
    }

    #[test]
    fn the_host_changes_what_it_fixed() {
        let mut viewer = viewer(ViewerOptions {
            fixed: Fixed {
                theme: Some(theme::Choice::Dark),
                ..Fixed::default()
            },
            ..ViewerOptions::default()
        });
        viewer
            .execute(Call::new("theme_set", json!({ "theme": "light" })))
            .unwrap()
            .unwrap();
        assert_eq!(viewer.theme(), theme::Choice::Light);
        assert_eq!(viewer.fixed().theme, Some(theme::Choice::Light));
        let error = viewer
            .execute(Call::new("units_set", json!({ "units": "furlongs" })))
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidParams);
    }

    #[test]
    fn the_hidden_lines_of_the_charts_come_back() {
        let state = ViewerState {
            hidden_lines: vec!["cells/battery.cell_voltage.1".to_owned()],
            ..ViewerState::default()
        };
        let viewer = viewer(ViewerOptions {
            state,
            ..ViewerOptions::default()
        });
        assert_eq!(
            viewer.state().hidden_lines,
            ["cells/battery.cell_voltage.1"]
        );
    }

    #[test]
    fn the_columns_of_the_frames_come_back() {
        let columns = Some(vec!["satellites".to_owned(), "flight_mode".to_owned()]);
        let state = ViewerState {
            frame_columns: columns.clone(),
            ..ViewerState::default()
        };
        let viewer = viewer(ViewerOptions {
            state,
            ..ViewerOptions::default()
        });
        assert_eq!(viewer.state().frame_columns, columns);
    }

    #[test]
    fn a_question_leaves_the_state_as_it_is() {
        let mut viewer = viewer(ViewerOptions::default());
        viewer.state_dirty = false;
        viewer
            .execute(Call::new("layout_list", json!({})))
            .unwrap()
            .unwrap();
        // Else a host asking it each frame would draw the next one, and so on
        assert!(!viewer.state_dirty);
        viewer
            .execute(Call::new("map_view_set", json!({ "camera": "follow" })))
            .unwrap()
            .unwrap();
        assert!(viewer.state_dirty);
    }

    #[test]
    fn a_host_sets_the_maps_view_all_of_it_or_nothing() {
        let mut viewer = viewer(ViewerOptions::default());
        viewer
            .execute(Call::new(
                "map_view_set",
                json!({ "camera": "fpv", "battery": false }),
            ))
            .unwrap()
            .unwrap();
        assert_eq!(viewer.state().map_camera, MapCamera::Fpv);
        let map = viewer.map_overlays();
        assert!(!map.battery);
        assert!(map.values);
        let error = viewer
            .execute(Call::new(
                "map_view_set",
                json!({ "camera": "free", "gimbal": "no" }),
            ))
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidParams);
        assert_eq!(viewer.state().map_camera, MapCamera::Fpv);
    }

    #[test]
    fn each_layout_keeps_what_its_map_shows() {
        let mut viewer = viewer(ViewerOptions::default());
        fn run(viewer: &mut Viewer, name: &str, params: Value) {
            viewer.execute(Call::new(name, params)).unwrap().unwrap();
        }
        // Flight, open first, then Data in 2D beside the frames
        run(
            &mut viewer,
            "map_view_set",
            json!({ "three_d": true, "sticks": false }),
        );
        run(&mut viewer, "layout_open", json!({ "index": 4 }));
        let data = viewer.map_overlays();
        assert!(!data.three_d && !data.values && data.status);
        run(&mut viewer, "map_view_set", json!({ "values": true }));
        assert!(viewer.map_overlays().values);
        run(&mut viewer, "layout_open", json!({ "index": 0 }));
        let flight = viewer.map_overlays();
        assert!(flight.three_d && !flight.sticks && flight.values);
        // Kept with the layouts
        let layouts = viewer.state().layouts.unwrap();
        assert!(layouts.tabs[0].map.three_d);
        assert!(layouts.tabs[4].map.values && !layouts.tabs[4].map.three_d);
    }

    #[test]
    fn the_state_changed_is_told_once() {
        let ctx = egui::Context::default();
        let mut viewer = viewer(ViewerOptions::default());
        viewer.logic(&ctx);
        assert!(viewer.events().is_empty());
        viewer.set_units(Units::Imperial);
        viewer.logic(&ctx);
        assert!(matches!(viewer.events().as_slice(), [Event::StateChanged]));
        viewer.logic(&ctx);
        assert!(viewer.events().is_empty());
    }

    /// Native only: the import is awaited with pollster
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_session_changes_are_events() {
        let mut viewer = viewer(ViewerOptions::default());
        let source = flight_session::Source {
            name: "spark.txt".into(),
            bytes: include_bytes!("../../dji-log-parser/tests/fixtures/v11_spark.txt").to_vec(),
        };
        let call = Call::new("flight_open", json!({})).with_source(source);
        pollster::block_on(viewer.session.run(call)).unwrap();
        assert!(matches!(viewer.events().as_slice(), [Event::FlightLoaded]));
        viewer
            .execute(Call::new("playback_seek", json!({ "t": 12 })))
            .unwrap()
            .unwrap();
        viewer
            .execute(Call::new("playback_seek", json!({ "t": 15 })))
            .unwrap()
            .unwrap();
        assert!(matches!(
            viewer.events().as_slice(),
            [Event::PlayheadChanged { t }] if *t == 15.0
        ));
        viewer.session.close_flight();
        // The playhead back to 0 with it
        assert!(matches!(
            viewer.events().as_slice(),
            [Event::FlightClosed, Event::PlayheadChanged { .. }]
        ));
    }
}
