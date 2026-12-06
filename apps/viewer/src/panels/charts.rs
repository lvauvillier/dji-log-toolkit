//! The charts, one per panel, which the user can tab, split and move. They share the time axis,
//! the pointer and the playhead: zooming one zooms them all, hovering one shows its time on all.
//! A click moves the playhead, a drag of the playhead line scrubs; the wheel and a drag elsewhere
//! zoom and pan the time, a double click shows it all.

use std::sync::Arc;

use egui::{Id, Stroke, Ui};
use egui_plot::{AxisHints, GridMark, Line, Plot, PlotPoints, Points};
use flight_commands::{Call, Session};
use flight_model::{
    Angle, BatteryChannel, BatteryId, Channel, Direction, FlightLog, Link, RtkChannel, Stick,
};
use serde_json::json;

use super::pyramid::Pyramid;
use super::states::{self, Lane};
use crate::shell::clock;
use crate::theme::{self, Hue};
use crate::ui::icons::Icon;
use crate::ui::widgets;
use crate::units::Units;

/// Points drawn per point of width at most: more adds nothing visible
const POINTS_PER_PIXEL: f32 = 3.0;
/// How close to the playhead, in points, the pointer grabs it
const GRAB_DISTANCE: f32 = 5.0;
/// The height of the row of values above a chart
const VALUES_HEIGHT: f32 = 14.0;

/// A chart, and the panel showing it
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Chart {
    Height,
    Speed,
    Battery,
    DistanceToHome,
    Voltage,
    Current,
    Temperature,
    Cells,
    Attitude,
    Gimbal,
    Sticks,
    Signal,
    Gps,
    Rtk,
    Obstacles,
    /// The states as lanes, on the same time axis
    States,
}

/// A line of a chart: its channel, its color, and its name beside the others. A value that is
/// not `drawn` is only shown above the chart: its scale would flatten the lines.
#[derive(Debug, Clone, Copy)]
struct Series {
    channel: Channel,
    hue: Hue,
    name: &'static str,
    drawn: bool,
}

const fn series(channel: Channel, hue: Hue, name: &'static str) -> Series {
    Series {
        channel,
        hue,
        name,
        drawn: true,
    }
}

const fn battery(channel: BatteryChannel) -> Channel {
    Channel::Battery(BatteryId::Total, channel)
}

const fn cell(cell: u8, hue: Hue, name: &'static str) -> Series {
    series(battery(BatteryChannel::CellVoltage(cell)), hue, name)
}

const HEIGHT: &[Series] = &[
    series(Channel::HeightAboveTakeoff, Hue::Blue, "Height"),
    series(Channel::VisionHeight, Hue::Orange, "VPS"),
];
const SPEED: &[Series] = &[
    series(Channel::HorizontalSpeed, Hue::Green, "H"),
    series(Channel::VerticalSpeed, Hue::Pink, "V"),
    series(Channel::WindSpeed, Hue::Teal, "Wind"),
];
const BATTERY: &[Series] = &[series(
    battery(BatteryChannel::ChargeLevel),
    Hue::Amber,
    "Charge",
)];
const DISTANCE: &[Series] = &[series(Channel::DistanceToHome, Hue::Purple, "Home")];
const VOLTAGE: &[Series] = &[series(
    battery(BatteryChannel::Voltage),
    Hue::Amber,
    "Voltage",
)];
const CURRENT: &[Series] = &[series(
    battery(BatteryChannel::Current),
    Hue::Orange,
    "Current",
)];
const TEMPERATURE: &[Series] = &[series(
    battery(BatteryChannel::Temperature),
    Hue::Pink,
    "Temperature",
)];
const CELLS: &[Series] = &[
    cell(1, Hue::Blue, "1"),
    cell(2, Hue::Green, "2"),
    cell(3, Hue::Amber, "3"),
    cell(4, Hue::Pink, "4"),
    cell(5, Hue::Purple, "5"),
    cell(6, Hue::Orange, "6"),
    cell(7, Hue::Teal, "7"),
    cell(8, Hue::Gray, "8"),
    cell(9, Hue::Blue, "9"),
    cell(10, Hue::Green, "10"),
    cell(11, Hue::Amber, "11"),
    cell(12, Hue::Pink, "12"),
    cell(13, Hue::Purple, "13"),
    cell(14, Hue::Orange, "14"),
    Series {
        drawn: false,
        ..series(
            battery(BatteryChannel::CellDeviation),
            Hue::Gray,
            "Deviation",
        )
    },
];
const ATTITUDE: &[Series] = &[
    series(Channel::Attitude(Angle::Pitch), Hue::Orange, "Pitch"),
    series(Channel::Attitude(Angle::Roll), Hue::Teal, "Roll"),
    series(Channel::Attitude(Angle::Yaw), Hue::Purple, "Yaw"),
];
const GIMBAL: &[Series] = &[
    series(Channel::Gimbal(Angle::Pitch), Hue::Orange, "Pitch"),
    series(Channel::Gimbal(Angle::Roll), Hue::Teal, "Roll"),
    series(Channel::Gimbal(Angle::Yaw), Hue::Purple, "Yaw"),
];
const STICKS: &[Series] = &[
    series(Channel::Stick(Stick::Throttle), Hue::Amber, "Throttle"),
    series(Channel::Stick(Stick::Yaw), Hue::Pink, "Yaw"),
    series(Channel::Stick(Stick::Pitch), Hue::Green, "Pitch"),
    series(Channel::Stick(Stick::Roll), Hue::Blue, "Roll"),
];
const SIGNAL: &[Series] = &[
    series(Channel::Signal(Link::Uplink), Hue::Blue, "Up"),
    series(Channel::Signal(Link::Downlink), Hue::Teal, "Down"),
];
const GPS: &[Series] = &[
    series(Channel::Satellites, Hue::Blue, "Satellites"),
    series(Channel::PositionQuality, Hue::Amber, "Level"),
    series(Channel::Rtk(RtkChannel::Satellites), Hue::Teal, "RTK"),
];
const RTK: &[Series] = &[
    series(
        Channel::Rtk(RtkChannel::LatitudeDeviation),
        Hue::Blue,
        "Lat",
    ),
    series(
        Channel::Rtk(RtkChannel::LongitudeDeviation),
        Hue::Green,
        "Lon",
    ),
    series(
        Channel::Rtk(RtkChannel::AltitudeDeviation),
        Hue::Teal,
        "Alt",
    ),
];
const OBSTACLES: &[Series] = &[
    series(Channel::Obstacle(Direction::Front), Hue::Blue, "Front"),
    series(Channel::Obstacle(Direction::Back), Hue::Green, "Back"),
    series(Channel::Obstacle(Direction::Left), Hue::Amber, "Left"),
    series(Channel::Obstacle(Direction::Right), Hue::Pink, "Right"),
    series(Channel::Obstacle(Direction::Up), Hue::Purple, "Up"),
    series(Channel::Obstacle(Direction::Down), Hue::Teal, "Down"),
];

impl Chart {
    /// The charts of the templates' grids
    pub const MAIN: [Chart; 4] = [
        Chart::Height,
        Chart::Speed,
        Chart::Battery,
        Chart::DistanceToHome,
    ];

    /// The charts drawn as lines, every one but the states
    const LINES: [Chart; 15] = [
        Chart::Height,
        Chart::Speed,
        Chart::Battery,
        Chart::DistanceToHome,
        Chart::Voltage,
        Chart::Current,
        Chart::Temperature,
        Chart::Cells,
        Chart::Attitude,
        Chart::Gimbal,
        Chart::Sticks,
        Chart::Signal,
        Chart::Gps,
        Chart::Rtk,
        Chart::Obstacles,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Chart::Height => "Height",
            Chart::Speed => "Speed",
            Chart::Battery => "Battery",
            Chart::DistanceToHome => "Distance to home",
            Chart::Voltage => "Voltage",
            Chart::Current => "Current",
            Chart::Temperature => "Temperature",
            Chart::Cells => "Cells",
            // Apart from the attitude instrument
            Chart::Attitude => "Pitch, roll, yaw",
            Chart::Gimbal => "Gimbal",
            // Apart from the sticks instrument
            Chart::Sticks => "Stick inputs",
            Chart::Signal => "Signal",
            Chart::Gps => "GPS",
            Chart::Rtk => "RTK precision",
            Chart::Obstacles => "Obstacles",
            Chart::States => "States",
        }
    }

    /// The id its panel is saved by, after `chart_`
    pub fn id(self) -> &'static str {
        match self {
            Chart::Height => "height",
            Chart::Speed => "speed",
            Chart::Battery => "battery",
            Chart::DistanceToHome => "distance_to_home",
            Chart::Voltage => "voltage",
            Chart::Current => "current",
            Chart::Temperature => "temperature",
            Chart::Cells => "cells",
            Chart::Attitude => "attitude",
            Chart::Gimbal => "gimbal",
            Chart::Sticks => "sticks",
            Chart::Signal => "signal",
            Chart::Gps => "gps",
            Chart::Rtk => "rtk",
            Chart::Obstacles => "obstacles",
            Chart::States => "states",
        }
    }

    /// The lines drawn
    fn series(self) -> &'static [Series] {
        match self {
            Chart::Height => HEIGHT,
            Chart::Speed => SPEED,
            Chart::Battery => BATTERY,
            Chart::DistanceToHome => DISTANCE,
            Chart::Voltage => VOLTAGE,
            Chart::Current => CURRENT,
            Chart::Temperature => TEMPERATURE,
            Chart::Cells => CELLS,
            Chart::Attitude => ATTITUDE,
            Chart::Gimbal => GIMBAL,
            Chart::Sticks => STICKS,
            Chart::Signal => SIGNAL,
            Chart::Gps => GPS,
            Chart::Rtk => RTK,
            Chart::Obstacles => OBSTACLES,
            Chart::States => &[],
        }
    }

    /// Whether the flight has something to draw in it
    pub fn has_data(self, flight: &FlightLog) -> bool {
        match self {
            Chart::States => !states::lanes(flight).is_empty(),
            _ => self
                .series()
                .iter()
                .any(|s| flight.series(s.channel).is_some_and(|s| s.has_values())),
        }
    }

    /// Decimals of the values shown
    fn precision(self, channel: Channel) -> usize {
        match self {
            Chart::Height | Chart::Speed => 1,
            // In percent, rather than from -1 to 1
            Chart::Battery | Chart::DistanceToHome | Chart::Sticks => 0,
            _ => channel.info().precision.into(),
        }
    }
}

/// A value as drawn: in the user's units, and the sticks in percent rather than from -1 to 1
fn shown(channel: Channel, units: Units, value: f64) -> f64 {
    let value = units.convert(channel.info().quantity, value);
    match channel {
        Channel::Stick(_) => value * 100.0,
        _ => value,
    }
}

/// What the charts share between frames
#[derive(Default)]
pub struct ChartsView {
    flight: Option<Arc<FlightLog>>,
    /// The levels of each drawn channel
    pyramids: Vec<(Channel, Pyramid)>,
    /// The lanes of the states
    lanes: Vec<Lane>,
    /// The time under the pointer, on any chart, last frame: every chart shows its values there
    hover: Option<f64>,
    /// The pointer was close enough to the playhead to grab it, last frame
    near_playhead: bool,
    /// The chart whose playhead is being dragged
    scrubbing: Option<Chart>,
    /// What the charts see this frame, shown from the next one
    next_hover: Option<f64>,
    next_near_playhead: bool,
}

impl ChartsView {
    fn pyramid(&self, channel: Channel) -> Option<&Pyramid> {
        self.pyramids
            .iter()
            .find(|(c, _)| *c == channel)
            .map(|(_, p)| p)
    }

    /// The levels of the flight's channels, built once per flight
    fn prepare(&mut self, flight: &Arc<FlightLog>) {
        if self.flight.as_ref().is_some_and(|f| Arc::ptr_eq(f, flight)) {
            return;
        }
        self.pyramids = Chart::LINES
            .iter()
            .flat_map(|chart| chart.series())
            .map(|s| s.channel)
            .filter_map(|channel| {
                let series = flight.series(channel).filter(|s| s.has_values())?;
                Some((channel, Pyramid::new(&flight.timeline, series)))
            })
            .collect();
        self.lanes = states::lanes(flight);
        self.flight = Some(flight.clone());
    }

    /// Once every panel is drawn: what the charts saw becomes what they show. A chart drawn
    /// before the hovered one learns the time a frame late, so a change asks for one more.
    pub fn end_frame(&mut self, ctx: &egui::Context) {
        if self.next_hover != self.hover || self.next_near_playhead != self.near_playhead {
            ctx.request_repaint();
        }
        // A drag ended while its chart wasn't drawn
        if !ctx.input(|i| i.pointer.primary_down()) {
            self.scrubbing = None;
        }
        self.hover = self.next_hover.take();
        self.near_playhead = std::mem::take(&mut self.next_near_playhead);
    }
}

pub fn ui(
    ui: &mut Ui,
    view: &mut ChartsView,
    session: &Session,
    units: Units,
    calls: &mut Vec<Call>,
    chart: Chart,
) {
    let Some(flight) = session.flight() else {
        return;
    };
    view.prepare(flight);
    let has_data = match chart {
        Chart::States => !view.lanes.is_empty(),
        _ => chart
            .series()
            .iter()
            .any(|s| view.pyramid(s.channel).is_some()),
    };
    if !has_data {
        let detail = format!("This log has no {}", lower_first(chart.title()));
        widgets::placeholder(ui, Icon::Chart, chart.title(), &detail);
        return;
    }

    let area = ui.max_rect();
    let start = flight.timeline.t.first().copied().unwrap_or(0.0);
    let end = flight.timeline.t.last().copied().unwrap_or(start);
    let playhead = session.playhead();
    let scrubbing = view.scrubbing.is_some();
    // The values shown: under the pointer, on any chart, else at the playhead
    let hover = view.hover.filter(|_| !scrubbing);
    let grab = view.near_playhead || scrubbing;
    // The vertical lines are known once the chart is drawn, but go under its curves: their place
    // is kept here, before them
    let lines = ui.painter().add(egui::Shape::Noop);

    ui.spacing_mut().item_spacing.y = 0.0;
    if chart != Chart::States {
        values(
            ui,
            chart,
            flight,
            units,
            hover.unwrap_or(playhead),
            hover,
            start,
        );
    }
    // One group per flight, so that a new flight starts unzoomed
    let group = Id::unique(("charts", Arc::as_ptr(flight)));
    let plot = Plot::new(("chart", chart, Arc::as_ptr(flight)))
        .height(ui.available_height())
        .link_axis(group, [true, false])
        .default_x_bounds(start, end)
        .allow_zoom([true, false])
        .allow_scroll([true, false])
        // Grabbing the playhead drags it rather than the time
        .allow_drag([!grab, false])
        .allow_boxed_zoom(false)
        .show_background(false)
        .show_crosshair(false)
        .grid_color(theme::line())
        .grid_spacing(egui::Rangef::new(14.0, 120.0))
        .custom_x_axes(vec![axis(AxisHints::new_x())
            .formatter(move |mark, _| signed_clock(mark.value - start))
            // Closer than the default, for charts side by side
            .label_spacing(egui::Rangef::new(40.0, 56.0))])
        .label_formatter(|_| None);
    let plot = if chart == Chart::States {
        // One lane per unit of the y axis, the first at the top, named on the axis
        let count = view.lanes.len();
        let names: Vec<&'static str> = view.lanes.iter().map(|lane| lane.name).collect();
        plot.default_y_bounds(0.0, count as f64)
            .show_grid([false, false])
            .y_grid_spacer(move |_| {
                (0..count)
                    .map(|i| GridMark {
                        value: states::lane_center(i, count),
                        step_size: 1.0,
                    })
                    .collect()
            })
            .custom_y_axes(vec![axis(AxisHints::new_y())
                // Names, larger than the numbers of the other axes
                .tick_label_font(theme::mono(11.5))
                .formatter(move |mark, _| {
                    states::lane_at(mark.value, count)
                        .and_then(|i| names.get(i))
                        .map_or_else(String::new, |name| (*name).to_owned())
                })
                .label_spacing(egui::Rangef::new(8.0, 10.0))
                .min_thickness(124.0)])
    } else {
        plot.auto_bounds([false, true])
            .custom_y_axes(vec![axis(AxisHints::new_y())
                .label_spacing(egui::Rangef::new(14.0, 20.0))
                .min_thickness(36.0)])
    };
    let response = plot.show(ui, |plot_ui| {
        let bounds = plot_ui.plot_bounds();
        let (from, to) = (bounds.min()[0], bounds.max()[0]);
        let width = plot_ui.response().rect.width();
        let max = (width * POINTS_PER_PIXEL).max(64.0) as usize;
        for line in chart.series().iter().filter(|s| s.drawn) {
            let channel = line.channel;
            let Some(pyramid) = view.pyramid(channel) else {
                continue;
            };
            let color = theme::hue(line.hue);
            let wraps = channel.info().wraps;
            for (part, mut points) in runs(pyramid.visible(from, to, max), wraps).enumerate() {
                for point in &mut points {
                    point[1] = shown(channel, units, point[1]);
                }
                plot_ui.line(
                    Line::new(channel.label(), PlotPoints::new(points))
                        .id(("line", channel.id(), part))
                        .color(color)
                        .width(1.5)
                        // The pyramid already thins the points: egui_plot's own bands draw
                        // steep segments thinner than flat ones
                        .allow_band(false)
                        .allow_hover(false),
                );
            }
        }
        if let Some(t) = hover {
            for line in chart.series().iter().filter(|s| s.drawn) {
                let channel = line.channel;
                let Some(value) = flight.value_at(channel, t).filter(|v| v.is_finite()) else {
                    continue;
                };
                plot_ui.points(
                    Points::new(channel.label(), vec![[t, shown(channel, units, value)]])
                        .id(("hover", channel.id()))
                        .color(theme::hue(line.hue))
                        .radius(3.5)
                        .allow_hover(false),
                );
            }
        }
    });
    let transform = response.transform;
    let frame = *transform.frame();
    let x_of = |t: f64| transform.position_from_point_x(t);
    let t_of = |x: f32| {
        transform
            .value_from_position(egui::pos2(x, frame.center().y))
            .x
    };

    // The pointer counts anywhere over the panel, values included, at the time under it
    let pointer = ui
        .ctx()
        .pointer_hover_pos()
        .filter(|p| frame.x_range().contains(p.x) && ui.rect_contains_pointer(area));
    let near_playhead = pointer.is_some_and(|p| (p.x - x_of(playhead)).abs() <= GRAB_DISTANCE);
    if let Some(p) = pointer {
        view.next_hover = Some(t_of(p.x));
    }
    view.next_near_playhead |= near_playhead;

    let mut seek = None;
    if response.response.clicked() {
        seek = response.response.interact_pointer_pos().map(|p| t_of(p.x));
    }
    // A press on the playhead drags it until the button is released, wherever the pointer goes
    if view.near_playhead && near_playhead && ui.input(|i| i.pointer.primary_pressed()) {
        view.scrubbing = Some(chart);
    }
    if view.scrubbing == Some(chart) {
        let (down, at) = ui.input(|i| (i.pointer.primary_down(), i.pointer.interact_pos()));
        match (down, at) {
            (true, Some(at)) => seek = Some(t_of(at.x)),
            _ => view.scrubbing = None,
        }
    }
    if scrubbing || near_playhead {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }

    // The pointer's line, and the playhead's over it
    let line = |x: f32, stroke: Stroke| {
        frame
            .x_range()
            .contains(x)
            .then(|| egui::Shape::vline(x, frame.y_range(), stroke))
    };
    let pointer_x = pointer.map(|p| p.x).or(hover.map(x_of));
    let width = if grab || near_playhead { 2.0 } else { 1.0 };
    let shapes: Vec<egui::Shape> = [
        pointer_x
            .filter(|_| !scrubbing)
            .and_then(|x| line(x, Stroke::new(1.0, theme::ink_4()))),
        line(x_of(playhead), Stroke::new(width, theme::ink())),
    ]
    .into_iter()
    .flatten()
    .collect();
    // The spans of the states go under the lines, their names over them
    let shapes = if chart == Chart::States {
        let mut all = states::fills(&view.lanes, &transform);
        all.extend(shapes);
        states::labels(&ui.painter().with_clip_rect(frame), &view.lanes, &transform);
        state_tooltip(
            &view.lanes,
            &response.response,
            pointer,
            &t_of,
            &transform,
            start,
        );
        all
    } else {
        shapes
    };
    ui.painter().set(lines, egui::Shape::Vec(shapes));

    if let Some(t) = seek {
        calls.push(Call::new(
            "playback_seek",
            json!({ "t": t.clamp(start, end) }),
        ));
    }
}

/// The value of each channel in its color at a time: the hovered one, shown after them, else the
/// playhead. The chart's name is on its tab.
fn values(
    ui: &mut Ui,
    chart: Chart,
    flight: &FlightLog,
    units: Units,
    t: f64,
    hover: Option<f64>,
    start: f64,
) {
    // A row of text, not of controls: as high as the text, right under the tab
    let previous = ui.spacing().interact_size.y;
    ui.spacing_mut().interact_size.y = VALUES_HEIGHT;
    ui.horizontal(|ui| {
        ui.set_height(VALUES_HEIGHT);
        ui.spacing_mut().item_spacing.x = 8.0;
        let several = chart.series().len() > 1;
        for line in chart.series() {
            let channel = line.channel;
            if !flight.series(channel).is_some_and(|s| s.has_values()) {
                continue;
            }
            let value = flight
                .value_at(channel, t)
                .filter(|v| v.is_finite())
                .map_or_else(
                    || "—".to_owned(),
                    |v| widgets::number(shown(channel, units, v), chart.precision(channel)),
                );
            // Degrees of an angle stick to the number; other units, °C included, after a space
            let unit = match units.unit(channel.info().quantity) {
                "°" => "°".to_owned(),
                "" => String::new(),
                unit => format!(" {unit}"),
            };
            let text = if several {
                format!("{} {value}{unit}", line.name)
            } else {
                format!("{value}{unit}")
            };
            ui.label(
                egui::RichText::new(text)
                    .font(theme::mono(11.0))
                    .color(theme::hue(line.hue)),
            );
        }
        if let Some(t) = hover {
            ui.label(
                egui::RichText::new(format!("at {}", signed_clock(t - start)))
                    .font(theme::mono(11.0))
                    .color(theme::ink_4()),
            );
        }
    });
    ui.spacing_mut().interact_size.y = previous;
}

/// The value under the pointer, with its times, on the lanes of the states
fn state_tooltip(
    lanes: &[Lane],
    response: &egui::Response,
    pointer: Option<egui::Pos2>,
    t_of: &dyn Fn(f32) -> f64,
    transform: &egui_plot::PlotTransform,
    start: f64,
) {
    let Some(p) = pointer.filter(|p| transform.frame().contains(*p)) else {
        return;
    };
    let y = transform.value_from_position(p).y;
    let Some(span) =
        states::lane_at(y, lanes.len()).and_then(|i| states::span_at(&lanes[i], t_of(p.x)))
    else {
        return;
    };
    let text = format!(
        "{}  {} – {}",
        span.label,
        signed_clock(span.from - start),
        signed_clock(span.to - start)
    );
    // At once and while the pointer moves, not after it rests as egui's tooltips do
    egui::Tooltip::for_widget(response).at_pointer().show(|ui| {
        // On one line: the tooltip keeps the width of the last text, which may be narrower
        let text = egui::RichText::new(text)
            .font(theme::mono(11.0))
            .color(theme::ink());
        ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend));
    });
}

/// A time from the start of the log, negative before it
fn signed_clock(seconds: f64) -> String {
    if seconds < -0.5 {
        format!("-{}", clock(-seconds))
    } else {
        clock(seconds)
    }
}

/// Tick labels small and quiet, in the mono font of the values
fn axis(hints: AxisHints<'_>) -> AxisHints<'_> {
    hints
        .tick_label_font(theme::mono(10.0))
        .tick_label_color(theme::ink_3())
}

/// A title in a sentence: its first letter in lower case, unless it is an acronym (GPS, RTK)
fn lower_first(title: &str) -> String {
    let mut chars = title.chars();
    match (chars.next(), chars.next()) {
        (Some(first), Some(second)) if !second.is_uppercase() => {
            first.to_lowercase().chain(title.chars().skip(1)).collect()
        }
        _ => title.to_owned(),
    }
}

/// The runs of known values, so that the line breaks where values are missing, and where an
/// angle that `wraps` goes round (from 359° to 0°)
fn runs(points: &[[f64; 2]], wraps: bool) -> impl Iterator<Item = Vec<[f64; 2]>> + '_ {
    points
        .split(|p| p[1].is_nan())
        .filter(|run| !run.is_empty())
        .flat_map(move |run| {
            run.chunk_by(move |a, b| !wraps || (b[1] - a[1]).abs() <= 180.0)
                .map(<[_]>::to_vec)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_break_at_gaps_and_where_angles_go_round() {
        let nan = f64::NAN;
        let points = [
            [0.0, 350.0],
            [1.0, 355.0],
            [2.0, 2.0],
            [3.0, nan],
            [4.0, 5.0],
        ];
        assert_eq!(runs(&points, true).count(), 3);
        assert_eq!(runs(&points, false).count(), 2);
    }

    #[test]
    fn titles_in_sentences_keep_acronyms() {
        assert_eq!(lower_first("Pitch, roll, yaw"), "pitch, roll, yaw");
        assert_eq!(lower_first("GPS"), "GPS");
        assert_eq!(lower_first("RTK precision"), "RTK precision");
    }

    #[test]
    fn every_line_chart_has_lines_and_an_id() {
        for chart in Chart::LINES {
            assert!(!chart.series().is_empty(), "{chart:?}");
        }
    }
}
