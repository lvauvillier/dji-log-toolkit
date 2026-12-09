//! The app's menu in the system's menu bar, on macOS: the app's own menu (about, settings, hide,
//! quit), File (open, export), View (the layouts, the map, the units), Playback and the system's
//! Window menu. Its items send what they ask for to the app, which reads it each frame and gives
//! the menu back what it shows: which items are checked, which can be chosen.

use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use dji_log_viewer::panels::map::MapCamera;
use dji_log_viewer::units::Units;
use dji_log_viewer::SPEEDS;
use flight_export::Format as Export;
use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{CheckMenuItem, ContextMenu, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

/// What may show over the map: its name in the viewer's commands, its title in the menu
pub const OVERLAYS: [(&str, &str); 8] = [
    ("status", "Status Bar"),
    ("values", "Values"),
    ("attitude", "Attitude"),
    ("battery", "Battery"),
    ("obstacles", "Obstacles"),
    ("gimbal", "Gimbal"),
    ("traffic", "Air Traffic"),
    ("sticks", "Sticks"),
];

/// The layouts that ⌘1 to ⌘9 open
const LAYOUT_KEYS: [Code; 9] = [
    Code::Digit1,
    Code::Digit2,
    Code::Digit3,
    Code::Digit4,
    Code::Digit5,
    Code::Digit6,
    Code::Digit7,
    Code::Digit8,
    Code::Digit9,
];

/// Where View is in the menu bar, after the app's menu and File
const VIEW_INDEX: isize = 2;

/// What an item of the menu asks for
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    About,
    Settings,
    Open,
    Export(Export),
    Quit,
    /// Opens the layout at this index
    Layout(usize),
    /// To 3D, or back to 2D
    ThreeD,
    Camera(MapCamera),
    /// Shows or hides what [`OVERLAYS`] has at this index
    Overlay(usize),
    Units(Units),
    PlayPause,
    /// A few seconds back, -1, or ahead, 1
    Skip(i8),
    /// To the previous event, -1, or the next, 1
    Event(i8),
    /// To the previous change of flight mode, -1, or the next, 1
    FlightMode(i8),
    /// The speed at this index of [`SPEEDS`]
    Speed(usize),
    Start,
    End,
}

impl Command {
    fn id(self) -> String {
        match self {
            Command::About => "about".into(),
            Command::Settings => "settings".into(),
            Command::Open => "open".into(),
            Command::Export(format) => format!("export:{}", format.title()),
            Command::Quit => "quit".into(),
            Command::Layout(index) => format!("layout:{index}"),
            Command::ThreeD => "three_d".into(),
            Command::Camera(camera) => format!("camera:{}", camera.name()),
            Command::Overlay(index) => format!("overlay:{index}"),
            Command::Units(units) => format!("units:{units:?}"),
            Command::PlayPause => "play_pause".into(),
            Command::Skip(sign) => format!("skip:{sign}"),
            Command::Event(sign) => format!("event:{sign}"),
            Command::FlightMode(sign) => format!("flight_mode:{sign}"),
            Command::Speed(index) => format!("speed:{index}"),
            Command::Start => "start".into(),
            Command::End => "end".into(),
        }
    }

    fn from_id(id: &str) -> Option<Command> {
        if let Some((kind, value)) = id.split_once(':') {
            let index = value.parse::<usize>().ok();
            let sign = value.parse::<i8>().ok();
            return match kind {
                "export" => Export::ALL
                    .into_iter()
                    .find(|format| format.title() == value)
                    .map(Command::Export),
                "layout" => index.map(Command::Layout),
                "camera" => MapCamera::from_name(value).map(Command::Camera),
                "overlay" => index.map(Command::Overlay),
                "units" => Units::ALL
                    .into_iter()
                    .find(|units| format!("{units:?}") == value)
                    .map(Command::Units),
                "skip" => sign.map(Command::Skip),
                "event" => sign.map(Command::Event),
                "flight_mode" => sign.map(Command::FlightMode),
                "speed" => index.map(Command::Speed),
                _ => None,
            };
        }
        [
            Command::About,
            Command::Settings,
            Command::Open,
            Command::Quit,
            Command::ThreeD,
            Command::PlayPause,
            Command::Start,
            Command::End,
        ]
        .into_iter()
        .find(|command| command.id() == id)
    }
}

/// What the menu shows: the app gives it each frame
#[derive(Debug, Clone, PartialEq)]
pub struct MenuState {
    /// A flight is open: its layouts, its map and its playback can be chosen
    pub flight: bool,
    /// The flight can be exported
    pub exporting: bool,
    pub layouts: Vec<String>,
    pub active: usize,
    pub three_d: bool,
    pub camera: MapCamera,
    /// As [`OVERLAYS`]
    pub overlays: [bool; 8],
    pub units: Units,
    pub playing: bool,
    pub speed: f64,
}

pub struct NativeMenu {
    /// Kept alive: the menu bar shows it while it is
    menu: Menu,
    /// Only while a flight is open
    export: Submenu,
    view: Submenu,
    /// The layouts' items, first in View, and the line after them
    layouts: Vec<CheckMenuItem>,
    layouts_line: Option<PredefinedMenuItem>,
    three_d: CheckMenuItem,
    camera: Submenu,
    cameras: Vec<CheckMenuItem>,
    show: Submenu,
    overlays: Vec<CheckMenuItem>,
    units: Vec<CheckMenuItem>,
    playback: Submenu,
    play: MenuItem,
    speeds: Vec<CheckMenuItem>,
    /// What the menu shows, none when it must be set again
    shown: Option<MenuState>,
    commands: Receiver<Command>,
}

fn item(command: Command, text: &str, key: Option<Code>) -> MenuItem {
    let accelerator = key.map(|key| Accelerator::new(Modifiers::META, key));
    MenuItem::with_id(command.id(), text, true, accelerator)
}

fn check(command: Command, text: &str, key: Option<Code>) -> CheckMenuItem {
    let accelerator = key.map(|key| Accelerator::new(Modifiers::META, key));
    CheckMenuItem::with_id(command.id(), text, true, false, accelerator)
}

/// A submenu of `items`
fn submenu<T: muda::IsMenuItem>(text: &str, items: &[T]) -> Option<Submenu> {
    let submenu = Submenu::new(text, true);
    for item in items {
        submenu.append(item).ok()?;
    }
    Some(submenu)
}

impl NativeMenu {
    /// Puts the menu in the menu bar; a click repaints the app, which reads it in its next frame
    pub fn install(ctx: &egui::Context) -> Option<NativeMenu> {
        let separator = PredefinedMenuItem::separator;
        let name = crate::TITLE;
        let app = Submenu::with_items(
            name,
            true,
            &[
                &item(Command::About, &format!("About {name}"), None),
                &separator(),
                &item(Command::Settings, "Settings…", Some(Code::Comma)),
                &separator(),
                &PredefinedMenuItem::services(None),
                &separator(),
                &PredefinedMenuItem::hide(None),
                &PredefinedMenuItem::hide_others(None),
                &PredefinedMenuItem::show_all(None),
                &separator(),
                &item(Command::Quit, &format!("Quit {name}"), Some(Code::KeyQ)),
            ],
        )
        .ok()?;
        let exports: Vec<MenuItem> = Export::ALL
            .into_iter()
            .map(|format| item(Command::Export(format), format.title(), None))
            .collect();
        let export = submenu("Export", &exports)?;
        export.set_enabled(false);
        let file = Submenu::with_items(
            "File",
            true,
            &[
                &item(Command::Open, "Open…", Some(Code::KeyO)),
                &export,
                &separator(),
                &PredefinedMenuItem::close_window(None),
            ],
        )
        .ok()?;

        // View: the layouts come first once there is a flight
        let three_d = check(Command::ThreeD, "3D Map", Some(Code::KeyD));
        let cameras: Vec<CheckMenuItem> = MapCamera::ALL
            .into_iter()
            .map(|camera| check(Command::Camera(camera), camera.label(), None))
            .collect();
        let camera = submenu("Camera", &cameras)?;
        let overlays: Vec<CheckMenuItem> = OVERLAYS
            .iter()
            .enumerate()
            .map(|(index, (_, title))| check(Command::Overlay(index), title, None))
            .collect();
        let show = submenu("Show on the Map", &overlays)?;
        let units: Vec<CheckMenuItem> = Units::ALL
            .into_iter()
            .map(|units| check(Command::Units(units), units.label(), None))
            .collect();
        let view = Submenu::with_items(
            "View",
            true,
            &[
                &three_d,
                &camera,
                &show,
                &separator(),
                &submenu("Units", &units)?,
            ],
        )
        .ok()?;

        // Playback: the timeline's keys do the same, as they are not the menu's
        let play = item(Command::PlayPause, "Play", None);
        let speeds: Vec<CheckMenuItem> = SPEEDS
            .iter()
            .enumerate()
            .map(|(index, (_, label))| check(Command::Speed(index), label, None))
            .collect();
        let playback = Submenu::with_items(
            "Playback",
            false,
            &[
                &play,
                &separator(),
                &item(Command::Skip(-1), "Back 10 Seconds", None),
                &item(Command::Skip(1), "Forward 10 Seconds", None),
                &separator(),
                &item(Command::Event(-1), "Previous Event", None),
                &item(Command::Event(1), "Next Event", None),
                &item(Command::FlightMode(-1), "Previous Flight Mode", None),
                &item(Command::FlightMode(1), "Next Flight Mode", None),
                &separator(),
                &item(Command::Start, "Go to Start", None),
                &item(Command::End, "Go to End", None),
                &separator(),
                &submenu("Speed", &speeds)?,
            ],
        )
        .ok()?;

        let window = Submenu::with_items(
            "Window",
            true,
            &[
                &PredefinedMenuItem::minimize(None),
                &PredefinedMenuItem::maximize(None),
                &PredefinedMenuItem::fullscreen(None),
                &separator(),
                &PredefinedMenuItem::bring_all_to_front(None),
            ],
        )
        .ok()?;
        let menu = Menu::with_items(&[&app, &file, &view, &playback, &window]).ok()?;
        menu.init_for_nsapp();
        window.set_as_windows_menu_for_nsapp();

        let (sender, commands) = channel();
        let ctx = ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if let Some(command) = Command::from_id(event.id.as_ref()) {
                let _ = sender.send(command);
                ctx.request_repaint();
            }
        })));
        Some(NativeMenu {
            menu,
            export,
            view,
            layouts: Vec::new(),
            layouts_line: None,
            three_d,
            camera,
            cameras,
            show,
            overlays,
            units,
            playback,
            play,
            speeds,
            shown: None,
            commands,
        })
    }

    /// What the menu asked for since the last frame
    pub fn commands(&mut self) -> Vec<Command> {
        let commands: Vec<Command> = self.commands.try_iter().collect();
        // A click checks or unchecks its item: the menu shows the app's state again
        if !commands.is_empty() {
            self.shown = None;
        }
        commands
    }

    /// Shows `state`, from the app, when it changed
    pub fn show(&mut self, state: MenuState) {
        if self.shown.as_ref() == Some(&state) {
            return;
        }
        let layouts_changed = self
            .shown
            .as_ref()
            .is_none_or(|shown| shown.layouts != state.layouts || shown.flight != state.flight);
        if layouts_changed {
            self.set_layouts(&state);
        }
        for (index, item) in self.layouts.iter().enumerate() {
            item.set_checked(index == state.active);
        }
        self.export.set_enabled(state.exporting);
        self.three_d.set_enabled(state.flight);
        self.three_d.set_checked(state.three_d);
        self.camera.set_enabled(state.flight);
        for (item, camera) in self.cameras.iter().zip(MapCamera::ALL) {
            item.set_checked(camera == state.camera);
        }
        self.show.set_enabled(state.flight);
        for (item, on) in self.overlays.iter().zip(state.overlays) {
            item.set_checked(on);
        }
        for (item, units) in self.units.iter().zip(Units::ALL) {
            item.set_checked(units == state.units);
        }
        self.playback.set_enabled(state.flight);
        self.play
            .set_text(if state.playing { "Pause" } else { "Play" });
        for (item, (speed, _)) in self.speeds.iter().zip(SPEEDS) {
            item.set_checked((speed - state.speed).abs() < 1e-9);
        }
        self.shown = Some(state);
    }

    /// The layouts' items, first in View, ⌘1 to ⌘9 on the first nine: none without a flight
    fn set_layouts(&mut self, state: &MenuState) {
        for item in self.layouts.drain(..) {
            let _ = self.view.remove(&item);
        }
        if let Some(line) = self.layouts_line.take() {
            let _ = self.view.remove(&line);
        }
        if !state.flight || state.layouts.is_empty() {
            return;
        }
        for (index, name) in state.layouts.iter().enumerate() {
            let key = LAYOUT_KEYS.get(index).copied();
            let item = check(Command::Layout(index), name, key);
            let _ = self.view.insert(&item, index);
            self.layouts.push(item);
        }
        let line = PredefinedMenuItem::separator();
        let _ = self.view.insert(&line, self.layouts.len());
        self.layouts_line = Some(line);
        keep_digits(&self.menu, self.layouts.len());
    }
}

/// ⌘1 to ⌘9 on the first `count` items of View, whatever the keyboard: macOS otherwise moves a
/// shortcut to where its key is on a US keyboard, ⌘& on a French one. Those of the menu bar: muda
/// gives each parent of a submenu its own copy.
fn keep_digits(menu: &Menu, count: usize) {
    // SAFETY: the NSMenu of the menu bar, which muda keeps alive while `menu` is
    let bar = unsafe { &*menu.ns_menu().cast::<objc2_app_kit::NSMenu>() };
    let Some(view) = bar.itemAtIndex(VIEW_INDEX).and_then(|item| item.submenu()) else {
        return;
    };
    for index in 0..count {
        if let Some(item) = view.itemAtIndex(index as isize) {
            item.setAllowsAutomaticKeyEquivalentLocalization(false);
        }
    }
}
