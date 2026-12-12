//! The charts, one per panel, which the user can tab, split and move. They share the time axis,
//! the pointer and the playhead: zooming one zooms them all, hovering one shows its time on all.
//! A click moves the playhead, a drag of the playhead line scrubs; the wheel and a drag elsewhere
//! zoom and pan the time, a double click shows it all. The charts open on a minute around the
//! playhead and, when it moves by playing or from outside them, follow it: it stays in the middle
//! and the lines move under it. The wheel widens or narrows the time they show. A click on a
//! line's name above a chart hides or shows that line.

use std::collections::BTreeSet;
use std::sync::Arc;

use egui::{Id, Stroke, Ui};
use egui_plot::{AxisHints, Line, Plot, PlotPoints, Points, Polygon};
use flight_model::{
    Angle, BatteryChannel, BatteryId, Channel, Direction, FlightLog, Link, Quantity, RtkChannel,
    Stick,
};
use flight_session::{Call, Session};
use serde_json::json;

use super::pyramid::Pyramid;
use super::states::{self, Lane};
use crate::ground::{self, Channels};
use crate::theme::{self, Hue};
use crate::timeline::clock;
use crate::ui::icons::Icon;
use crate::ui::widgets;
use crate::units::Units;

/// Points drawn per point of width at most: more adds nothing visible
const POINTS_PER_PIXEL: f32 = 3.0;
/// How close to the playhead, in points, the pointer grabs it
const GRAB_DISTANCE: f32 = 5.0;
/// The height of the row of values above a chart, and with the choice of a pack
const VALUES_HEIGHT: f32 = 14.0;
const PACK_CHOICE_HEIGHT: f32 = 20.0;
/// The time shown around the playhead, in seconds, until the wheel changes it
const FOLLOW_SPAN: f64 = 60.0;
/// How opaque the relief of the ground is under the height
const GROUND_FILL: f32 = 0.18;

/// A chart, and the panel showing it
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Chart {
    Height,
    Speed,
    Battery,
    /// The flight time left, and the time the flight back home needs
    FlightTime,
    DistanceToHome,
    Voltage,
    Current,
    Temperature,
    /// The cells of a pack, on aircraft with two: of the whole battery on the others
    Cells(u8),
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

/// A line of a chart: its channel, its color, its name beside the others and its pen. A value
/// that is not `drawn` is only shown above the chart: its scale would flatten the lines.
#[derive(Debug, Clone, Copy)]
struct Series {
    channel: Channel,
    hue: Hue,
    name: &'static str,
    drawn: bool,
    pen: Pen,
}

/// How a line is drawn: a total beside its packs thinner, the ground filled under it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pen {
    Solid,
    Thin,
    Ground,
}

const fn series(channel: Channel, hue: Hue, name: &'static str) -> Series {
    Series {
        channel,
        hue,
        name,
        drawn: true,
        pen: Pen::Solid,
    }
}

/// A battery channel, of the whole battery, moved to a pack
fn in_pack(channel: Channel, pack: u8) -> Channel {
    match channel {
        Channel::Battery(_, channel) => Channel::Battery(BatteryId::Pack(pack), channel),
        channel => channel,
    }
}

/// The colors of the packs, the same in every chart
const PACKS: [(u8, Hue, &str); 2] = [(1, Hue::Blue, "Battery 1"), (2, Hue::Orange, "Battery 2")];

/// The battery's line of each of two packs, in the pack's color
fn per_pack(series: &[Series]) -> Vec<Series> {
    series
        .iter()
        .flat_map(|s| {
            PACKS.map(|(pack, hue, name)| Series {
                channel: in_pack(s.channel, pack),
                hue,
                name,
                ..*s
            })
        })
        .collect()
}

const fn battery(channel: BatteryChannel) -> Channel {
    Channel::Battery(BatteryId::Total, channel)
}

const fn cell(cell: u8, hue: Hue, name: &'static str) -> Series {
    series(battery(BatteryChannel::CellVoltage(cell)), hue, name)
}

/// The height, above the ground too, and the ground under the aircraft as a relief under the
/// lines, at the same scale: the takeoff's ground at 0. The ground's lines come a moment after
/// the others, with its elevation tiles.
const HEIGHT: &[Series] = &[
    series(Channel::HeightAboveTakeoff, Hue::Blue, "Height"),
    series(ground::ABOVE_GROUND, Hue::Green, "AGL"),
    series(Channel::VisionHeight, Hue::Orange, "VPS"),
    Series {
        pen: Pen::Ground,
        ..series(ground::GROUND_HEIGHT, Hue::Gray, "Ground")
    },
];
const SPEED: &[Series] = &[
    series(Channel::HorizontalSpeed, Hue::Green, "H"),
    series(Channel::VerticalSpeed, Hue::Pink, "V"),
    series(Channel::WindSpeed, Hue::Teal, "Wind"),
];
/// The charge, then what the aircraft needs to return home and to land, thinner: the charge
/// left to fly is the way down to the first
const BATTERY: &[Series] = &[
    series(battery(BatteryChannel::ChargeLevel), Hue::Amber, "Charge"),
    Series {
        pen: Pen::Thin,
        ..series(battery(BatteryChannel::ReturnCharge), Hue::Purple, "Return")
    },
    Series {
        pen: Pen::Thin,
        ..series(battery(BatteryChannel::LandCharge), Hue::Pink, "Land")
    },
];
const FLIGHT_TIME: &[Series] = &[
    series(battery(BatteryChannel::FlightTimeLeft), Hue::Green, "Left"),
    series(battery(BatteryChannel::ReturnTime), Hue::Purple, "Return"),
];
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
/// Meters the obstacles chart shows up to, the sensors reporting far more when they see nothing;
/// and within which an obstacle is near, then close: the amber and the red zones under its lines
const OBSTACLES_SHOWN: f64 = 15.0;
const OBSTACLES_ZONES: [(f64, f64, bool); 2] = [(0.0, 4.0, true), (4.0, 10.0, false)];

const OBSTACLES: &[Series] = &[
    series(Channel::Obstacle(Direction::Front), Hue::Blue, "Front"),
    series(Channel::Obstacle(Direction::Back), Hue::Green, "Back"),
    series(Channel::Obstacle(Direction::Left), Hue::Amber, "Left"),
    series(Channel::Obstacle(Direction::Right), Hue::Pink, "Right"),
    series(Channel::Obstacle(Direction::Up), Hue::Purple, "Up"),
    series(Channel::Obstacle(Direction::Down), Hue::Teal, "Down"),
];

impl Chart {
    /// The charts drawn as lines, every one but the states
    const LINES: [Chart; 16] = [
        Chart::Height,
        Chart::Speed,
        Chart::Battery,
        Chart::FlightTime,
        Chart::DistanceToHome,
        Chart::Voltage,
        Chart::Current,
        Chart::Temperature,
        Chart::Cells(1),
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
            Chart::Battery => "Charge",
            Chart::FlightTime => "Flight time left",
            Chart::DistanceToHome => "Distance to home",
            Chart::Voltage => "Voltage",
            Chart::Current => "Current",
            Chart::Temperature => "Temperature",
            Chart::Cells(_) => "Cell voltages",
            // Apart from the attitude instrument
            Chart::Attitude => "Pitch, roll, yaw",
            Chart::Gimbal => "Gimbal",
            // Apart from the sticks instrument
            Chart::Sticks => "Stick inputs",
            Chart::Signal => "Radio link",
            Chart::Gps => "GPS",
            Chart::Rtk => "RTK precision",
            Chart::Obstacles => "Obstacles",
            Chart::States => "Flight states",
        }
    }

    /// The id its panel is saved by, after `chart_`
    pub fn id(self) -> &'static str {
        match self {
            Chart::Height => "height",
            Chart::Speed => "speed",
            Chart::Battery => "battery",
            Chart::FlightTime => "flight_time",
            Chart::DistanceToHome => "distance_to_home",
            Chart::Voltage => "voltage",
            Chart::Current => "current",
            Chart::Temperature => "temperature",
            Chart::Cells(2) => "cells_2",
            Chart::Cells(_) => "cells",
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

    /// The lines drawn, on a flight with `two_packs` of batteries or one
    fn series(self, two_packs: bool) -> Vec<Series> {
        if two_packs {
            match self {
                // The total, which the pilot's app shows, thinner than its packs
                Chart::Battery => {
                    let total = Series {
                        name: "Total",
                        hue: Hue::Gray,
                        pen: Pen::Thin,
                        ..BATTERY[0]
                    };
                    // What it needs is the aircraft's, not a pack's
                    return std::iter::once(total)
                        .chain(per_pack(&BATTERY[..1]))
                        .chain(BATTERY[1..].iter().copied())
                        .collect();
                }
                Chart::Voltage | Chart::Current | Chart::Temperature => {
                    return per_pack(self.series(false).as_slice());
                }
                // The deviation of the whole battery means nothing for a pack
                Chart::Cells(pack) => {
                    return CELLS
                        .iter()
                        .filter(|s| s.drawn)
                        .map(|s| Series {
                            channel: in_pack(s.channel, pack),
                            ..*s
                        })
                        .collect();
                }
                _ => {}
            }
        }
        let series: &[Series] = match self {
            Chart::Height => HEIGHT,
            Chart::Speed => SPEED,
            Chart::Battery => BATTERY,
            Chart::FlightTime => FLIGHT_TIME,
            Chart::DistanceToHome => DISTANCE,
            Chart::Voltage => VOLTAGE,
            Chart::Current => CURRENT,
            Chart::Temperature => TEMPERATURE,
            Chart::Cells(_) => CELLS,
            Chart::Attitude => ATTITUDE,
            Chart::Gimbal => GIMBAL,
            Chart::Sticks => STICKS,
            Chart::Signal => SIGNAL,
            Chart::Gps => GPS,
            Chart::Rtk => RTK,
            Chart::Obstacles => OBSTACLES,
            Chart::States => &[],
        };
        series.to_vec()
    }

    /// Whether the flight has something to draw in it
    pub fn has_data(self, flight: &FlightLog) -> bool {
        match self {
            Chart::States => !states::lanes(flight).is_empty(),
            _ => self
                .series(two_packs(flight))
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

/// Seconds as minutes and seconds
fn minutes(seconds: f64) -> String {
    let seconds = seconds.max(0.0).round() as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Whether the battery is two packs, whose lines are drawn apart
fn two_packs(flight: &FlightLog) -> bool {
    flight.meta.batteries.len() > 1
}

/// A value as drawn: in the user's units, and the sticks in percent rather than from -1 to 1
fn shown(channel: Channel, units: Units, value: f64) -> f64 {
    let value = units.convert(channel.info().quantity, value);
    match channel {
        Channel::Stick(_) => value * 100.0,
        _ => value,
    }
}

/// The key of a line of a chart among the hidden ones: the chart's id and the channel's
fn line_key(chart: Chart, channel: Channel) -> String {
    format!("{}/{}", chart.id(), channel.id())
}

/// What the charts share between frames
#[derive(Default)]
pub struct ChartsView {
    /// The lines the user hid, by [`line_key`]: kept in the viewer's state
    pub hidden: BTreeSet<String>,
    /// The hidden lines changed this frame
    hidden_changed: bool,
    flight: Option<Arc<FlightLog>>,
    /// The ground's channels whose levels are among them, once known
    ground: Option<Arc<FlightLog>>,
    /// The levels of each drawn channel
    pyramids: Vec<(Channel, Pyramid)>,
    /// The lanes of the states
    lanes: Vec<Lane>,
    /// The top of the lanes shown that their scroll bar asks for, from the next frame on
    lanes_top: Option<f64>,
    /// The time under the pointer, on any chart, last frame: every chart shows its values there
    hover: Option<f64>,
    /// The pointer was close enough to the playhead to grab it, last frame
    near_playhead: bool,
    /// The chart whose playhead is being dragged
    scrubbing: Option<Chart>,
    /// What the charts see this frame, shown from the next one
    next_hover: Option<f64>,
    next_near_playhead: bool,
    /// The time shown around the playhead when following it, in seconds
    span: f64,
    /// The playhead and the time shown, last frame: what moved since
    playhead: Option<f64>,
    width: Option<f64>,
    /// Where the charts last sent the playhead: they don't follow a move of their own
    seeked: Option<f64>,
    /// What the charts see this frame, kept for the next one
    next_playhead: Option<f64>,
    next_width: Option<f64>,
}

impl ChartsView {
    fn pyramid(&self, channel: Channel) -> Option<&Pyramid> {
        self.pyramids
            .iter()
            .find(|(c, _)| *c == channel)
            .map(|(_, p)| p)
    }

    /// The levels of the flight's channels, built once per flight, and of its ground's once
    /// they come
    fn prepare(&mut self, flight: &Arc<FlightLog>, ground: Option<&Arc<FlightLog>>) {
        self.prepare_flight(flight);
        let same = match (ground, &self.ground) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.pyramids
            .retain(|(channel, _)| !ground::is_ground(*channel));
        if let Some(ground) = ground {
            for channel in [ground::GROUND_HEIGHT, ground::ABOVE_GROUND] {
                if let Some(series) = ground.series(channel).filter(|s| s.has_values()) {
                    let pyramid = Pyramid::new(&ground.timeline, series);
                    self.pyramids.push((channel, pyramid));
                }
            }
        }
        self.ground = ground.cloned();
    }

    fn prepare_flight(&mut self, flight: &Arc<FlightLog>) {
        if self.flight.as_ref().is_some_and(|f| Arc::ptr_eq(f, flight)) {
            return;
        }
        self.ground = None;
        let two = two_packs(flight);
        self.pyramids = Chart::LINES
            .iter()
            .chain(&[Chart::Cells(2)])
            .flat_map(|chart| chart.series(two))
            .map(|s| s.channel)
            .filter_map(|channel| {
                let series = flight.series(channel).filter(|s| s.has_values())?;
                Some((channel, Pyramid::new(&flight.timeline, series)))
            })
            .collect();
        self.lanes = states::lanes(flight);
        self.span = FOLLOW_SPAN;
        self.playhead = None;
        self.width = None;
        self.seeked = None;
        self.flight = Some(flight.clone());
    }

    /// The charts with these lines hidden, by [`line_key`]
    pub fn with_hidden(hidden: BTreeSet<String>) -> Self {
        ChartsView {
            hidden,
            ..ChartsView::default()
        }
    }

    /// Whether the user hid or showed a line since last asked
    pub fn take_hidden_changed(&mut self) -> bool {
        std::mem::take(&mut self.hidden_changed)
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
        if let Some(playhead) = self.next_playhead.take() {
            self.playhead = Some(playhead);
        }
        if let Some(width) = self.next_width.take() {
            self.width = Some(width);
        }
        self.hover = self.next_hover.take();
        self.near_playhead = std::mem::take(&mut self.next_near_playhead);
    }
}

#[profiling::function]
pub fn ui(
    ui: &mut Ui,
    view: &mut ChartsView,
    session: &Session,
    ground: Option<&Arc<FlightLog>>,
    units: Units,
    calls: &mut Vec<Call>,
    pane: &mut Chart,
) {
    let Some(flight) = session.flight() else {
        return;
    };
    let chart = *pane;
    view.prepare(flight, ground);
    let channels = Channels {
        flight,
        ground: ground.map(|g| &**g),
    };
    let two_packs = two_packs(flight);
    let mut series = chart.series(two_packs);
    // The lines the user hid are only named above the chart, struck through
    let hidden: Vec<bool> = series
        .iter()
        .map(|s| s.drawn && view.hidden.contains(&line_key(chart, s.channel)))
        .collect();
    let has_data = match chart {
        Chart::States => !view.lanes.is_empty(),
        _ => series.iter().any(|s| view.pyramid(s.channel).is_some()),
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
    // The time shown follows the playhead when it plays or moves from elsewhere, and from the
    // first frame, so that playing keeps the scale: not when the charts move it, under the pointer
    let duration = (end - start).max(f64::EPSILON);
    let moved = view.playhead.is_none_or(|p| p != playhead)
        && !view.seeked.is_some_and(|t| (t - playhead).abs() < 1e-9);
    let follow = (session.is_playing() || moved) && !scrubbing;
    view.next_playhead = Some(playhead);
    let window = follow.then(|| following(playhead, view.span.min(duration), start, end));
    // The vertical lines are known once the chart is drawn, but go under its curves: their place
    // is kept here, before them
    let lines = ui.painter().add(egui::Shape::Noop);

    ui.spacing_mut().item_spacing.y = 0.0;
    if chart != Chart::States {
        let pack = match chart {
            Chart::Cells(pack) if two_packs => Some(pack),
            _ => None,
        };
        let (chosen, toggled) = values(
            ui,
            chart,
            &series,
            &hidden,
            channels,
            units,
            hover.unwrap_or(playhead),
            pack,
        );
        if let Some(pack) = chosen {
            *pane = Chart::Cells(pack);
        }
        if let Some(channel) = toggled {
            let key = line_key(chart, channel);
            if !view.hidden.remove(&key) {
                view.hidden.insert(key);
            }
            view.hidden_changed = true;
        }
    }
    for (line, hidden) in series.iter_mut().zip(&hidden) {
        line.drawn &= !hidden;
    }
    // One group per flight, so that a new flight starts unzoomed
    let group = Id::unique(("charts", Arc::as_ptr(flight)));
    let plot = Plot::new(("chart", chart, Arc::as_ptr(flight)))
        .height(ui.available_height())
        .link_axis(group, [true, false])
        .default_x_bounds(start, end)
        .allow_zoom([true, false])
        // Following, the time is the playhead's to move
        .allow_scroll([!follow, false])
        // Grabbing the playhead drags it rather than the time
        .allow_drag([!grab && !follow, false])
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
        // One lane per unit of the y axis, the first at the top, named above its bar: no axis
        // on the left, the bars take the whole width
        let count = view.lanes.len();
        plot.default_y_bounds(0.0, count as f64)
            .show_grid([false, false])
            .show_axes([true, false])
    } else if chart == Chart::FlightTime {
        // From none to the most of the whole flight, a minute over it: not only what the time
        // shown has, so that the scale holds still as it moves; in minutes and seconds, a line
        // every minute or five as the time shown grows
        let most = FLIGHT_TIME
            .iter()
            .filter_map(|line| flight.series(line.channel))
            .flat_map(|series| series.iter().filter(|v| v.is_finite()))
            .fold(0.0_f64, f64::max);
        let top = ((most / 60.0).floor() + 1.0) * 60.0;
        plot.auto_bounds([false, false])
            .default_y_bounds(0.0, top)
            .y_grid_spacer(egui_plot::uniform_grid_spacer(|input| {
                let span = input.bounds.1 - input.bounds.0;
                if span > 1200.0 {
                    [60.0, 300.0, 900.0]
                } else if span > 300.0 {
                    [30.0, 60.0, 300.0]
                } else {
                    [10.0, 30.0, 60.0]
                }
            }))
            .custom_y_axes(vec![axis(AxisHints::new_y())
                .formatter(|mark, _| minutes(mark.value))
                .label_spacing(egui::Rangef::new(14.0, 20.0))
                .min_thickness(36.0)])
    } else if chart == Chart::Battery {
        plot.auto_bounds([false, false])
            .default_y_bounds(0.0, 100.0)
            .custom_y_axes(vec![axis(AxisHints::new_y())
                .label_spacing(egui::Rangef::new(14.0, 20.0))
                .min_thickness(36.0)])
    } else if chart == Chart::Obstacles {
        let length = |meters| units.convert(Quantity::Length, meters);
        plot.auto_bounds([false, false])
            .default_y_bounds(0.0, length(OBSTACLES_SHOWN))
            .custom_y_axes(vec![axis(AxisHints::new_y())
                .label_spacing(egui::Rangef::new(14.0, 20.0))
                .min_thickness(36.0)])
    } else {
        plot.auto_bounds([false, true])
            .custom_y_axes(vec![axis(AxisHints::new_y())
                .label_spacing(egui::Rangef::new(14.0, 20.0))
                .min_thickness(36.0)])
    };
    let lane_count = view.lanes.len();
    let lanes_top = view.lanes_top.take();
    let response = plot.show(ui, |plot_ui| {
        if let Some((from, to)) = window {
            plot_ui.set_plot_bounds_x(from..=to);
        }
        if chart == Chart::States {
            // As many lanes as fit at their least height, from the first one at first, scrolled
            // up and down here rather than by the plot: it would move them past the first or
            // the last before they are held back, and they would shake there
            let height = plot_ui.transform().frame().height();
            let shown = states::lanes_shown(height, lane_count);
            // Over the lanes or their scroll bar, which is over them
            let scroll = if plot_ui.response().contains_pointer() {
                plot_ui.ctx().input(|i| i.smooth_scroll_delta.y)
            } else {
                0.0
            };
            let top = lanes_top.unwrap_or(plot_ui.plot_bounds().max()[1])
                + f64::from(scroll / height.max(1.0)) * shown;
            // From the first lane, which stays at the top when they all fit
            let count = lane_count as f64;
            let top = top.clamp(shown.min(count), count);
            plot_ui.set_plot_bounds_y(top - shown..=top);
        }
        let bounds = plot_ui.plot_bounds();
        let (from, to) = (bounds.min()[0], bounds.max()[0]);
        let width = plot_ui.response().rect.width();
        let max = (width * POINTS_PER_PIXEL).max(64.0) as usize;
        if chart == Chart::Battery {
            // Under the critical warning red, under the low one amber, as the pilot set them
            let set = |channel| {
                flight
                    .series(battery(channel))?
                    .iter()
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .last()
            };
            let critical = set(BatteryChannel::CriticalWarning);
            let low = set(BatteryChannel::LowWarning);
            let zones = [
                critical.map(|c| (0.0, c, theme::error())),
                low.map(|l| (critical.unwrap_or(0.0), l, theme::warning())),
            ];
            for (low, high, color) in zones.into_iter().flatten() {
                plot_ui.polygon(
                    Polygon::new(
                        "warning",
                        PlotPoints::new(vec![[from, low], [to, low], [to, high], [from, high]]),
                    )
                    .id(("warning", low.to_bits()))
                    .fill_color(color.gamma_multiply(0.1))
                    .stroke(egui::Stroke::NONE)
                    .allow_hover(false),
                );
            }
        }
        if chart == Chart::Obstacles {
            // The near and close zones, faint, under the lines
            for (low, high, close) in OBSTACLES_ZONES {
                let color = if close {
                    theme::error()
                } else {
                    theme::warning()
                };
                let (low, high) = (
                    units.convert(Quantity::Length, low),
                    units.convert(Quantity::Length, high),
                );
                plot_ui.polygon(
                    Polygon::new(
                        "zone",
                        PlotPoints::new(vec![[from, low], [to, low], [to, high], [from, high]]),
                    )
                    .id(("zone", low.to_bits()))
                    .fill_color(color.gamma_multiply(0.1))
                    .stroke(egui::Stroke::NONE)
                    .allow_hover(false),
                );
            }
        }
        // The ground under the lines, filled down to the bottom of the chart: its scale holds
        // the ground's lowest, so that nothing is under it
        let bottom = bounds.min()[1] as f32;
        let ground_first = series
            .iter()
            .filter(|s| s.pen == Pen::Ground)
            .chain(series.iter().filter(|s| s.pen != Pen::Ground));
        for line in ground_first.filter(|s| s.drawn) {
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
                let width = match line.pen {
                    Pen::Solid => 1.5,
                    Pen::Thin | Pen::Ground => 1.0,
                };
                let mut drawn = Line::new(channel.label(), PlotPoints::new(points))
                    .id(("line", channel.id(), part))
                    .color(color)
                    .width(width)
                    // The pyramid already thins the points: egui_plot's own bands draw
                    // steep segments thinner than flat ones
                    .allow_band(false)
                    .allow_hover(false);
                if line.pen == Pen::Ground {
                    drawn = drawn.fill(bottom).fill_alpha(GROUND_FILL);
                }
                plot_ui.line(drawn);
            }
        }
        if let Some(t) = hover {
            for line in series.iter().filter(|s| s.drawn) {
                let channel = line.channel;
                let Some(value) = channels.value_at(channel, t).filter(|v| v.is_finite()) else {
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
    // The wheel zooms the time shown, a double click shows it all: the width the charts follow
    // the playhead with from then on
    let width = transform.bounds().width();
    let expected = if follow {
        Some(view.span.min(duration))
    } else {
        view.width
    };
    if follow && response.response.double_clicked() {
        view.span = duration;
    } else if expected.is_some_and(|w| (w - width).abs() > 1e-6 * duration) {
        view.span = width.clamp(1.0, duration);
    }
    view.next_width = Some(width);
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
    if chart == Chart::States {
        let over = response.response.contains_pointer();
        let scrolling = over && ui.input(|i| i.smooth_scroll_delta.y != 0.0);
        let id = response.response.id.with("lanes_scroll");
        view.lanes_top = states::scroll_bar(ui, id, &transform, lane_count, over, scrolling);
    }

    if let Some(t) = seek {
        let t = t.clamp(start, end);
        view.seeked = Some(t);
        calls.push(Call::new("playback_seek", json!({ "t": t })));
    }
}

/// The time shown around the `playhead` while it plays: `span` long with the playhead in the
/// middle, but never past the ends of the flight
fn following(playhead: f64, span: f64, start: f64, end: f64) -> (f64, f64) {
    let from = (playhead - span / 2.0).clamp(start, (end - span).max(start));
    (from, from + span)
}

/// The value of each channel in its color at a time: the hovered one, else the playhead. The chart's name is on its tab. With the `pack` shown, the choice of the other,
/// returned once made. With several lines drawn, a click on one's name hides or shows it: the
/// channel clicked, returned. A hidden line keeps its value, struck through; the last line drawn
/// can't be hidden.
#[expect(clippy::too_many_arguments, reason = "the parts of one row")]
fn values(
    ui: &mut Ui,
    chart: Chart,
    series: &[Series],
    hidden: &[bool],
    channels: Channels,
    units: Units,
    t: f64,
    pack: Option<u8>,
) -> (Option<u8>, Option<Channel>) {
    let mut chosen = None;
    let mut toggled = None;
    let has_values = |channel| channels.series(channel).is_some_and(|s| s.has_values());
    // The lines that can be hidden: drawn, with values, more than one
    let drawn = series
        .iter()
        .filter(|s| s.drawn && has_values(s.channel))
        .count();
    let visible = series
        .iter()
        .zip(hidden)
        .filter(|(s, hidden)| s.drawn && !**hidden && has_values(s.channel))
        .count();
    // A row of text, not of controls: as high as the text, right under the tab
    let previous = ui.spacing().interact_size.y;
    // Higher with the choice of the pack, a control
    let height = if pack.is_some() {
        PACK_CHOICE_HEIGHT
    } else {
        VALUES_HEIGHT
    };
    ui.spacing_mut().interact_size.y = height;
    ui.horizontal(|ui| {
        ui.set_height(height);
        ui.spacing_mut().item_spacing.x = 8.0;
        if let Some(pack) = pack {
            chosen = pack_choice(ui, pack);
            // Apart from the values, which belong to the pack chosen
            ui.add_space(8.0);
        }
        let several = series.len() > 1;
        for (line, &hidden) in series.iter().zip(hidden) {
            let channel = line.channel;
            if !has_values(channel) {
                continue;
            }
            let toggles = line.drawn && drawn > 1;
            let duration = channel.info().quantity == Quantity::Duration;
            let value = channels
                .value_at(channel, t)
                .filter(|v| v.is_finite())
                .map_or_else(
                    || "—".to_owned(),
                    |v| {
                        if duration {
                            minutes(v)
                        } else {
                            widgets::number(shown(channel, units, v), chart.precision(channel))
                        }
                    },
                );
            // Degrees of an angle stick to the number; other units, °C included, after a space;
            // durations in minutes and seconds, without one
            let unit = match units.unit(channel.info().quantity) {
                _ if duration => String::new(),
                "°" => "°".to_owned(),
                "" => String::new(),
                unit => format!(" {unit}"),
            };
            let text = if several {
                format!("{} {value}{unit}", line.name)
            } else {
                format!("{value}{unit}")
            };
            let mut label = egui::RichText::new(text)
                .font(theme::mono(11.0))
                .color(theme::hue(line.hue));
            if hidden {
                label = label.strikethrough();
            }
            // A hidden line can always come back; the last one shown stays
            if hidden || (toggles && visible > 1) {
                let verb = if hidden { "Show" } else { "Hide" };
                let response = ui
                    .add(egui::Label::new(label).sense(egui::Sense::click()))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!("{verb} {}", line.name));
                if response.clicked() {
                    toggled = Some(channel);
                }
            } else {
                ui.label(label);
            }
        }
    });
    ui.spacing_mut().interact_size.y = previous;
    (chosen, toggled)
}

/// The choice of the pack whose cells are drawn. Returns the other once chosen.
fn pack_choice(ui: &mut Ui, shown: u8) -> Option<u8> {
    let names = PACKS.map(|(_, _, name)| name);
    let selected = PACKS
        .iter()
        .position(|(pack, ..)| *pack == shown)
        .unwrap_or(0);
    widgets::segmented_sized(ui, &names, selected, 11.0, PACK_CHOICE_HEIGHT)
        .map(|index| PACKS[index].0)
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
    fn following_keeps_the_playhead_in_the_middle_but_the_flight_in_view() {
        assert_eq!(following(100.0, 60.0, 0.0, 600.0), (70.0, 130.0));
        assert_eq!(following(10.0, 60.0, 0.0, 600.0), (0.0, 60.0));
        assert_eq!(following(590.0, 60.0, 0.0, 600.0), (540.0, 600.0));
        assert_eq!(following(20.0, 60.0, 0.0, 40.0), (0.0, 60.0));
    }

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
            assert!(!chart.series(false).is_empty(), "{chart:?}");
            assert!(!chart.series(true).is_empty(), "{chart:?}");
        }
    }

    #[test]
    fn two_packs_draw_a_line_each() {
        let pack = |series: &[Series], pack| {
            series
                .iter()
                .filter(
                    |s| matches!(s.channel, Channel::Battery(BatteryId::Pack(p), _) if p == pack),
                )
                .count()
        };
        let voltage = Chart::Voltage.series(true);
        assert_eq!((pack(&voltage, 1), pack(&voltage, 2)), (1, 1));
        // The total, a line per pack, then the charges to return and to land, the aircraft's
        let battery = Chart::Battery.series(true);
        assert_eq!(
            (battery.len(), pack(&battery, 1), pack(&battery, 2)),
            (5, 1, 1)
        );
        let cells = Chart::Cells(2).series(true);
        assert!(cells.len() > 1 && pack(&cells, 2) == cells.len());
        assert_eq!(pack(&Chart::Voltage.series(false), 1), 0);
    }

    #[test]
    fn the_cells_of_each_pack_are_saved_apart() {
        assert_eq!(Chart::Cells(1).id(), "cells");
        assert_eq!(Chart::Cells(2).id(), "cells_2");
    }
}
