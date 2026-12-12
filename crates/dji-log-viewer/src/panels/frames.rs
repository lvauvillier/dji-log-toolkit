//! The frames of the log as a table: a row per frame, its time first, then a column per channel
//! the user chose. The header stays at the top while the rows scroll under it, and scrolls
//! sideways with them. The row at the playhead is lit, and kept in view when the playhead moves
//! from elsewhere; a click on a row moves the playhead to its frame. A drag of a column's edge
//! in the header widens or narrows it, a drag of its name moves it among the others, the pointer
//! over its name tells what it is; the columns
//! shown go to a CSV. The events of the log are marked in a margin before the time, on the frame
//! they happened in, their messages under the pointer.

use std::collections::BTreeMap;

use egui::{Align2, CornerRadius, Rect, Sense, Stroke, Ui, Vec2};
use flight_model::{BatteryChannel, BatteryId, Channel, FlightLog, Quantity};
use flight_session::{Call, Session};
use serde_json::json;

use super::events;
use crate::theme;
use crate::ui::icons::Icon;
use crate::ui::widgets::{self, Kind};
use crate::units::Units;

const ROW_HEIGHT: f32 = 22.0;
/// The margin of the events, before the time
const EVENTS_MARGIN: f32 = 14.0;
const HEADER_HEIGHT: f32 = 26.0;
const TOOLBAR_HEIGHT: f32 = 28.0;
/// The room inside a cell, on each side
const CELL_PAD: f32 = 10.0;
const MIN_COLUMN: f32 = 64.0;
const TIME_COLUMN: f32 = 78.0;
const COLUMNS_MENU_WIDTH: f32 = 260.0;
const COLUMNS_MENU_HEIGHT: f32 = 380.0;
/// How wide the grip on a column's edge is, in the header
const GRIP: f32 = 8.0;
/// The id of the time's column among the widths
const TIME: &str = "time";

/// The columns shown until the user chooses, those the flight has
const DEFAULT_COLUMNS: [Channel; 10] = [
    Channel::HeightAboveTakeoff,
    Channel::HorizontalSpeed,
    Channel::VerticalSpeed,
    Channel::DistanceToHome,
    Channel::Battery(BatteryId::Total, BatteryChannel::ChargeLevel),
    Channel::Battery(BatteryId::Total, BatteryChannel::Voltage),
    Channel::FlightMode,
    Channel::Satellites,
    Channel::Latitude,
    Channel::Longitude,
];

/// What the table keeps between frames
#[derive(Default)]
pub struct FramesView {
    /// The columns the user chose, by channel id, in their order; the default ones while none
    pub columns: Option<Vec<String>>,
    /// The widths the user gave columns, by channel id, the time's as `time`
    pub widths: BTreeMap<String, f32>,
    /// The columns changed this frame
    changed: bool,
    /// The playhead last frame: the rows follow it when it moves
    playhead: Option<f64>,
    /// Where the table last sent the playhead: it doesn't follow a move of its own
    seeked: Option<f64>,
    /// How far the rows are scrolled sideways, for the header over them
    offset_x: f32,
    /// The column being dragged to another place, by its index
    moving: Option<usize>,
}

impl FramesView {
    pub fn with_columns(columns: Option<Vec<String>>, widths: BTreeMap<String, f32>) -> Self {
        FramesView {
            columns,
            widths,
            ..FramesView::default()
        }
    }

    /// Whether the user changed the columns since last asked
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// The columns of this flight: those chosen that it has, in their order
    fn columns(&self, flight: &FlightLog) -> Vec<Channel> {
        match &self.columns {
            Some(ids) => ids
                .iter()
                .filter_map(|id| flight.channels().find(|c| c.id() == *id))
                .collect(),
            None => DEFAULT_COLUMNS
                .into_iter()
                .filter(|&c| has_values(flight, c))
                .collect(),
        }
    }

    fn set_columns(&mut self, columns: &[Channel]) {
        self.columns = Some(columns.iter().map(Channel::id).collect());
        self.changed = true;
    }
}

/// Whether a channel has something to show: a sampled one with a value, or a state one
fn has_values(flight: &FlightLog, channel: Channel) -> bool {
    flight.series(channel).is_some_and(|s| s.has_values()) || flight.states(channel).is_some()
}

/// A column: its channel, its header and its width
struct Column {
    channel: Channel,
    id: String,
    header: String,
    width: f32,
}

#[profiling::function]
pub fn ui(
    ui: &mut Ui,
    view: &mut FramesView,
    session: &Session,
    units: Units,
    calls: &mut Vec<Call>,
    can_export: bool,
) {
    let Some(flight) = session.flight() else {
        return;
    };
    let count = flight.timeline.len();
    let start = flight.timeline.t.first().copied().unwrap_or(0.0);
    let playhead = session.playhead();
    let current = flight.timeline.frame_at(playhead);
    let channels = view.columns(flight);

    if toolbar(ui, view, flight, &channels, count, can_export) {
        let ids: Vec<String> = channels.iter().map(Channel::id).collect();
        calls.push(Call::new(
            "flight_export",
            json!({ "format": "csv", "channels": ids }),
        ));
    }

    let font = theme::mono(12.0);
    let header_font = theme::medium(12.0);
    let columns: Vec<Column> = channels
        .iter()
        .map(|&channel| {
            let header = header(channel, units);
            let id = channel.id();
            // As wide as its name, or as its values at the start, middle, end and playhead
            let width = view.widths.get(&id).copied().unwrap_or_else(|| {
                let measure = |text: String, font: &egui::FontId| {
                    ui.painter()
                        .layout_no_wrap(text, font.clone(), theme::ink())
                        .size()
                        .x
                };
                let values = [Some(0), Some(count / 2), count.checked_sub(1), current]
                    .into_iter()
                    .flatten()
                    .filter_map(|frame| value(flight, channel, frame, units))
                    .map(|text| measure(text, &font))
                    .fold(0.0, f32::max);
                (measure(header.clone(), &header_font).max(values) + 2.0 * CELL_PAD).max(MIN_COLUMN)
            });
            Column {
                channel,
                id,
                header,
                width,
            }
        })
        .collect();
    let time_width = view.widths.get(TIME).copied().unwrap_or(TIME_COLUMN) + EVENTS_MARGIN;
    let content_width = time_width + columns.iter().map(|c| c.width).sum::<f32>();

    // The header, scrolled sideways as the rows were last frame
    let (header_rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), HEADER_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter_at(header_rect);
    painter.hline(
        header_rect.x_range(),
        header_rect.bottom() - 0.5,
        egui::Stroke::new(1.0, theme::line()),
    );
    let mut x = header_rect.left() - view.offset_x;
    let y = header_rect.center().y;
    let cut = |text: &str, width: f32| {
        let mut job = egui::text::LayoutJob::simple_singleline(
            text.to_owned(),
            header_font.clone(),
            theme::ink_2(),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width((width - 2.0 * CELL_PAD).max(0.0));
        ui.painter().layout_job(job)
    };
    let galley = cut("Time", time_width - EVENTS_MARGIN);
    painter.galley(
        egui::pos2(x + EVENTS_MARGIN + CELL_PAD, y - galley.size().y / 2.0),
        galley,
        theme::ink_2(),
    );
    let mut edges = vec![(TIME.to_owned(), x + time_width, time_width - EVENTS_MARGIN)];
    // The columns' places in the header, for a column dragged among them
    let mut places = Vec::with_capacity(columns.len());
    let mut moved_to = None;
    x += time_width;
    for column in &columns {
        let galley = cut(&column.header, column.width);
        painter.galley(
            egui::pos2(
                x + column.width - CELL_PAD - galley.size().x,
                y - galley.size().y / 2.0,
            ),
            galley,
            theme::ink_2(),
        );
        // What the column is, under the pointer
        let cell = Rect::from_min_size(
            egui::pos2(x, header_rect.top()),
            Vec2::new(column.width, HEADER_HEIGHT),
        )
        .intersect(header_rect)
        .shrink2(Vec2::new(GRIP / 2.0, 0.0));
        places.push(x..x + column.width);
        if cell.is_positive() {
            let channel = column.channel;
            let index = places.len() - 1;
            let response = ui.interact(
                cell,
                ui.scope_id().with(("frames_header", &column.id)),
                Sense::drag(),
            );
            if response.drag_started() {
                view.moving = Some(index);
            }
            if response.dragged() || view.moving == Some(index) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            if response.drag_stopped() {
                moved_to = response.interact_pointer_pos().map(|p| p.x);
            }
            if view.moving.is_some() {
                continue_header(&mut x, column, &mut edges);
                continue;
            }
            response
                .on_hover_cursor(egui::CursorIcon::Grab)
                .on_hover_ui(|ui| {
                    ui.set_max_width(260.0);
                    ui.label(
                        egui::RichText::new(channel.label())
                            .font(theme::medium(12.0))
                            .color(theme::ink()),
                    );
                    ui.label(
                        egui::RichText::new(channel.description())
                            .font(theme::body(12.0))
                            .color(theme::ink_2()),
                    );
                });
        }
        continue_header(&mut x, column, &mut edges);
    }
    // The column dragged: lit where it was, a line where it goes
    if let Some(from) = view.moving {
        let place = |p: f32| {
            places
                .iter()
                .filter(|r| (r.start + r.end) / 2.0 < p)
                .count()
        };
        if let (Some(range), Some(pointer)) = (places.get(from), ui.ctx().pointer_hover_pos()) {
            painter.rect_filled(
                Rect::from_x_y_ranges(
                    egui::Rangef::new(range.start, range.end),
                    header_rect.y_range(),
                ),
                CornerRadius::same(theme::CONTROL_RADIUS),
                theme::wash_selected(),
            );
            let to = place(pointer.x);
            let edge = match places.get(to) {
                Some(range) => range.start,
                None => places.last().map_or(range.end, |r| r.end),
            };
            painter.vline(
                edge,
                header_rect.y_range(),
                egui::Stroke::new(2.0, theme::accent()),
            );
        }
        let released = !ui.input(|i| i.pointer.primary_down());
        if let Some(x) = moved_to.or_else(|| {
            released
                .then(|| ui.ctx().pointer_latest_pos().map(|p| p.x))
                .flatten()
        }) {
            if let Some(order) = moved(&channels, from, place(x)) {
                view.set_columns(&order);
            }
            view.moving = None;
        } else if released {
            view.moving = None;
        }
    }
    // Each column's right edge widens or narrows it, marked faintly
    for (id, edge, width) in edges {
        if !header_rect.x_range().contains(edge) {
            continue;
        }
        let grip = Rect::from_center_size(
            egui::pos2(edge, header_rect.center().y),
            Vec2::new(GRIP, HEADER_HEIGHT),
        );
        let response = ui
            .interact(
                grip,
                ui.scope_id().with(("frames_edge", &id)),
                Sense::drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeColumn);
        let lit = response.hovered() || response.dragged();
        painter.vline(
            edge - 0.5,
            header_rect.y_range().shrink(6.0),
            egui::Stroke::new(1.0, if lit { theme::ink_3() } else { theme::line() }),
        );
        if response.dragged() {
            let width = (width + response.drag_delta().x).max(MIN_COLUMN);
            view.widths.insert(id, width);
        }
        if response.drag_stopped() {
            view.changed = true;
        }
    }

    // The rows follow the playhead when it moves from elsewhere, and at first: also when the
    // panel is new where it is (moved, or its layout opened), its scrolling not kept yet
    let fresh =
        egui::scroll_area::State::load(ui.ctx(), ui.make_persistent_id("frames_rows")).is_none();
    let moved = fresh
        || view.playhead.is_none_or(|p| p != playhead)
            && !view.seeked.is_some_and(|t| (t - playhead).abs() < 1e-9);
    view.playhead = Some(playhead);
    let spacing = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut area = egui::ScrollArea::both()
        .id_salt("frames_rows")
        .auto_shrink(false);
    if let Some(frame) = current.filter(|_| moved) {
        let height = ui.available_height();
        let offset = (frame as f32 * ROW_HEIGHT - (height - ROW_HEIGHT) / 2.0).max(0.0);
        area = area.vertical_scroll_offset(offset);
    }
    let mut seek = None;
    let output = area.show_rows(ui, ROW_HEIGHT, count, |ui, rows| {
        ui.set_min_width(content_width);
        for index in rows {
            let (rect, response) = ui.allocate_exact_size(
                Vec2::new(content_width.max(ui.available_width()), ROW_HEIGHT),
                Sense::click(),
            );
            let painter = ui.painter();
            let radius = CornerRadius::same(theme::CONTROL_RADIUS);
            if response.hovered() {
                painter.rect_filled(rect, radius, theme::wash());
            }
            // The playhead's row outlined in the accent, over the hover
            if current == Some(index) {
                painter.rect_stroke(
                    rect,
                    radius,
                    Stroke::new(1.0, theme::accent()),
                    egui::StrokeKind::Inside,
                );
            }
            let t = flight.timeline.t[index];
            let y = rect.center().y;
            let mut x = rect.left();
            // The events of this frame: from its time to the next frame's
            let next = flight
                .timeline
                .t
                .get(index + 1)
                .copied()
                .unwrap_or(f64::INFINITY);
            let from = flight.events.partition_point(|e| e.t < t);
            let to = flight.events.partition_point(|e| e.t < next);
            let events = &flight.events[from..to.max(from)];
            let mut marked = None;
            if let Some(worst) = events.iter().max_by_key(|e| e.severity) {
                let center = egui::pos2(x + EVENTS_MARGIN / 2.0 + 2.0, y);
                painter.circle_filled(center, 3.0, events::severity_color(worst.severity));
                marked = Some(Rect::from_center_size(center, Vec2::splat(ROW_HEIGHT)));
            }
            x += EVENTS_MARGIN;
            painter.text(
                egui::pos2(x + CELL_PAD, y),
                Align2::LEFT_CENTER,
                time(t - start),
                font.clone(),
                theme::ink_3(),
            );
            x += time_width - EVENTS_MARGIN;
            for column in &columns {
                let cell = Rect::from_min_size(
                    egui::pos2(x, rect.top()),
                    Vec2::new(column.width, ROW_HEIGHT),
                );
                let (text, color) = match value(flight, column.channel, index, units) {
                    Some(text) => (text, theme::ink()),
                    None => ("—".to_owned(), theme::ink_4()),
                };
                // Cut to the cell: a long state never runs into the next one
                let mut job = egui::text::LayoutJob::simple_singleline(text, font.clone(), color);
                job.wrap = egui::text::TextWrapping::truncate_at_width(
                    (column.width - 2.0 * CELL_PAD).max(0.0),
                );
                let galley = painter.layout_job(job);
                painter.galley(
                    egui::pos2(
                        cell.right() - CELL_PAD - galley.size().x,
                        y - galley.size().y / 2.0,
                    ),
                    galley,
                    color,
                );
                x += column.width;
            }
            let over_mark = marked.is_some_and(|mark| {
                ui.ctx()
                    .pointer_hover_pos()
                    .is_some_and(|p| mark.contains(p))
            });
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            let response = if over_mark {
                response.on_hover_ui_at_pointer(|ui| {
                    for event in events {
                        let text = event
                            .message
                            .as_deref()
                            .unwrap_or(events::kind_label(event.kind));
                        ui.label(
                            egui::RichText::new(text)
                                .font(theme::body(12.0))
                                .color(events::severity_color(event.severity)),
                        );
                    }
                })
            } else {
                response
            };
            if response.clicked() {
                seek = Some(t);
            }
        }
    });
    ui.spacing_mut().item_spacing.y = spacing;
    if (output.state.clamped_offset().x - view.offset_x).abs() > f32::EPSILON {
        view.offset_x = output.state.clamped_offset().x;
        ui.ctx().request_repaint();
    }
    if let Some(t) = seek {
        view.seeked = Some(t);
        calls.push(Call::new("playback_seek", json!({ "t": t })));
    }
}

/// The columns with the one at `from` put before the one at `place` (at the end past the last),
/// none when it stays where it is
fn moved<T: Clone>(columns: &[T], from: usize, place: usize) -> Option<Vec<T>> {
    // Its place among the others, once taken out
    let to = if place > from { place - 1 } else { place };
    if to == from || from >= columns.len() {
        return None;
    }
    let mut order = columns.to_vec();
    let column = order.remove(from);
    order.insert(to.min(order.len()), column);
    Some(order)
}

/// Past a column of the header: its right edge kept for its grip
fn continue_header(x: &mut f32, column: &Column, edges: &mut Vec<(String, f32, f32)>) {
    *x += column.width;
    edges.push((column.id.clone(), *x, column.width));
}

/// The choice of the columns first, the count of frames, and the export of the columns: true
/// when asked for
fn toolbar(
    ui: &mut Ui,
    view: &mut FramesView,
    flight: &FlightLog,
    shown: &[Channel],
    count: usize,
    can_export: bool,
) -> bool {
    let mut export = false;
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        Vec2::new(width, TOOLBAR_HEIGHT),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_size(Vec2::new(width, TOOLBAR_HEIGHT));
            let response = widgets::button(ui, Kind::Secondary, Some(Icon::Table), "Columns");
            columns_menu(&response, view, flight, shown);
            ui.add_space(6.0);
            let rate = rate(flight);
            let text = match rate {
                Some(rate) => format!("{} frames · {rate} Hz", thousands(count)),
                None => format!("{} frames", thousands(count)),
            };
            ui.label(
                egui::RichText::new(text)
                    .font(theme::mono(11.0))
                    .color(theme::ink_3()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if can_export {
                    export = widgets::button(ui, Kind::Quiet, Some(Icon::Export), "CSV")
                        .on_hover_text("Export these columns, in the log's own units")
                        .clicked();
                }
            });
        },
    );
    ui.add_space(4.0);
    export
}

/// The channels of the flight by group, each checked when shown: a click adds it at the end or
/// takes it away
fn columns_menu(
    response: &egui::Response,
    view: &mut FramesView,
    flight: &FlightLog,
    shown: &[Channel],
) {
    egui::Popup::menu(response)
        .gap(2.0)
        .width(COLUMNS_MENU_WIDTH)
        .align(egui::RectAlign::BOTTOM_START)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(widgets::popup_frame())
        .show(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
            let mut channels: Vec<Channel> = flight
                .channels()
                .filter(|&c| has_values(flight, c))
                .collect();
            channels.sort();
            let mut toggled = None;
            egui::ScrollArea::vertical()
                .max_height(COLUMNS_MENU_HEIGHT)
                .show(ui, |ui| {
                    let mut last = None;
                    for channel in channels {
                        let group = group(channel);
                        if last != Some(group) {
                            // A line between the groups, then the group's name
                            if last.is_some() {
                                ui.add_space(4.0);
                                widgets::menu_separator(ui);
                            }
                            widgets::menu_heading(ui, group);
                            last = Some(group);
                        }
                        let checked = shown.contains(&channel);
                        if check_row(ui, &channel.label(), checked).clicked() {
                            toggled = Some(channel);
                        }
                    }
                });
            widgets::menu_separator(ui);
            let defaults = view.columns.is_some();
            ui.add_enabled_ui(defaults, |ui| {
                if widgets::menu_row(ui, None, "Default columns", None, false).clicked() {
                    view.columns = None;
                    view.changed = true;
                }
            });
            if let Some(channel) = toggled {
                let mut columns = shown.to_vec();
                match columns.iter().position(|&c| c == channel) {
                    Some(index) => {
                        columns.remove(index);
                    }
                    None => columns.push(channel),
                }
                view.set_columns(&columns);
            }
        });
}

/// A row of the menu of the columns: a box, checked when the column shows, and its name
fn check_row(ui: &mut Ui, label: &str, checked: bool) -> egui::Response {
    const BOX: f32 = 14.0;
    const PAD: f32 = 8.0;
    let width = ui.available_width();
    let (row, response) =
        ui.allocate_exact_size(Vec2::new(width, widgets::COMPACT_HEIGHT), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, checked, label));
    if ui.is_rect_visible(row) {
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(
                row,
                CornerRadius::same(theme::CONTROL_RADIUS),
                theme::wash_hover(),
            );
        }
        let square = Rect::from_center_size(
            egui::pos2(row.left() + PAD + BOX / 2.0, row.center().y),
            Vec2::splat(BOX),
        );
        let radius = CornerRadius::same(3);
        if checked {
            painter.rect_filled(square, radius, theme::ink());
            widgets::check(painter, square.center(), theme::chrome());
        } else {
            painter.rect_stroke(
                square,
                radius,
                egui::Stroke::new(1.0, theme::ink_3()),
                egui::StrokeKind::Inside,
            );
        }
        let ink = if checked || response.hovered() {
            theme::ink()
        } else {
            theme::ink_2()
        };
        painter.text(
            egui::pos2(square.right() + 8.0, row.center().y),
            Align2::LEFT_CENTER,
            label,
            theme::body(13.0),
            ink,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The group of a channel in the menu of the columns, in the order of the channels
fn group(channel: Channel) -> &'static str {
    use Channel::*;
    match channel {
        Latitude | Longitude | HeightAboveTakeoff | AltitudeMsl | VisionHeight => "Position",
        Velocity(_) | HorizontalSpeed | VerticalSpeed | DirectionOfTravel => "Motion",
        Attitude(_) | Gimbal(_) => "Attitude",
        HomeLatitude | HomeLongitude | DistanceToHome | DistanceTraveled | ReturnHomeHeight
        | HeightLimit => "Home",
        Battery(..) => "Battery",
        Stick(_) | Signal(_) => "Remote",
        Satellites | PositionQuality | Rtk(_) => "Navigation",
        WindSpeed | Obstacle(_) | NearbyAircraft => "Surroundings",
        FlightMode | GoHomeStatus | MotorsOn | OnGround | GimbalMode | RemoteModeSwitch
        | PositionSource | RtkSolution | WindDirection => "States",
        Flag(_) => "Flags",
        Derived(_) => "Computed",
        _ => "Other",
    }
}

/// A column's header: the channel's name, and its unit in the user's units
fn header(channel: Channel, units: Units) -> String {
    let quantity = channel.info().quantity;
    let unit = match channel {
        Channel::Stick(_) => "%",
        _ if quantity == Quantity::Duration => "",
        _ => units.unit(quantity),
    };
    if unit.is_empty() {
        channel.label()
    } else {
        format!("{} ({unit})", channel.label())
    }
}

/// A channel's value at a frame, in the user's units; none where it has none
fn value(flight: &FlightLog, channel: Channel, frame: usize, units: Units) -> Option<String> {
    if let Some(states) = flight.states(channel) {
        return states.at_frame(frame).map(|state| state.label.clone());
    }
    let value = flight.series(channel)?.get(frame);
    if !value.is_finite() {
        return None;
    }
    let info = channel.info();
    Some(match info.quantity {
        Quantity::Duration => crate::timeline::clock(value),
        quantity => {
            let value = units.convert(quantity, value);
            let value = match channel {
                Channel::Stick(_) => value * 100.0,
                _ => value,
            };
            widgets::number(value, usize::from(info.precision))
        }
    })
}

/// A time from the start of the log, to the tenth of a second: frames come several a second
fn time(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0).round() as u64;
    let (whole, tenth) = (tenths / 10, tenths % 10);
    format!("{}.{tenth}", crate::timeline::clock(whole as f64))
}

/// The usual frames per second, rounded
fn rate(flight: &FlightLog) -> Option<u32> {
    let t = &flight.timeline.t;
    let mut intervals: Vec<f64> = t.windows(2).map(|w| w[1] - w[0]).collect();
    intervals.sort_by(f64::total_cmp);
    let usual = *intervals.get(intervals.len() / 2)?;
    (usual > 0.0).then(|| (1.0 / usual).round() as u32)
}

/// A count with a thin space between thousands
fn thousands(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_dragged_goes_before_the_one_it_is_dropped_on() {
        let columns = ['a', 'b', 'c', 'd'];
        assert_eq!(moved(&columns, 0, 2), Some(vec!['b', 'a', 'c', 'd']));
        assert_eq!(moved(&columns, 0, 4), Some(vec!['b', 'c', 'd', 'a']));
        assert_eq!(moved(&columns, 3, 0), Some(vec!['d', 'a', 'b', 'c']));
        assert_eq!(moved(&columns, 1, 1), None);
        assert_eq!(moved(&columns, 1, 2), None);
    }

    #[test]
    fn times_and_counts_read_as_people_write_them() {
        assert_eq!(time(83.44), "1:23.4");
        assert_eq!(time(0.0), "0:00.0");
        assert_eq!(thousands(9512), "9,512");
        assert_eq!(thousands(512), "512");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }
}
