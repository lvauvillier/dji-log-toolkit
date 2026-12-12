//! The app around the viewer: the DJI key, the files, its jobs and what happens
//! between frames. Drawing is in `shell.rs`.

use std::sync::Arc;

use dji_log_viewer::jobs::{Ended, Jobs};
use dji_log_viewer::panels::map::{MapSources, TileServer};
use dji_log_viewer::ui::widgets::Tone;
use dji_log_viewer::{Event, Viewer, ViewerOptions, ViewerState};
use flight_export::Format as Export;
use flight_import::{DjiApi, NoKeychains};
use flight_session::{Call, CommandError, ErrorCode, Session, Source};
use serde_json::json;

use crate::key::{self, Key};
use crate::settings::{Action, KeyState, Settings};
use crate::{files, shell};

/// What a job brings back
pub enum Done {
    /// The file picker closed, with a file or not
    Picked(Option<Source>),
    /// A dropped file, or one given at launch, was read
    Read(Result<Source, String>),
    KeyLoaded(Result<Option<Key>, String>),
    /// What DJI said of a key typed, before it is kept
    KeyChecked(String, key::Check),
    /// The key kept, with why it couldn't be checked, or why it wasn't kept
    KeySaved(Result<Key, String>, Option<String>),
    KeyRemoved(Result<(), String>),
    /// An export was saved, under this name, or its dialog closed
    Exported(Result<Option<String>, String>),
    /// A tile came with a Mapbox token, or why not
    TokenChecked(String, Result<(), String>),
}

/// Where the viewer's state is saved
const STATE_KEY: &str = "viewer";
/// The Mapbox token set in the settings, whose imagery the map shows in place of the viewer's own
const MAPBOX_KEY: &str = "mapbox_token";

/// The shortcuts, with ⌘ on macOS and Ctrl elsewhere; tooltips name them with
/// [`shortcut_tip`], in the system's way
pub const OPEN: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::O);
/// The usual shortcut of an app's settings
pub const SETTINGS: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Comma);

pub struct ViewerApp {
    /// The viewer of the open flight: the app is its host
    pub viewer: Viewer,
    /// What runs now, shown in the top bar
    pub activity: Option<String>,
    pub key: KeyState,
    pub settings: Settings,
    /// The about window is open
    pub about: bool,
    /// What draws the app, for the about window
    pub renderer: String,
    /// A log opened without its keys: it opens again once a key is set
    waiting: Option<Source>,
    /// The dialog of the log that waits: why, or none when no key is set
    pub key_needed: Option<Option<String>>,
    jobs: Jobs<Done>,
    /// Where to put the playhead once the flight is open
    open_at: Option<f64>,
    /// The file name of the open flight's log
    flight_name: Option<String>,
    /// The window's title, set when it changes
    window_title: String,
    /// The log being opened, kept in case it must wait for its keys
    opening: Option<Source>,
    /// A setting was chosen: saved at the end of this frame rather than at the next autosave,
    /// which a quit without the app's own (a kill, Ctrl-C) would never reach
    save_now: bool,
    #[cfg(not(target_arch = "wasm32"))]
    screenshot: Option<Screenshot>,
    /// The app's menu in the menu bar, which has the shortcuts
    #[cfg(target_os = "macos")]
    menu: Option<crate::menu::NativeMenu>,
}

/// What the app kept under `key` between launches
fn stored<T: serde::de::DeserializeOwned>(
    cc: &eframe::CreationContext<'_>,
    key: &str,
) -> Option<T> {
    cc.storage
        .and_then(|storage| eframe::get_value(storage, key))
}

/// The state as earlier builds saved it, each part under its own key
fn stored_apart(cc: &eframe::CreationContext<'_>) -> ViewerState {
    let default = ViewerState::default();
    ViewerState {
        theme: stored(cc, "theme").unwrap_or(default.theme),
        units: stored(cc, "units").unwrap_or(default.units),
        layouts: stored(cc, "layouts"),
        ..default
    }
}

/// The map's tiles the environment asks for at launch: `VIEWER_MAP=none` for none, as a host
/// that makes no outside request, and `VIEWER_IMAGERY` for an imagery server's URL
#[cfg(not(target_arch = "wasm32"))]
fn launch_map(mut map: MapSources) -> MapSources {
    if std::env::var("VIEWER_MAP").as_deref() == Ok("none") {
        return MapSources::none();
    }
    // A Mapbox token, as one set in the settings
    if let Ok(token) = std::env::var("VIEWER_MAPBOX") {
        map = crate::settings::mapbox_sources(&token);
    }
    if let Ok(url) = std::env::var("VIEWER_IMAGERY") {
        map.imagery = Some(TileServer::new(url.clone(), crate::settings::host_of(&url)));
    }
    map
}

/// What the environment asks for at launch, to look at the viewer in a given state
#[cfg(not(target_arch = "wasm32"))]
fn launch_state(mut state: ViewerState) -> ViewerState {
    use std::env::var_os;

    if let Some(units) =
        var_os("VIEWER_UNITS").and_then(|u| dji_log_viewer::units::Units::from_name(u.to_str()?))
    {
        state.units = units;
    }
    // The serial numbers hidden, as by the setting
    if var_os("VIEWER_HIDE_SERIALS").is_some() {
        state.hide_serials = true;
    }
    // The land as a map, or as aerial imagery
    if let Some(basemap) = var_os("VIEWER_BASEMAP") {
        state.map_basemap = if basemap == "map" {
            dji_log_viewer::panels::map::Basemap::Map
        } else {
            dji_log_viewer::panels::map::Basemap::Satellite
        };
    }
    // What the track's colors show: speed, height, distance, time or video
    if let Some(colors) = var_os("VIEWER_COLORS").and_then(|c| c.into_string().ok()) {
        if let Ok(colors) = serde_json::from_value(serde_json::Value::String(colors)) {
            state.map_colors = colors;
        }
    }
    // The 3D camera: free, follow, fpv or pilot
    if let Some(camera) = var_os("VIEWER_CAMERA").and_then(|c| c.into_string().ok()) {
        state.map_camera = match camera.as_str() {
            "follow" => dji_log_viewer::panels::map::MapCamera::Follow,
            "fpv" => dji_log_viewer::panels::map::MapCamera::Fpv,
            "pilot" => dji_log_viewer::panels::map::MapCamera::Pilot,
            _ => dji_log_viewer::panels::map::MapCamera::Free,
        };
    }
    // Layouts by template name, `empty` for an empty one, the last one open
    if let Some(names) = var_os("VIEWER_LAYOUTS").and_then(|n| n.into_string().ok()) {
        let templates: Vec<_> = names
            .split(',')
            .map(|name| {
                dji_log_viewer::panels::Template::ALL
                    .into_iter()
                    .find(|t| t.title().eq_ignore_ascii_case(name))
            })
            .collect();
        state.layouts = Some(dji_log_viewer::layouts::Layouts::of(&templates));
    }
    // The group of a panel shown alone, in the open layout
    if let Some(pane) = var_os("VIEWER_MAXIMIZE").and_then(|p| p.into_string().ok()) {
        let layout = state.layouts.get_or_insert_default().active_mut();
        // Each panel in its group of tabs, as once drawn
        layout.tree.simplify(&egui_tiles::SimplificationOptions {
            all_panes_must_have_tabs: true,
            ..Default::default()
        });
        let pane = dji_log_viewer::panels::Pane::from(pane);
        if let Some(group) = layout
            .tree
            .tiles
            .find_pane(&pane)
            .and_then(|tile| layout.tree.tiles.parent_of(tile))
        {
            dji_log_viewer::panels::maximize(&mut layout.tree, group);
            layout.maximized = Some(group);
        }
    }
    if let Some(choice) =
        var_os("VIEWER_THEME").and_then(|t| dji_log_viewer::theme::Choice::from_name(t.to_str()?))
    {
        state.theme = choice;
    }
    state
}

/// The features to switch off at launch, by name, to look at the viewer as a host would set it
#[cfg(not(target_arch = "wasm32"))]
fn launch_features() -> dji_log_viewer::Features {
    let names = std::env::var("VIEWER_DISABLE").unwrap_or_default();
    dji_log_viewer::Features::without(
        names
            .split(',')
            .filter_map(|name| serde_json::from_value(json!(name.trim())).ok()),
    )
}

impl ViewerApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // What was chosen and kept between launches
        let state = stored(cc, STATE_KEY).unwrap_or_else(|| stored_apart(cc));
        #[cfg(not(target_arch = "wasm32"))]
        let state = launch_state(state);
        let mapbox = stored::<Option<String>>(cc, MAPBOX_KEY).flatten();
        // The token kept, shown in its field: it is public
        let settings = Settings {
            token_draft: mapbox.clone().unwrap_or_default(),
            mapbox,
            ..Settings::default()
        };
        let map = settings.map_sources();
        #[cfg(not(target_arch = "wasm32"))]
        let map = launch_map(map);
        let options = ViewerOptions {
            state,
            #[cfg(not(target_arch = "wasm32"))]
            features: launch_features(),
            map,
            ..ViewerOptions::default()
        };
        // The 3D scene draws with wgpu, which eframe always uses here
        dji_log_viewer::install_map_renderer(cc.wgpu_render_state.as_ref());
        let mut app = ViewerApp {
            viewer: Viewer::new(&cc.egui_ctx, Session::new(), options),
            activity: None,
            key: KeyState::Loading,
            settings,
            about: false,
            renderer: crate::about::renderer(cc.wgpu_render_state.as_ref()),
            waiting: None,
            key_needed: None,
            jobs: Jobs::new(&cc.egui_ctx),
            open_at: None,
            flight_name: None,
            window_title: String::new(),
            opening: None,
            save_now: false,
            #[cfg(not(target_arch = "wasm32"))]
            screenshot: None,
            #[cfg(target_os = "macos")]
            menu: crate::menu::NativeMenu::install(&cc.egui_ctx),
        };
        #[cfg(not(target_arch = "wasm32"))]
        app.launch_options();
        #[cfg(not(target_arch = "wasm32"))]
        if app.screenshot.is_some() {
            app.jobs
                .spawn(async { Done::KeyLoaded(key::load_from_environment().await) });
            return app;
        }
        app.jobs.spawn(async { Done::KeyLoaded(key::load().await) });
        app
    }

    /// Gives up the log that waited for its keys
    pub fn cancel_waiting(&mut self) {
        self.key_needed = None;
        self.waiting = None;
    }

    /// Opens the settings
    pub fn open_settings(&mut self) {
        self.settings.open = true;
    }

    /// What the settings window asked for
    pub fn settings_action(&mut self, action: Action) {
        match action {
            Action::Save(value) => {
                self.settings.key_checking = true;
                self.settings.key_problem = None;
                self.jobs.spawn(async move {
                    let checked = key::check(&value).await;
                    Done::KeyChecked(value, checked)
                });
            }
            Action::Remove => self
                .jobs
                .spawn(async { Done::KeyRemoved(key::remove().await) }),
            Action::ResetLayouts => {
                self.viewer.reset_layouts();
                self.save_now = true;
            }
            Action::CheckToken(token) => {
                self.settings.checking = true;
                self.settings.problem = None;
                self.jobs.spawn(async move {
                    let checked = crate::settings::check(&token).await;
                    Done::TokenChecked(token, checked)
                });
            }
            Action::RemoveToken => {
                self.settings.token_draft.clear();
                self.set_mapbox(None);
            }
        }
    }

    /// The Mapbox token kept, or none: the map is Mapbox's, or the viewer's own
    fn set_mapbox(&mut self, token: Option<String>) {
        self.settings.mapbox = token;
        let sources = self.settings.map_sources();
        self.viewer.set_map_imagery(sources.imagery);
        self.viewer.set_map_vector(sources.vector);
        self.save_now = true;
    }

    /// Gives the key to the session, then opens again the log that waited for it
    fn use_key(&mut self, key: Key) {
        self.key = KeyState::Set(key.stored);
        let api = DjiApi::new(key.value).with_endpoint(key::ENDPOINT);
        self.viewer.session.set_keychains(Arc::new(api));
        if let Some(source) = self.waiting.take() {
            self.open(source);
            self.activity = Some("Fetching the keys of the log".into());
        }
    }

    /// `VIEWER_OPEN` (a log), `VIEWER_AT` (seconds), `VIEWER_PLAY` (seconds of playback before
    /// the shot) and `VIEWER_SCREENSHOT` (a PNG, then quit):
    /// visual checks without a person
    #[cfg(not(target_arch = "wasm32"))]
    fn launch_options(&mut self) {
        use std::env::var_os;

        if let Some(path) = var_os("VIEWER_OPEN") {
            let path = std::path::PathBuf::from(path);
            self.activity = Some(format!("Reading {}", path.display()));
            let read = files::read(path);
            self.jobs.spawn(async move { Done::Read(read.await) });
        }
        self.open_at = var_os("VIEWER_AT").and_then(|t| t.to_str()?.parse().ok());
        // The open layout's map in 3D, or in 2D with 0
        if let Some(three_d) = var_os("VIEWER_3D") {
            let params = json!({ "three_d": three_d != "0" });
            let _ = self.viewer.execute(Call::new("map_view_set", params));
        }
        let window = screenshot_window();
        self.screenshot = var_os("VIEWER_SCREENSHOT").map(|path| Screenshot {
            path: path.into(),
            window,
            settled_since: None,
            play: var_os("VIEWER_PLAY").and_then(|s| s.to_str()?.parse().ok()),
            playing_since: None,
            taken: false,
        });
    }

    /// Runs a command: its result at once, or once its work ends (`Event::Finished`)
    pub fn dispatch(&mut self, call: Call) {
        let id = call.id.clone();
        if let Some(result) = self.viewer.execute(call) {
            self.finished(&id, result);
        }
    }

    /// Names the window after the open flight, else after the app
    fn name_window(&mut self, ctx: &egui::Context) {
        let title = match self.viewer.session.flight() {
            Some(flight) => {
                let name = dji_log_viewer::title(flight);
                match flight.summary.start {
                    Some(start) => format!("{name} — {}", start.format("%Y-%m-%d %H:%M")),
                    None => name,
                }
            }
            None => crate::TITLE.to_owned(),
        };
        if title != self.window_title {
            crate::window::set_title(ctx, &title);
            self.window_title = title;
        }
    }

    /// Exports the open flight, then asks where to save it
    pub fn export(&mut self, format: Export) {
        self.activity = Some(format!("Exporting {}", format.title()));
        self.dispatch(Call::new("flight_export", json!({ "format": format.id() })));
    }

    /// Asks the user for a log, then opens it
    pub fn pick(&mut self) {
        let pick = files::pick();
        self.jobs.spawn(async move { Done::Picked(pick.await) });
    }

    pub fn is_busy(&self) -> bool {
        self.jobs.is_busy() || self.viewer.is_busy()
    }

    fn open(&mut self, source: Source) {
        self.activity = Some(format!("Opening {}", source.name));
        self.opening = Some(source.clone());
        self.dispatch(Call::new("flight_open", json!({})).with_source(source));
    }

    fn ended(&mut self, ended: Ended<Done>) {
        match ended {
            Ok(Done::Picked(Some(source)) | Done::Read(Ok(source))) => self.open(source),
            Ok(Done::Picked(None)) => {}
            Ok(Done::Read(Err(error))) | Err(error) => {
                self.activity = None;
                self.viewer.toast(error, Tone::Error);
            }
            Ok(Done::KeyLoaded(loaded)) => match loaded {
                Ok(Some(key)) => self.use_key(key),
                Ok(None) => self.key = KeyState::Missing,
                Err(error) => self.key = KeyState::Failed(error),
            },
            Ok(Done::KeyChecked(value, checked)) => {
                self.settings.key_checking = false;
                let unchecked = match checked {
                    key::Check::Accepted => None,
                    key::Check::Refused => {
                        self.settings.key_problem = Some("Invalid App Key".to_owned());
                        return;
                    }
                    // Kept all the same: offline, the key can't be checked, but may be right
                    key::Check::Unknown(why) => Some(why),
                };
                self.jobs
                    .spawn(async move { Done::KeySaved(key::save(value).await, unchecked) });
            }
            Ok(Done::KeySaved(saved, unchecked)) => match saved {
                Ok(key) => {
                    match unchecked {
                        Some(why) => self.viewer.toast(
                            format!(
                                "The key is kept in {}, but couldn't be checked: {why}.",
                                key.stored
                            ),
                            Tone::Warning,
                        ),
                        None => self
                            .viewer
                            .toast(format!("The key is kept in {}.", key.stored), Tone::Neutral),
                    }
                    self.settings.draft.clear();
                    // Out of the way of the log that waited for the key, else left open
                    if self.waiting.is_some() {
                        self.settings.open = false;
                    }
                    self.use_key(key);
                }
                Err(error) => self.viewer.toast(error, Tone::Error),
            },
            Ok(Done::KeyRemoved(removed)) => match removed {
                Ok(()) => {
                    self.viewer.session.set_keychains(Arc::new(NoKeychains));
                    self.key = KeyState::Missing;
                }
                Err(error) => self.viewer.toast(error, Tone::Error),
            },
            Ok(Done::Exported(Ok(Some(name)))) => {
                self.viewer
                    .toast(format!("Exported to {name}."), Tone::Neutral);
            }
            Ok(Done::Exported(Ok(None))) => {}
            Ok(Done::Exported(Err(error))) => self.viewer.toast(error, Tone::Error),
            Ok(Done::TokenChecked(token, checked)) => {
                self.settings.checking = false;
                match checked {
                    Ok(()) => {
                        // The token as kept, cleaned of what came with it
                        self.settings.token_draft.clone_from(&token);
                        self.set_mapbox(Some(token));
                    }
                    Err(problem) => self.settings.problem = Some(problem),
                }
            }
        }
    }

    fn finished(&mut self, id: &str, result: Result<serde_json::Value, CommandError>) {
        match (id, &result) {
            ("flight_open", Ok(opened)) => {
                self.activity = None;
                self.opening = None;
                self.flight_name = opened["name"].as_str().map(str::to_owned);
                if let Some(t) = self.open_at.take() {
                    self.dispatch(Call::new("playback_seek", json!({ "t": t })));
                }
            }
            // A log waiting for its keys: a dialog says why, and leads to the key
            ("flight_open", Err(error)) if error.code == ErrorCode::Pending => {
                self.activity = None;
                // Kept: it opens again once a key is set, or a better one
                self.waiting = self.opening.take();
                // Its own words when DJI was asked, the dialog's when there was no key to ask
                self.key_needed = Some(match self.key {
                    KeyState::Set(_) => Some(error.message.clone()),
                    _ => None,
                });
                return;
            }
            ("flight_export", Ok(export)) => {
                self.activity = None;
                let format = Export::ALL
                    .into_iter()
                    .find(|format| export["format"] == format.id());
                if let (Some(format), Some(content)) = (format, export["content"].as_str()) {
                    let log = self.flight_name.as_deref().unwrap_or_default();
                    let save = files::save(
                        format.file_name(log),
                        format.title(),
                        format.id(),
                        content.as_bytes().to_vec(),
                    );
                    self.jobs.spawn(async move { Done::Exported(save.await) });
                }
            }
            _ => {}
        }
        if let Err(error) = result {
            self.activity = None;
            self.viewer.toast(error.for_people(), Tone::Error);
        }
    }

    /// Files dropped on the window: one flight at a time
    fn dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        let mut dropped = dropped.into_iter();
        if let Some(file) = dropped.next() {
            let read = files::dropped(file);
            self.activity = Some("Reading the file".into());
            self.jobs.spawn(async move { Done::Read(read.await) });
        }
        if dropped.next().is_some() {
            self.viewer.toast(
                "One flight at a time: the first file is opened.".into(),
                Tone::Neutral,
            );
        }
    }

    /// The shortcuts, and on macOS the menu bar, which has them
    fn shortcuts(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "macos")]
        if let Some(mut menu) = self.menu.take() {
            for command in menu.commands() {
                self.menu_command(ctx, command);
            }
            menu.show(self.menu_state());
            self.menu = Some(menu);
            return;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&OPEN)) {
            self.pick();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&SETTINGS)) {
            self.open_settings();
        }
    }

    /// What the menu bar shows: the flight's layouts, its map and its playback
    #[cfg(target_os = "macos")]
    fn menu_state(&mut self) -> crate::menu::MenuState {
        let flight = self.viewer.session.flight().is_some();
        let layouts = self
            .viewer
            .execute(Call::new("layout_list", json!({})))
            .and_then(Result::ok)
            .unwrap_or_default();
        let names = layouts["layouts"]
            .as_array()
            .map(|layouts| {
                layouts
                    .iter()
                    .map(|layout| layout["name"].as_str().unwrap_or_default().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        let state = self.viewer.state();
        let map = self.viewer.map_overlays();
        crate::menu::MenuState {
            flight,
            exporting: flight && self.viewer.has(dji_log_viewer::Feature::Export),
            layouts: names,
            active: layouts["active"].as_u64().unwrap_or_default() as usize,
            three_d: map.three_d,
            camera: state.map_camera,
            overlays: [
                map.status,
                map.values,
                map.attitude,
                map.battery,
                map.obstacles,
                map.gimbal,
                map.traffic,
                map.sticks,
            ],
            units: state.units,
            playing: self.viewer.session.is_playing(),
            speed: self.viewer.session.speed(),
        }
    }

    /// Does what an item of the menu bar asks for
    #[cfg(target_os = "macos")]
    fn menu_command(&mut self, ctx: &egui::Context, command: crate::menu::Command) {
        use crate::menu::{Command, OVERLAYS};
        /// Seconds the menu skips, as the arrows do
        const SKIP: f64 = 10.0;
        let direction =
            |sign: i8| json!({ "direction": if sign < 0 { "previous" } else { "next" } });
        let session = &self.viewer.session;
        let call = match command {
            Command::About => {
                self.about = true;
                return;
            }
            Command::Settings => return self.open_settings(),
            Command::Open => return self.pick(),
            Command::Export(format) => return self.export(format),
            Command::Quit => return ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Command::Units(units) => return self.viewer.set_units(units),
            Command::Layout(index) => Call::new("layout_open", json!({ "index": index })),
            Command::ThreeD => {
                let three_d = !self.viewer.map_overlays().three_d;
                Call::new("map_view_set", json!({ "three_d": three_d }))
            }
            Command::Camera(camera) => {
                Call::new("map_view_set", json!({ "camera": camera.name() }))
            }
            Command::Overlay(index) => {
                let state = self.menu_state();
                let (name, _) = OVERLAYS[index];
                Call::new("map_view_set", json!({ name: !state.overlays[index] }))
            }
            Command::PlayPause if session.is_playing() => Call::new("playback_pause", json!({})),
            Command::PlayPause => Call::new("playback_play", json!({})),
            Command::Skip(sign) => {
                let t = session.playhead() + f64::from(sign) * SKIP;
                Call::new("playback_seek", json!({ "t": t }))
            }
            Command::Event(sign) => Call::new("playback_step_event", direction(sign)),
            Command::FlightMode(sign) => Call::new("playback_step_flight_mode", direction(sign)),
            Command::Speed(index) => {
                let (speed, _) = dji_log_viewer::SPEEDS[index];
                Call::new("playback_set_speed", json!({ "speed": speed }))
            }
            Command::Start => Call::new("playback_seek", json!({ "t": session.start() })),
            Command::End => Call::new("playback_seek", json!({ "t": session.end() })),
        };
        if let Some(Err(error)) = self.viewer.execute(call) {
            self.viewer.toast(error.for_people(), Tone::Error);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn take_screenshot(&mut self, ctx: &egui::Context) {
        let Some(screenshot) = &mut self.screenshot else {
            return;
        };
        if screenshot.taken {
            return;
        }
        // Waits until the jobs end and the map's tiles are drawn, then for the layout and the
        // animations to settle
        let now = ctx.input(|i| i.time);
        if let Some(size) = screenshot.window {
            let have = ctx.content_rect().size();
            if (have - size).length() > 1.0 {
                // Asked again for a while, not against a window manager that keeps its own
                if now < RESIZE_FOR {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
                    screenshot.settled_since = None;
                    ctx.request_repaint();
                    return;
                }
                eprintln!(
                    "The window is {}x{}, not {}x{}: the screenshot is taken at its size",
                    have.x, have.y, size.x, size.y
                );
                screenshot.window = None;
            }
        }
        if self.jobs.is_busy() || self.viewer.is_busy() {
            screenshot.settled_since = None;
            return;
        }
        let since = *screenshot.settled_since.get_or_insert(now);
        if now - since < 0.6 {
            ctx.request_repaint();
            return;
        }
        if let Some(seconds) = screenshot.play {
            match screenshot.playing_since {
                None => {
                    screenshot.playing_since = Some(now);
                    self.dispatch(Call::new("playback_play", json!({})));
                    return;
                }
                Some(started) if now - started < seconds => return,
                Some(_) => self.dispatch(Call::new("playback_pause", json!({}))),
            }
        }
        let Some(screenshot) = &mut self.screenshot else {
            return;
        };
        screenshot.taken = true;
        let path = screenshot.path.clone();
        let ctx_ = ctx.clone();
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
            egui::ScreenshotCallback::new(move |image| {
                if let Err(error) = files::write_png(&path, &image) {
                    eprintln!("{error}");
                }
                ctx_.send_viewport_cmd(egui::ViewportCommand::Close);
            }),
        ));
    }
}

/// `VIEWER_WINDOW=900x640`: the window's size in points, for a screenshot at one of the map's
/// breakpoints
#[cfg(not(target_arch = "wasm32"))]
pub fn screenshot_window() -> Option<egui::Vec2> {
    let size = std::env::var("VIEWER_WINDOW").ok()?;
    let (width, height) = size.split_once('x')?;
    Some(egui::vec2(width.parse().ok()?, height.parse().ok()?))
}

/// Seconds from the start that a screenshot's window is asked for its size
#[cfg(not(target_arch = "wasm32"))]
const RESIZE_FOR: f64 = 2.0;

#[cfg(not(target_arch = "wasm32"))]
struct Screenshot {
    path: std::path::PathBuf,
    /// The window's size asked for, asked again until it has it, for `RESIZE_FOR` seconds at
    /// most: a window manager may set its own once the window shows
    window: Option<egui::Vec2>,
    /// When the jobs ended: animations (a modal fading in) take a moment after
    settled_since: Option<f64>,
    /// `VIEWER_PLAY`: seconds of playback once settled, before the shot, and when it started;
    /// the same frames at each run, to measure what they cost
    play: Option<f64>,
    playing_since: Option<f64>,
    taken: bool,
}

impl eframe::App for ViewerApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.viewer.begin_frame(ctx);
        for ended in self.jobs.poll() {
            self.ended(ended);
        }
        self.dropped_files(ctx);
        self.shortcuts(ctx);
        self.viewer.logic(ctx);
        for event in self.viewer.events() {
            // `VIEWER_EVENTS=1`: what a host would be told, on the standard error
            #[cfg(not(target_arch = "wasm32"))]
            if std::env::var_os("VIEWER_EVENTS").is_some() {
                eprintln!("{event:?}");
            }
            // More kinds of events come with the host API: the app reads those it needs
            #[expect(clippy::single_match, reason = "the events will have more kinds")]
            match event {
                Event::Finished { id, result } => self.finished(&id, result),
                _ => {}
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.take_screenshot(ctx);
    }

    #[profiling::function]
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Why this frame was drawn: what asked for it in the last one
        #[cfg(feature = "profile")]
        {
            let causes = ui.ctx().repaint_causes();
            let causes: Vec<String> = causes.iter().map(ToString::to_string).collect();
            profiling::scope!("repaint causes", &causes.join(" | "));
        }
        #[cfg(target_os = "macos")]
        crate::window::place_buttons(_frame, ui.ctx(), shell::BAR_CENTER);
        self.name_window(ui.ctx());
        shell::ui(self, ui);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.save_now = false;
        #[cfg(not(target_arch = "wasm32"))]
        if self.screenshot.is_some() {
            return;
        }
        eframe::set_value(storage, STATE_KEY, &self.viewer.state());
        eframe::set_value(storage, MAPBOX_KEY, &self.settings.mapbox);
    }

    /// At once when a setting was chosen, else as eframe does
    fn auto_save_interval(&self) -> std::time::Duration {
        if self.save_now {
            std::time::Duration::ZERO
        } else {
            std::time::Duration::from_secs(30)
        }
    }

    /// Only what the app saves itself: egui's memory holds the zoom of charts of past flights
    fn persist_egui_memory(&self) -> bool {
        false
    }
}
