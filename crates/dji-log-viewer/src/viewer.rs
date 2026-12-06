//! The viewer: the session it shows, its layouts and its panels, and what happens to them
//! between frames. Its host draws its parts (the layouts' tabs, the panels, the timeline, the
//! toasts) where it wants them, commands it, and reads its events.

use egui::{Rect, Stroke, Ui};
use flight_model::FlightLog;
use flight_session::{Apply, Call, CommandError, Dispatched, ErrorCode, Session};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::features::{Feature, Features, Fixed};
use crate::jobs::Jobs;
use crate::layouts::{self, LayoutSpec, Layouts, Removed};
use crate::panels::charts::ChartsView;
use crate::panels::map::{self, Basemap, MapSources, MapView};
use crate::panels::{self, Edit, Pane, Panels, Template};
use crate::shortcuts::NEW_LAYOUT;
use crate::theme;
use crate::timeline;
use crate::toasts::{self, Toast};
use crate::ui::widgets::Tone;
use crate::units::Units;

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
    pub basemap: Basemap,
    /// The sticks of the remote controller over the map
    pub sticks: bool,
}

impl Default for ViewerState {
    fn default() -> Self {
        ViewerState {
            theme: theme::Choice::default(),
            units: Units::default(),
            layouts: None,
            basemap: Basemap::default(),
            sticks: true,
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
    Notified { message: String, tone: Tone },
}

/// The end of a command's work, with the command's id
type Ran = (String, Result<Apply, CommandError>);

pub struct Viewer {
    pub session: Session,
    layouts: Layouts,
    map: MapView,
    /// Chosen in the settings
    units: Units,
    theme: theme::Choice,
    palettes: theme::Palettes,
    charts: ChartsView,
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
    /// The state given at creation, whose settings the host fixed are kept for when it no
    /// longer does
    given: ViewerState,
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
        let mut map = MapView::new(ctx, &options.map);
        map.basemap = fixed.basemap.unwrap_or(given.basemap);
        map.sticks = fixed.sticks.unwrap_or(given.sticks);
        Viewer {
            session,
            layouts,
            map,
            units: fixed.units.unwrap_or(given.units),
            theme,
            palettes: options.palettes,
            charts: ChartsView::default(),
            layout_tab: None,
            panel_tabs: Vec::new(),
            toasts: Vec::new(),
            features: options.features,
            fixed,
            default_layouts,
            templates: options.templates.unwrap_or_else(|| Template::ALL.to_vec()),
            catalog: options.panels,
            given,
            jobs: Jobs::new(ctx),
            events: Vec::new(),
        }
    }

    /// First in a frame: the theme chosen, then the palette of the theme egui resolved from it
    /// and from the system, for everything drawn in this frame
    pub fn begin_frame(&mut self, ctx: &egui::Context) {
        if ctx.options(|o| o.theme_preference) != self.theme.into() {
            ctx.set_theme(self.theme);
        }
        theme::follow(ctx, &self.palettes);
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
                Some(self.layouts.clone())
            } else {
                given.layouts.clone()
            },
            basemap: mine(fixed.basemap.is_some(), given.basemap, self.map.basemap),
            sticks: mine(fixed.sticks.is_some(), given.sticks, self.map.sticks),
        }
    }

    pub fn theme(&self) -> theme::Choice {
        self.theme
    }

    /// Follows from the next frame on; nothing when the host fixed the theme
    pub fn set_theme(&mut self, theme: theme::Choice) {
        if self.fixed.theme.is_none() {
            self.theme = theme;
        }
    }

    pub fn units(&self) -> Units {
        self.units
    }

    /// Nothing when the host fixed the units
    pub fn set_units(&mut self, units: Units) {
        if self.fixed.units.is_none() {
            self.units = units;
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
    pub fn logic(&mut self, ctx: &egui::Context) {
        for ended in self.jobs.poll() {
            // A job that panics ends with an error of its command: `spawn_or` below
            let Ok((id, done)) = ended else { continue };
            let result = self.session.apply(done);
            self.events.push(Event::Finished { id, result });
        }
        self.shortcuts(ctx);
        if self.session.is_playing() {
            // A long frame (the window was hidden) doesn't jump the playhead
            let dt = ctx.input(|i| i.stable_dt).min(0.1);
            self.session.tick(f64::from(dt));
            ctx.request_repaint();
        }
        toasts::expire(&mut self.toasts, ctx);
    }

    /// Runs a command for the host: its result when it ran at once, `None` when its work runs
    /// off the UI thread, whose result comes as [`Event::Finished`]
    pub fn execute(&mut self, call: Call) -> Option<Result<Value, CommandError>> {
        if call.id == "flight_export" && !self.has(Feature::Export) {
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

    /// What happened since the last time: the host reads it once per frame
    pub fn events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Runs a command the viewer's own controls asked for: an error is a toast
    fn run(&mut self, call: Call) {
        if let Some(Err(error)) = self.execute(call) {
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
        self.toast("The default layouts are back.".into(), Tone::Neutral);
    }

    /// Whether work of a command runs, or the map still loads what it shows
    pub fn is_busy(&self) -> bool {
        self.jobs.is_busy() || self.map.is_loading()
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
        // The arrows step through the events, and with Shift through the flight modes
        if typing || self.session.flight().is_none() {
            return;
        }
        for (key, direction) in [
            (egui::Key::ArrowLeft, "previous"),
            (egui::Key::ArrowRight, "next"),
        ] {
            let params = json!({ "direction": direction });
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) {
                self.run(Call::new("playback_step_event", params));
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, key)) {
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
            units: self.units,
            features: &self.features,
            catalog: self.catalog.as_deref(),
            switches: map::Switches {
                basemap: self.fixed.basemap.is_none() && self.features.has(Feature::BasemapSwitch),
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
            basemap: Basemap::Satellite,
            sticks: false,
            ..ViewerState::default()
        };
        let json = serde_json::to_string(&state).unwrap();
        let back: ViewerState = serde_json::from_str(&json).unwrap();
        assert_eq!(back.theme, theme::Choice::Light);
        assert_eq!(back.units, Units::Imperial);
        assert_eq!(back.basemap, Basemap::Satellite);
        assert!(!back.sticks);
        assert!(back.layouts.is_none());
    }

    #[test]
    fn what_a_state_lacks_is_the_default() {
        let state: ViewerState = serde_json::from_str(r#"{"units": "Imperial"}"#).unwrap();
        assert_eq!(state.units, Units::Imperial);
        assert!(state.sticks);
        assert_eq!(state.basemap, Basemap::default());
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
                basemap: Basemap::Satellite,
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
        assert_eq!(state.basemap, Basemap::Satellite);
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
    fn without_exports_the_command_is_refused() {
        let mut viewer = viewer(ViewerOptions {
            features: Features::without([Feature::Export]),
            ..ViewerOptions::default()
        });
        let call = Call::new("flight_export", json!({ "format": "gpx" }));
        let error = viewer.execute(call).unwrap().unwrap_err();
        assert_eq!(error.code, ErrorCode::Unavailable);
    }
}
