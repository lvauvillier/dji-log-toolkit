//! What the map shows over its scene, as web maps do: a stack of controls down its right side,
//! the layers' panel one of them opens, with the track's colors and their range, and the
//! credits; and the flight at the playhead: a status bar at the top, the attitude, the values and
//! the sticks over the telemetry at the bottom, the compass in its corner. On a small map the controls that matter least leave
//! the stack for the panel, and the overlays that don't fit leave the map.

use egui::{
    vec2, Align, CornerRadius, CursorIcon, Layout, Margin, Pos2, Rect, Sense, Shape, Stroke, Ui,
    UiBuilder, Vec2,
};
use flight_session::Session;

use super::{hud, ramp, Basemap, ColorBy, MapCamera, MapView, Shown, Switches, TileServer};
use crate::theme;
use crate::ui::icons::{self, Icon};
use crate::ui::widgets;
use crate::units::Units;

/// The side of a control of the stack and the gap between two
const SIDE: f32 = 30.0;
const GAP: f32 = 6.0;
/// Room left at the bottom of the map for the legend and the credits
const BOTTOM: f32 = 44.0;

/// The sizes of the overlays by the map's size, in points: each part bounded, none scaled to
/// fill the map, so that the scene keeps the room. The smaller of the tiers of the map's width
/// and of its height: a low map takes less room at the bottom.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tier {
    /// Between the overlays and the map's edges
    margin: f32,
    /// The attitude's disc
    compass: f32,
    /// A stick, and the room between the two
    stick: f32,
    stick_gap: f32,
    /// The telemetry's least width; wider as its columns need, as far as the map's width allows:
    /// the map's height sets its text, never how many columns it shows
    telemetry: f32,
    text: hud::TelemetryText,
    /// The bars at the top
    bars: hud::BarStyle,
}

impl Tier {
    const ALL: [Tier; 4] = [
        Tier {
            margin: 24.0,
            compass: 168.0,
            stick: 104.0,
            stick_gap: 24.0,
            telemetry: 480.0,
            text: hud::TelemetryText {
                value: 18.0,
                label: 11.0,
                pad: 12.0,
            },
            bars: hud::BarStyle {
                text: 14.0,
                label: 11.0,
                height: 34.0,
                pad: 10.0,
                charge: 420.0,
            },
        },
        Tier {
            margin: 16.0,
            compass: 144.0,
            stick: 96.0,
            stick_gap: 16.0,
            telemetry: 440.0,
            text: hud::TelemetryText {
                value: 16.0,
                label: 11.0,
                pad: 10.0,
            },
            bars: hud::BarStyle {
                text: 13.0,
                label: 10.0,
                height: 30.0,
                pad: 9.0,
                charge: 340.0,
            },
        },
        Tier {
            margin: 12.0,
            compass: 112.0,
            stick: 80.0,
            stick_gap: 12.0,
            telemetry: 0.0,
            text: hud::TelemetryText {
                value: 14.0,
                label: 10.0,
                pad: 8.0,
            },
            bars: hud::BarStyle {
                text: 12.0,
                label: 10.0,
                height: 28.0,
                pad: 8.0,
                charge: 280.0,
            },
        },
        Tier {
            margin: 8.0,
            compass: 72.0,
            stick: 56.0,
            stick_gap: 10.0,
            telemetry: 0.0,
            text: hud::TelemetryText {
                value: 13.0,
                label: 9.0,
                pad: 6.0,
            },
            bars: hud::BarStyle {
                text: 11.0,
                label: 9.0,
                height: 26.0,
                pad: 7.0,
                charge: 200.0,
            },
        },
    ];

    fn of(map: Rect) -> Tier {
        let by = |size: f32, steps: [f32; 3]| steps.iter().take_while(|&&s| size < s).count();
        let wide = by(map.width(), [1440.0, 1024.0, 768.0]);
        let high = by(map.height(), [900.0, 700.0, 520.0]);
        Tier::ALL[wide.max(high)]
    }

    /// Between the sticks and the telemetry under them
    fn group_gap(self) -> f32 {
        (self.stick_gap / 2.0).max(8.0)
    }
}

/// The margin of the overlays from the edges of `map`
fn margin(map: Rect) -> f32 {
    Tier::of(map).margin
}

/// A control of the stack, from the top
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
    /// Nearer and further, two buttons
    Zoom,
    Fit,
    /// How the camera moves with the aircraft
    Camera,
    /// What the map shows, in a panel
    Layers,
    /// To 2D or to 3D
    Dimension,
    Compass,
}

impl Control {
    fn height(self) -> f32 {
        if self == Control::Zoom {
            2.0 * SIDE
        } else {
            SIDE
        }
    }
}

/// The controls that fit in `height` points, from the top: the zoom first left out, then the
/// camera, the dimension and the compass, those two into the layers' panel. Fit and the layers
/// stay.
fn stack(height: f32) -> Vec<Control> {
    use Control::*;
    let mut shown = vec![Zoom, Fit, Camera, Layers, Dimension, Compass];
    let need = |shown: &[Control]| {
        shown.iter().map(|c| c.height()).sum::<f32>() + GAP * (shown.len() - 1) as f32
    };
    for leaving in [Zoom, Camera, Dimension, Compass] {
        if need(&shown) <= height {
            break;
        }
        shown.retain(|&c| c != leaving);
    }
    shown
}

/// The overlays of the map: the status bar, the attitude, the values, the sticks, the credits
/// and the controls
#[profiling::function]
pub(super) fn chrome(
    ui: &mut Ui,
    view: &mut MapView,
    session: &Session,
    ground: Option<&flight_model::FlightLog>,
    units: Units,
    switches: Switches,
    rect: Rect,
) {
    let Some(flight) = session.flight() else {
        return;
    };
    let t = session.playhead();
    let tier = Tier::of(rect);
    let m = tier.margin;
    // Left of the controls, and of the credits' button at the bottom
    let room = rect.width() - 3.0 * m - SIDE;
    // The status bar in the corner and the charge centered beside it; on two lines centered
    // between the map's edge and the controls when they don't hold side by side
    let right = rect.right() - 2.0 * m - SIDE;
    let left = rect.left() + m;
    let top = rect.top() + m;
    let status_width = view
        .status
        .then(|| hud::status_width(ui, flight, t, tier.bars, room))
        .flatten();
    let battery_width = view
        .battery
        .then(|| hud::battery_width(ui, flight, t, tier.bars))
        .flatten();
    let stacked = match (status_width, battery_width) {
        (Some(status), Some(battery)) => left + status + GAP + battery > right,
        _ => false,
    };
    let middle = (left + right) / 2.0;
    let status = status_width.and_then(|width| {
        let x = if stacked { middle - width / 2.0 } else { left };
        hud::status(ui, flight, t, tier.bars, Pos2::new(x, top), room)
    });
    let battery = battery_width.and_then(|_| match status {
        Some(status) if stacked => {
            let top = status.bottom() + GAP;
            hud::battery(ui, flight, t, tier.bars, middle, top, left..=right)
        }
        _ => {
            let from = status.map_or(left, |s| s.right() + GAP);
            hud::battery(ui, flight, t, tier.bars, rect.center().x, top, from..=right)
        }
    });
    let channels = crate::ground::Channels { flight, ground };
    let row = bottom_zone(ui, view, channels, t, units, rect);
    // The obstacle ahead, under the bars at the top, as the aircraft's camera sees it; the one
    // behind turned over above the row at the bottom, as in a mirror under the view
    if view.obstacles && view.camera() == MapCamera::Fpv && view.three_d() {
        let bars = [status, battery]
            .into_iter()
            .flatten()
            .map(|bar| bar.bottom());
        let top = bars.fold(rect.top() + m, f32::max) + 8.0 * GAP;
        // A quarter of the map or so, clear of the controls
        let room = rect.width() - 2.0 * (2.0 * m + SIDE);
        let width = (rect.width() * 0.32).clamp(280.0, 720.0).min(room);
        let center = rect.center().x;
        hud::obstacle(ui, flight, t, units, false, center, top, width);
        // Above what the row drew under it
        let span = egui::Rangef::new(center - width / 2.0, center + width / 2.0);
        let under = row
            .iter()
            .filter(|drawn| drawn.x_range().intersects(span))
            .map(|drawn| drawn.top())
            .fold(rect.bottom() - m, f32::min);
        let bottom = under - 4.0 * GAP;
        hud::obstacle(ui, flight, t, units, true, center, bottom, width);
    }
    if view.gimbal {
        gimbal(ui, flight, t, rect);
    }
    let credits: Vec<TileServer> = view.scene.servers().into_iter().cloned().collect();
    attribution(ui, rect, &credits, &mut view.credits_open);
    controls(ui, view, rect, switches);
}

/// The bottom of the map in two zones: the attitude's compass anchored in the bottom-left
/// corner, and a group of the sticks over the telemetry, centered on the map, moved right of the
/// compass when they would cover it, kept left of the credits' button; each part bounded, the
/// room around them the scene's. When they don't hold side by side, the telemetry across the
/// bottom with the compass and the sticks over it. The compass leaves first
/// when the map is too low, the sticks when the group has no room for them, the telemetry's
/// columns from the last. Gives where it drew them.
#[profiling::function]
fn bottom_zone(
    ui: &mut Ui,
    view: &MapView,
    channels: crate::ground::Channels,
    t: f64,
    units: Units,
    map: Rect,
) -> Vec<Rect> {
    let flight = channels.flight;
    use crate::panels::{attitude, sticks};
    let tier = Tier::of(map);
    let m = tier.margin;
    let bottom = map.bottom() - m;
    // Left of the credits' button
    let right = map.right() - m - credits_side() - GAP;
    let left = map.left() + m;
    let mut drawn = Vec::new();

    let compass = (view.attitude
        && map.height() >= 2.0 * tier.compass + 80.0
        && attitude::has_attitude(flight, t))
    .then_some(tier.compass);
    let sticks = sticks::overlay_size(flight, tier.stick, tier.stick_gap).filter(|_| view.sticks);
    let telemetry = view
        .values
        .then(|| hud::telemetry_size(ui, channels, t, units, tier.text));

    // The group beside the compass, centered on the map and as compact as its parts; when
    // they don't hold side by side, the telemetry across the bottom with the compass over it
    let from = compass.map_or(left, |size| left + size + 2.0 * GAP);
    let width = telemetry.map_or(0.0, |size| size.x.max(tier.telemetry));
    let group = width.max(sticks.map_or(0.0, |size| size.x));
    let beside = group <= right - from;
    let (span, compass_bottom) = if beside {
        let center = map
            .center()
            .x
            .clamp(from + group / 2.0, right - group / 2.0);
        (center - width / 2.0..=center + width / 2.0, bottom)
    } else {
        (left..=right, bottom)
    };
    let telemetry_rect = telemetry.and_then(|size| {
        let rect = Rect::from_x_y_ranges(span, bottom - size.y..=bottom);
        hud::telemetry(ui, channels, t, units, tier.text, rect)
    });
    let compass_bottom = match telemetry_rect {
        Some(rect) if !beside => rect.top() - tier.group_gap(),
        _ => compass_bottom,
    };
    if let Some(rect) = telemetry_rect {
        drawn.push(rect);
    }

    let compass_rect = compass.map(|size| {
        let rect = Rect::from_min_size(Pos2::new(left, compass_bottom - size), Vec2::splat(size));
        attitude::overlay(ui, rect, flight, t, view.obstacles);
        drawn.push(rect);
        rect
    });

    if let Some(size) = sticks {
        // Over the telemetry, centered on it, or on the map without it
        let center = telemetry_rect.map_or(map.center().x, |rect| rect.center().x);
        let base = telemetry_rect.map_or(bottom, |rect| rect.top() - tier.group_gap());
        let mut rect = Rect::from_min_size(Pos2::new(center - size.x / 2.0, base - size.y), size);
        // Moved right of the compass beside them, kept left of the credits
        if let Some(compass) = compass_rect.filter(|c| c.intersects(rect.expand(GAP))) {
            rect = rect.translate(vec2(compass.right() + 2.0 * GAP - rect.left(), 0.0));
        }
        if rect.left() >= left && rect.right() <= right {
            sticks::overlay(ui, rect, flight, t, tier.stick, tier.stick_gap);
            drawn.push(rect);
        }
    }
    drawn
}

/// The gimbal's pitch down the right side, in the middle of the map's height: in the column of
/// the controls when they leave it room, left of them otherwise
#[profiling::function]
fn gimbal(ui: &Ui, flight: &flight_model::FlightLog, t: f64, map: Rect) {
    let m = margin(map);
    let height = (map.height() * 0.4).clamp(90.0, 170.0);
    let top = map.center().y - height / 2.0;
    let controls = stack(map.height() - 2.0 * m - BOTTOM);
    let stack_bottom = map.top() + m + controls.iter().map(|c| c.height() + GAP).sum::<f32>();
    let column = map.right() - m - SIDE / 2.0;
    let x = if top >= stack_bottom + GAP {
        column
    } else {
        column - SIDE / 2.0 - GAP - 12.0
    };
    hud::gimbal(ui, flight, t, x, top..=top + height);
}

/// The stack of controls down the map's right side
#[profiling::function]
fn controls(ui: &mut Ui, view: &mut MapView, map: Rect, switches: Switches) {
    let m = margin(map);
    let shown = stack(map.height() - 2.0 * m - BOTTOM);
    let left = map.right() - m - SIDE;
    let mut top = map.top() + m;
    for control in &shown {
        let rect = Rect::from_min_size(Pos2::new(left, top), Vec2::new(SIDE, control.height()));
        top += control.height() + GAP;
        match control {
            Control::Zoom => {
                plate(ui, rect);
                let (upper, lower) = rect.split_top_bottom_at_fraction(0.5);
                ui.painter().hline(
                    rect.x_range().shrink(6.0),
                    rect.center().y,
                    Stroke::new(1.0, theme::line()),
                );
                if icon_button(ui, upper, "map_zoom_in", Icon::Add, "Zoom in", false).clicked() {
                    view.scene.zoom_by(0.5);
                }
                if icon_button(ui, lower, "map_zoom_out", Icon::Remove, "Zoom out", false).clicked()
                {
                    view.scene.zoom_by(2.0);
                }
            }
            Control::Fit => {
                plate(ui, rect);
                if icon_button(ui, rect, "map_fit", Icon::Fit, "Fit the track", false).clicked() {
                    view.scene.reset_camera();
                }
            }
            Control::Dimension => {
                plate(ui, rect);
                let three_d = view.three_d();
                let (label, tooltip) = if three_d {
                    ("2D", "Switch to 2D")
                } else {
                    ("3D", "Switch to 3D")
                };
                if text_button(ui, rect, "map_dimension", label, tooltip).clicked() {
                    view.switch_dimension(!three_d);
                }
            }
            Control::Compass => compass(ui, view, rect),
            Control::Camera => {
                plate(ui, rect);
                // Lit while it moves with the aircraft
                let locked = view.scene.mode != MapCamera::Free;
                let response = icon_button(ui, rect, "map_camera", Icon::Camera, "Camera", locked);
                egui::Popup::menu(&response)
                    .gap(GAP)
                    .align(egui::RectAlign::LEFT_START)
                    .frame(widgets::popup_frame())
                    .show(|ui| {
                        ui.set_width(150.0);
                        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                        for mode in MapCamera::ALL {
                            let chosen = view.scene.mode == mode;
                            if widgets::menu_row(ui, None, mode.label(), None, chosen).clicked() {
                                view.scene.mode = mode;
                            }
                        }
                    });
            }
            Control::Layers => {
                plate(ui, rect);
                // A list of the panel open: a click outside the panel is for the list
                let list_open = egui::Popup::is_any_open(ui.ctx());
                if view.layers_open {
                    ui.painter().rect_filled(
                        rect.shrink(3.0),
                        CornerRadius::same(theme::CONTROL_RADIUS),
                        theme::wash_hover(),
                    );
                }
                let response = icon_button(ui, rect, "map_layers", Icon::Layers, "Layers", false);
                if response.clicked() {
                    view.layers_open = !view.layers_open;
                }
                let shown_panel = egui::Popup::from_response(&response)
                    .open(view.layers_open)
                    .gap(GAP)
                    .align(egui::RectAlign::LEFT_START)
                    // Rows of their own, not of a menu: room around them
                    .frame(widgets::popup_frame().inner_margin(Margin::symmetric(10, 6)))
                    .show(|ui| layers(ui, view, switches, &shown));
                // Closed by a click outside it and its button, or by Escape, as a menu
                if let Some(panel) = shown_panel {
                    let outside = ui.input(|i| {
                        i.pointer.any_click()
                            && i.pointer.interact_pos().is_some_and(|at| {
                                !panel.response.rect.contains(at) && !rect.contains(at)
                            })
                    });
                    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
                    if (outside || escape) && !list_open {
                        view.layers_open = false;
                    }
                }
            }
        }
    }
}

/// What the map shows, in three groups under their names: the map itself (the dimension and the
/// camera when the stack has no room for them, the land, the track and its colors), what the
/// scene adds to it, and what is shown over it. Each a line with its name and, on the right, a
/// list to choose from or a switch.
#[profiling::function]
fn layers(ui: &mut Ui, view: &mut MapView, switches: Switches, stacked: &[Control]) {
    const WIDTH: f32 = 172.0;
    let font = theme::mono(12.0);
    ui.set_width(WIDTH);
    ui.spacing_mut().item_spacing = vec2(0.0, 4.0);
    // Its name on the left, its control on the right; each its own id
    fn line<R>(
        ui: &mut Ui,
        label: &str,
        font: &egui::FontId,
        control: impl FnOnce(&mut Ui) -> R,
    ) -> R {
        ui.push_id(label, |ui| {
            let (rect, _) =
                ui.allocate_exact_size(vec2(WIDTH, widgets::COMPACT_HEIGHT), Sense::hover());
            ui.painter().text(
                rect.left_center(),
                egui::Align2::LEFT_CENTER,
                label,
                font.clone(),
                theme::ink_3(),
            );
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
                control,
            )
            .inner
        })
        .inner
    }
    let choose = |ui: &mut Ui, label: &str, options: &[&str], selected: usize| {
        line(ui, label, &font, |ui| {
            widgets::dropdown(ui, &format!("map_layers_{label}"), options, selected)
        })
    };
    // A group's name, above its lines
    // A group's name above its lines; a line across between two groups, with room above the
    // name, more than between two lines
    let heading = |ui: &mut Ui, text: &str, first: bool| {
        if !first {
            ui.add_space(4.0);
            let (rule, _) = ui.allocate_exact_size(vec2(WIDTH, 1.0), Sense::hover());
            ui.painter().hline(
                rule.x_range(),
                rule.center().y,
                Stroke::new(1.0, theme::line()),
            );
            ui.add_space(4.0);
        }
        let job = widgets::caps(text, theme::mono(10.0), theme::ink_2());
        let galley = ui.painter().layout_job(job);
        let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, 16.0), Sense::hover());
        ui.painter().galley(
            egui::pos2(rect.left(), rect.bottom() - galley.size().y - 2.0),
            galley,
            theme::ink_2(),
        );
    };
    heading(ui, "Map", true);
    if !stacked.contains(&Control::Dimension) {
        if let Some(index) = choose(ui, "View", &["2D", "3D"], usize::from(view.three_d())) {
            view.switch_dimension(index == 1);
        }
    }
    if !stacked.contains(&Control::Camera) {
        let labels = ["Free", "Follow", "FPV", "Pilot"];
        let selected = MapCamera::ALL
            .iter()
            .position(|&c| c == view.scene.mode)
            .unwrap_or(0);
        if let Some(index) = choose(ui, "Camera", &labels, selected) {
            view.scene.mode = MapCamera::ALL[index];
        }
    }
    if view.scene.has_map() {
        let labels = Basemap::ALL.map(Basemap::label);
        let selected = Basemap::ALL
            .iter()
            .position(|&b| b == view.scene.basemap)
            .unwrap_or(0);
        // Two short choices: side by side, as they fit
        let picked = line(ui, "Style", &font, |ui| {
            widgets::segmented_sized(ui, &labels, selected, 12.0, widgets::COMPACT_HEIGHT)
        });
        if let Some(index) = picked {
            view.scene.basemap = Basemap::ALL[index];
        }
    }
    let labels = Shown::ALL.map(Shown::label);
    let selected = Shown::ALL
        .iter()
        .position(|&s| s == view.shown)
        .unwrap_or(0);
    if let Some(index) = choose(ui, "Track", &labels, selected) {
        view.shown = Shown::ALL[index];
    }
    // What the track's colors show
    if view.shown != Shown::None {
        let offered = ColorBy::offered_for(view.track.as_ref().map(|t| &*t.flight));
        let labels: Vec<&str> = offered.iter().map(|c| c.label()).collect();
        let selected = offered
            .iter()
            .position(|&c| c == view.color_by)
            .unwrap_or(0);
        // A chip of the colors before the choice: the two read as one control
        let video = view.color_by == ColorBy::Video;
        let picked = line(ui, "Colors", &font, |ui| {
            let picked = widgets::dropdown(ui, "map_layers_Colors", &labels, selected);
            ui.add_space(4.0);
            let (chip, _) = ui.allocate_exact_size(vec2(22.0, 6.0), Sense::hover());
            if video {
                paint_recording(ui.painter(), chip);
            } else {
                paint_ramp(ui.painter(), chip);
            }
            picked
        });
        if let Some(index) = picked {
            view.color_by = offered[index];
        }
    }
    let switch = |ui: &mut Ui, label: &str, on: bool| {
        line(ui, label, &font, |ui| widgets::switch(ui, on, label, 16.0))
    };
    heading(ui, "Scene", false);
    if switch(ui, "Buildings", view.scene.show_buildings) {
        view.scene.show_buildings = !view.scene.show_buildings;
    }
    // The flight at the playhead
    heading(ui, "Overlay", false);
    if switch(ui, "Status bar", view.status) {
        view.status = !view.status;
    }
    if switch(ui, "Battery", view.battery) {
        view.battery = !view.battery;
    }
    if switch(ui, "Values", view.values) {
        view.values = !view.values;
    }
    if switch(ui, "Attitude", view.attitude) {
        view.attitude = !view.attitude;
    }
    if switch(ui, "Obstacles", view.obstacles) {
        view.obstacles = !view.obstacles;
    }
    if switch(ui, "Gimbal", view.gimbal) {
        view.gimbal = !view.gimbal;
    }
    if switch(ui, "Air traffic", view.traffic) {
        view.traffic = !view.traffic;
    }
    if switches.sticks && switch(ui, "Sticks", view.sticks) {
        view.sticks = !view.sticks;
    }
}

/// The track's gradient in `rect`, from its lowest values on the left
fn paint_ramp(painter: &egui::Painter, rect: Rect) {
    let steps = 24;
    for i in 0..steps {
        let f0 = i as f32 / steps as f32;
        let f1 = (i + 1) as f32 / steps as f32;
        let cell = Rect::from_x_y_ranges(
            rect.left() + rect.width() * f0..=rect.left() + rect.width() * f1,
            rect.y_range(),
        );
        painter.rect_filled(cell, 0.0, ramp((f0 + f1) / 2.0));
    }
}

/// The track's colors for the videos in `rect`: gray, then red where it records
fn paint_recording(painter: &egui::Painter, rect: Rect) {
    let (off, on) = rect.split_left_right_at_fraction(0.5);
    painter.rect_filled(off, 0.0, theme::ink_3());
    painter.rect_filled(on, 0.0, theme::error());
}

/// The plate under a control: as the other overlays
fn plate(ui: &Ui, rect: Rect) {
    ui.painter().rect(
        rect,
        CornerRadius::same(theme::CONTROL_RADIUS + 3),
        theme::overlay(),
        Stroke::new(1.0, theme::line()),
        egui::StrokeKind::Inside,
    );
}

/// A button over its plate: washed under the pointer, `lit` in the accent
fn button(ui: &Ui, rect: Rect, id: &str, tooltip: &str) -> egui::Response {
    let response = ui
        .interact(rect, ui.scope_id().with(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip);
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    if response.hovered() || open {
        ui.painter().rect_filled(
            rect.shrink(3.0),
            CornerRadius::same(theme::CONTROL_RADIUS),
            theme::wash_hover(),
        );
    }
    response
}

fn icon_button(
    ui: &Ui,
    rect: Rect,
    id: &str,
    icon: Icon,
    tooltip: &str,
    lit: bool,
) -> egui::Response {
    let response = button(ui, rect, id, tooltip);
    let ink = if lit {
        theme::accent()
    } else if response.hovered() {
        theme::ink()
    } else {
        theme::ink_2()
    };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(16.0)),
        icon,
        ink,
    );
    response
}

fn text_button(ui: &Ui, rect: Rect, id: &str, text: &str, tooltip: &str) -> egui::Response {
    let response = button(ui, rect, id, tooltip);
    let ink = if response.hovered() {
        theme::ink()
    } else {
        theme::ink_2()
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        theme::mono(12.0),
        ink,
    );
    response
}

/// The compass, round: its needle points north on the map, flat on the screen however the map
/// is tilted. A click turns the map north up.
#[profiling::function]
fn compass(ui: &mut Ui, view: &mut MapView, rect: Rect) {
    let Some(yaw) = view.scene.heading() else {
        return;
    };
    let (center, radius) = (rect.center(), SIDE / 2.0);
    let response = ui
        .interact(rect, ui.scope_id().with("map_compass"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Face north");
    if response.clicked() {
        view.scene.face_north();
    }
    let painter = ui.painter();
    painter.circle(
        center,
        radius - 0.5,
        theme::overlay(),
        Stroke::new(1.0, theme::line()),
    );
    if response.hovered() {
        painter.circle_filled(center, radius - 3.0, theme::wash_hover());
    }
    // The north and the east, turned by where the camera looks
    let (sin, cos) = yaw.sin_cos();
    let north = Vec2::new(-sin, -cos);
    let east = Vec2::new(cos, -sin);
    let (long, wide) = (radius - 5.0, 3.5);
    let tip = center + north * long;
    let tail = center - north * long;
    let (west_side, east_side) = (center - east * wide, center + east * wide);
    // Clockwise on the screen, as egui fills them
    painter.add(Shape::convex_polygon(
        vec![tip, east_side, west_side],
        theme::error(),
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        vec![tail, west_side, east_side],
        theme::ink_3(),
        Stroke::NONE,
    ));
}

/// The credits of the map's sources in the bottom-right corner, as web maps fold them: a round
/// info button, and beside it, when open, the credits in a pill that ends with it. A click on the
/// button opens or folds them.
#[profiling::function]
fn attribution(ui: &mut Ui, map: Rect, servers: &[TileServer], open: &mut bool) {
    if servers.is_empty() {
        return;
    }
    let side = credits_side();
    let button = Rect::from_min_size(
        map.right_bottom() - Vec2::splat(margin(map) + side),
        Vec2::splat(side),
    );
    let response = ui
        .interact(button, ui.scope_id().with("map_credits"), Sense::click())
        .on_hover_text(if *open { "Hide the credits" } else { "Credits" });
    if response.clicked() {
        *open = !*open;
    }
    let fill = theme::overlay();
    let stroke = Stroke::new(1.0, theme::line());
    let rounding = CornerRadius::same((side / 2.0).ceil() as u8);
    if *open {
        let font = theme::body(10.0);
        let gap = 8.0;
        let width: f32 = servers
            .iter()
            .map(|server| {
                ui.painter()
                    .layout_no_wrap(server.credit.clone(), font.clone(), theme::ink_3())
                    .size()
                    .x
            })
            .sum::<f32>()
            + gap * (servers.len() - 1) as f32;
        // From the left of the map at most: wider, the credits are cut
        let left = (button.left() - 6.0 - width - 10.0).max(map.left() + 6.0);
        let pill = Rect::from_min_max(Pos2::new(left, button.top()), button.max);
        ui.painter()
            .rect(pill, rounding, fill, stroke, egui::StrokeKind::Inside);
        let text = Rect::from_min_max(
            Pos2::new(left + 10.0, button.top()),
            Pos2::new(button.left() - 6.0, button.bottom()),
        );
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(text)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                ui.set_clip_rect(text.intersect(ui.clip_rect()));
                ui.spacing_mut().item_spacing.x = gap;
                // The map's own first, the imagery's last
                for server in servers.iter().rev() {
                    credit_link(ui, server);
                }
            },
        );
    }
    let painter = ui.painter();
    if !*open {
        // The same shape as the pill, folded to the button: the same height and edge
        painter.rect(button, rounding, fill, stroke, egui::StrokeKind::Inside);
    }
    if response.hovered() {
        painter.circle_filled(button.center(), side / 2.0 - 2.0, theme::wash_hover());
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let ink = if response.hovered() || *open {
        theme::ink()
    } else {
        theme::ink_2()
    };
    crate::ui::icons::paint(painter, button.shrink(3.0), Icon::Info, ink);
}

/// The side of the credits' button
fn credits_side() -> f32 {
    widgets::COMPACT_HEIGHT - 4.0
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
    use crate::panels::map::{MapSources, MapView, Switches};

    /// A frame of the map's controls, with a click there if any
    fn frame(ctx: &egui::Context, view: &mut MapView, map: Rect, click: Option<Pos2>) {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0))),
            ..Default::default()
        };
        if let Some(at) = click {
            input.events.push(egui::Event::PointerMoved(at));
            for pressed in [true, false] {
                input.events.push(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
            }
        }
        let mut output = ctx.run_ui(input, |ui| {
            controls(ui, view, map, Switches { sticks: true });
        });
        output.textures_delta.clear();
    }

    #[test]
    fn the_layers_panel_stays_open_while_one_of_its_lists_is() {
        let ctx = egui::Context::default();
        let mut view = MapView::new(&ctx, &MapSources::none());
        let map = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
        // Where the layers' button is in the stack
        let m = margin(map);
        let mut top = map.top() + m;
        let mut button = Rect::NOTHING;
        for control in stack(map.height() - 2.0 * m - BOTTOM) {
            let rect = Rect::from_min_size(
                Pos2::new(map.right() - m - SIDE, top),
                vec2(SIDE, control.height()),
            );
            if control == Control::Layers {
                button = rect;
            }
            top += control.height() + GAP;
        }
        let away = Pos2::new(100.0, 700.0);
        frame(&ctx, &mut view, map, None);
        frame(&ctx, &mut view, map, Some(button.center()));
        assert!(view.layers_open);
        // A list of its open: a click outside the panel is for the list
        egui::Popup::open_id(&ctx, egui::Id::unique("a list"));
        frame(&ctx, &mut view, map, Some(away));
        assert!(view.layers_open);
        // No list open: a click outside closes it
        egui::Popup::close_all(&ctx);
        frame(&ctx, &mut view, map, None);
        frame(&ctx, &mut view, map, Some(away));
        assert!(!view.layers_open);
    }

    #[test]
    fn a_small_map_keeps_fit_and_the_layers_and_leaves_out_the_zoom_first() {
        use Control::*;
        assert_eq!(
            stack(400.0),
            vec![Zoom, Fit, Camera, Layers, Dimension, Compass]
        );
        // No room for the zoom's two buttons
        assert_eq!(stack(200.0), vec![Fit, Camera, Layers, Dimension, Compass]);
        assert_eq!(stack(150.0), vec![Fit, Layers, Dimension, Compass]);
        assert_eq!(stack(60.0), vec![Fit, Layers]);
        assert_eq!(stack(0.0), vec![Fit, Layers]);
    }
}
