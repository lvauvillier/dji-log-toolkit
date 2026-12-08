//! The flight at the playhead over the map, as a pilot's screen shows it: a status bar at the top
//! (flight mode, satellites, links, battery), a bar of the flight's values at the bottom
//! (height, distance, speeds), beside the attitude, and the gimbal's pitch down the right side.
//! Each can be switched off in the layers' panel.

use std::ops::RangeInclusive;
use std::sync::Arc;

use egui::{vec2, Color32, CornerRadius, Galley, Painter, Pos2, Rect, Stroke, Ui, Vec2};
use flight_model::{Angle, BatteryChannel, BatteryId, Channel, FlightLog, Link};

use crate::theme;
use crate::ui::widgets;
use crate::units::Units;

/// The room inside a plate, and between two parts of a line
const PAD: f32 = 8.0;
const PART_GAP: f32 = 14.0;
/// Between a label and its value
const LABEL_GAP: f32 = 5.0;

/// A piece of a line, painted left to right on its middle
enum Piece {
    Text(Arc<Galley>),
    /// Room before the next piece
    Gap(f32),
    /// Bars rising left to right, `lit` of `count`
    Bars {
        lit: usize,
        count: usize,
        color: Color32,
    },
    Dot(Color32),
    /// A battery: its outline filled to `level`, from 0 to 1
    Gauge {
        level: f32,
        color: Color32,
    },
}

impl Piece {
    fn size(&self) -> Vec2 {
        match self {
            Piece::Text(galley) => galley.size(),
            Piece::Gap(width) => vec2(*width, 0.0),
            Piece::Bars { count, .. } => vec2(*count as f32 * 4.0 - 1.5, 11.0),
            Piece::Dot(_) => vec2(8.0, 8.0),
            Piece::Gauge { .. } => vec2(24.0, 11.0),
        }
    }

    fn paint(&self, painter: &Painter, left: f32, middle: f32) {
        let size = self.size();
        let rect = Rect::from_min_size(Pos2::new(left, middle - size.y / 2.0), size);
        match self {
            Piece::Text(galley) => {
                painter.galley(rect.min, galley.clone(), theme::ink());
            }
            Piece::Gap(_) => {}
            Piece::Bars { lit, count, color } => {
                for i in 0..*count {
                    let height =
                        4.0 + (rect.height() - 4.0) * i as f32 / (*count - 1).max(1) as f32;
                    let x = rect.left() + i as f32 * 4.0;
                    let bar = Rect::from_min_max(
                        Pos2::new(x, rect.bottom() - height),
                        Pos2::new(x + 2.5, rect.bottom()),
                    );
                    let fill = if i < *lit { *color } else { theme::ink_4() };
                    painter.rect_filled(bar, 0.5, fill);
                }
            }
            Piece::Dot(color) => {
                painter.circle_filled(rect.center(), 3.5, *color);
            }
            Piece::Gauge { level, color } => {
                let body = Rect::from_min_size(rect.min, vec2(rect.width() - 2.5, rect.height()));
                painter.rect_stroke(
                    body,
                    CornerRadius::same(2),
                    Stroke::new(1.0, theme::ink_3()),
                    egui::StrokeKind::Inside,
                );
                let tip = Rect::from_center_size(
                    Pos2::new(body.right() + 1.0, body.center().y),
                    vec2(2.0, 4.0),
                );
                painter.rect_filled(tip, 0.5, theme::ink_3());
                let inner = body.shrink(2.0);
                let filled = Rect::from_min_size(
                    inner.min,
                    vec2(inner.width() * level.clamp(0.0, 1.0), inner.height()),
                );
                painter.rect_filled(filled, 1.0, *color);
            }
        }
    }
}

/// Pieces side by side
#[derive(Default)]
struct Line(Vec<Piece>);

impl Line {
    fn width(&self) -> f32 {
        self.0.iter().map(|p| p.size().x).sum()
    }

    fn paint(&self, painter: &Painter, left: f32, middle: f32) {
        let mut x = left;
        for piece in &self.0 {
            piece.paint(painter, x, middle);
            x += piece.size().x;
        }
    }

    fn push(&mut self, piece: Piece) -> &mut Self {
        self.0.push(piece);
        self
    }

    /// A name in small capitals, then room before its value
    fn label(&mut self, painter: &Painter, text: &str) -> &mut Self {
        let job = widgets::caps(text, theme::mono(10.0), theme::ink_3());
        self.push(Piece::Text(painter.layout_job(job)))
            .push(Piece::Gap(LABEL_GAP))
    }

    fn text(
        &mut self,
        painter: &Painter,
        text: &str,
        font: egui::FontId,
        color: Color32,
    ) -> &mut Self {
        self.push(Piece::Text(painter.layout_no_wrap(
            text.to_owned(),
            font,
            color,
        )))
    }

    /// A number in `size`, its unit smaller after it: a dash alone when missing. Right-aligned in
    /// the room of `widest`, so that the line keeps its width while the number changes.
    fn value(
        &mut self,
        painter: &Painter,
        value: Option<(String, &str)>,
        widest: Option<&str>,
        size: f32,
    ) -> &mut Self {
        let font = theme::mono(size);
        let (number, color) = match &value {
            Some((number, _)) => (number.as_str(), theme::ink()),
            None => ("—", theme::ink_3()),
        };
        let shown = written(painter, number, &font, color);
        let room = widest.map_or(0.0, |widest| {
            written(painter, widest, &font, color)
                .iter()
                .map(|p| p.size().x)
                .sum()
        });
        let width: f32 = shown.iter().map(|p| p.size().x).sum();
        if room > width {
            self.push(Piece::Gap(room - width));
        }
        self.0.extend(shown);
        if let Some((_, unit)) = value.filter(|(_, unit)| !unit.is_empty()) {
            self.push(Piece::Gap(2.0))
                .text(painter, unit, theme::mono(11.0), theme::ink_3());
        }
        self
    }
}

/// A number as pieces: a leading arrow a little apart from its digits
fn written(painter: &Painter, number: &str, font: &egui::FontId, color: Color32) -> Vec<Piece> {
    let layout =
        |text: &str| Piece::Text(painter.layout_no_wrap(text.to_owned(), font.clone(), color));
    match number.strip_prefix(['↑', '↓']) {
        Some(digits) => vec![
            layout(&number[..number.len() - digits.len()]),
            Piece::Gap(2.5),
            layout(digits),
        ],
        None => vec![layout(number)],
    }
}

/// The plate under an overlay, as the map's controls
fn plate(painter: &Painter, rect: Rect) {
    painter.rect(
        rect,
        CornerRadius::same(theme::CONTROL_RADIUS + 3),
        theme::overlay(),
        Stroke::new(1.0, theme::line()),
        egui::StrokeKind::Inside,
    );
}

/// A value at `t` in the user's units, with its precision
fn reading(
    flight: &FlightLog,
    channel: Channel,
    t: f64,
    units: Units,
    precision: usize,
) -> Option<(String, &'static str)> {
    let value = flight.value_at(channel, t).filter(|v| v.is_finite())?;
    let quantity = channel.info().quantity;
    Some((
        widgets::number(units.convert(quantity, value), precision),
        units.unit(quantity),
    ))
}

/// The widest a channel's value is written over the whole flight, in the user's units with its
/// precision: its lowest or its highest, without its sign when `unsigned`
fn widest(
    flight: &FlightLog,
    channel: Channel,
    units: Units,
    precision: usize,
    unsigned: bool,
) -> Option<String> {
    let series = flight.series(channel)?;
    let (lo, hi) =
        series
            .iter()
            .filter(|v| v.is_finite())
            .fold(None, |range: Option<(f64, f64)>, v| {
                Some(range.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))))
            })?;
    let quantity = channel.info().quantity;
    let written = |v: f64| {
        let v = units.convert(quantity, v);
        widgets::number(if unsigned { v.abs() } else { v }, precision)
    };
    let (lo, hi) = (written(lo), written(hi));
    Some(if lo.chars().count() > hi.chars().count() {
        lo
    } else {
        hi
    })
}

fn value(flight: &FlightLog, channel: Channel, t: f64) -> Option<f64> {
    flight.value_at(channel, t).filter(|v| v.is_finite())
}

/// The status bar in the top-left corner, at most `max_width` wide: the parts that don't fit
/// leave from the end. Returns its rectangle.
pub(super) fn status(
    ui: &Ui,
    flight: &FlightLog,
    t: f64,
    at: Pos2,
    max_width: f32,
) -> Option<Rect> {
    let painter = ui.painter();
    let mut parts: Vec<Line> = Vec::new();
    if let Some(mode) = flight.state_at(Channel::FlightMode, t) {
        let mut line = Line::default();
        let color = theme::state_color(Channel::FlightMode, mode).unwrap_or(theme::ink_3());
        line.push(Piece::Dot(color)).push(Piece::Gap(5.0)).text(
            painter,
            &mode.label,
            theme::mono(12.0),
            theme::ink(),
        );
        parts.push(line);
    }
    if let Some(satellites) = value(flight, Channel::Satellites, t) {
        let mut line = Line::default();
        let few = satellites < 6.0;
        let ink = if few { theme::warning() } else { theme::ink() };
        line.label(painter, "Gps").text(
            painter,
            &format!("{satellites:.0}"),
            theme::mono(12.0),
            ink,
        );
        if let Some(quality) = value(flight, Channel::PositionQuality, t) {
            let lit = quality.clamp(0.0, 5.0).round() as usize;
            let color = if lit <= 2 {
                theme::warning()
            } else {
                theme::ink_2()
            };
            line.push(Piece::Gap(5.0)).push(Piece::Bars {
                lit,
                count: 5,
                color,
            });
        }
        parts.push(line);
    }
    for (link, name) in [(Link::Uplink, "Up"), (Link::Downlink, "Down")] {
        if let Some(level) = value(flight, Channel::Signal(link), t) {
            let lit = (level.clamp(0.0, 100.0) / 20.0).ceil() as usize;
            let color = if level < 40.0 {
                theme::warning()
            } else {
                theme::ink_2()
            };
            let mut line = Line::default();
            line.label(painter, name).push(Piece::Bars {
                lit,
                count: 5,
                color,
            });
            parts.push(line);
        }
    }
    let battery = Channel::Battery(BatteryId::Total, BatteryChannel::ChargeLevel);
    if let Some(level) = value(flight, battery, t) {
        let color = if level <= 15.0 {
            theme::error()
        } else if level <= 30.0 {
            theme::warning()
        } else {
            theme::ink_2()
        };
        let mut line = Line::default();
        line.push(Piece::Gauge {
            level: (level / 100.0) as f32,
            color,
        })
        .push(Piece::Gap(5.0))
        .text(
            painter,
            &format!("{level:.0}%"),
            theme::mono(12.0),
            theme::ink(),
        );
        parts.push(line);
    }
    bar(painter, &parts, at, max_width)
}

/// The width of a bar of these parts, the first `count` of them
fn bar_width(parts: &[Line], count: usize) -> f32 {
    2.0 * PAD
        + parts.iter().take(count).map(Line::width).sum::<f32>()
        + PART_GAP * count.saturating_sub(1) as f32
}

/// The parts on a plate from `at`, its top left, split by hairlines: as many as fit in
/// `max_width`, from the first. Returns its rectangle.
fn bar(painter: &Painter, parts: &[Line], at: Pos2, max_width: f32) -> Option<Rect> {
    let shown = (0..=parts.len())
        .rev()
        .find(|&count| bar_width(parts, count) <= max_width)
        .filter(|&count| count > 0)?;
    let rect = Rect::from_min_size(at, vec2(bar_width(parts, shown), widgets::COMPACT_HEIGHT));
    plate(painter, rect);
    let mut x = rect.left() + PAD;
    for (i, part) in parts.iter().take(shown).enumerate() {
        if i > 0 {
            // A hairline between two parts, in the middle of their gap
            let mid = x + PART_GAP / 2.0;
            painter.vline(
                mid,
                rect.y_range().shrink(8.0),
                Stroke::new(1.0, theme::line()),
            );
            x += PART_GAP;
        }
        part.paint(painter, x, rect.center().y);
        x += part.width();
    }
    Some(rect)
}

/// The values of the flight, each a part of a bar: height, distance, vertical and horizontal
/// speeds, the vision height. Each number has the room of its widest over the flight.
fn values_parts(ui: &Ui, flight: &FlightLog, t: f64, units: Units) -> Vec<Line> {
    let painter = ui.painter();
    let part = |name: &str, shown: Option<(String, &str)>, widest: Option<String>| {
        let mut line = Line::default();
        line.label(painter, name)
            .value(painter, shown, widest.as_deref(), 12.0);
        line
    };
    let read = |channel: Channel, precision: usize| reading(flight, channel, t, units, precision);
    let room = |channel: Channel, precision: usize, unsigned: bool| {
        widest(flight, channel, units, precision, unsigned)
    };
    // Climbing or sinking, by an arrow rather than a sign
    let vertical = read(Channel::VerticalSpeed, 1).map(|(n, unit)| {
        let arrow = match n.strip_prefix('-') {
            Some(_) => "↓",
            None if n.trim_start_matches(['0', '.']).is_empty() => "",
            None => "↑",
        };
        (format!("{arrow}{}", n.trim_start_matches('-')), unit)
    });
    let mut parts = vec![
        part(
            "Height",
            read(Channel::HeightAboveTakeoff, 1),
            room(Channel::HeightAboveTakeoff, 1, false),
        ),
        part(
            "Dist",
            read(Channel::DistanceToHome, 0),
            room(Channel::DistanceToHome, 0, false),
        ),
        part(
            "V speed",
            vertical,
            room(Channel::VerticalSpeed, 1, true).map(|n| format!("↑{n}")),
        ),
        part(
            "H speed",
            read(Channel::HorizontalSpeed, 1),
            room(Channel::HorizontalSpeed, 1, false),
        ),
    ];
    // The vision height whenever the flight has it, a dash while it is out of its reach
    if let Some(most) = room(Channel::VisionHeight, 1, false) {
        parts.push(part("VPS", read(Channel::VisionHeight, 1), Some(most)));
    }
    parts
}

/// The width of the values' bar with all its parts
pub(super) fn values_width(ui: &Ui, flight: &FlightLog, t: f64, units: Units) -> f32 {
    let parts = values_parts(ui, flight, t, units);
    bar_width(&parts, parts.len())
}

/// The values' bar, its bottom left at `at`, at most `max_width` wide. Returns its rectangle.
pub(super) fn values(
    ui: &Ui,
    flight: &FlightLog,
    t: f64,
    units: Units,
    at: Pos2,
    max_width: f32,
) -> Option<Rect> {
    let parts = values_parts(ui, flight, t, units);
    let top_left = at - vec2(0.0, widgets::COMPACT_HEIGHT);
    bar(ui.painter(), &parts, top_left, max_width)
}

/// The gimbal's pitch the scale shows, in degrees: from level down to straight down, and above
/// level up to the highest the flight looked, at most `GIMBAL_UP`
const GIMBAL_UP: f32 = 30.0;
const GIMBAL_DOWN: f32 = -90.0;
const GIMBAL_STEP: f32 = 7.5;

/// The top of the gimbal's scale: level, or the next dash above the highest pitch of the flight
fn gimbal_top(flight: &FlightLog) -> f32 {
    let highest = flight
        .series(Channel::Gimbal(Angle::Pitch))
        .map_or(0.0, |series| {
            series
                .iter()
                .filter(|v| v.is_finite())
                .fold(0.0_f64, f64::max) as f32
        });
    if highest <= 0.5 {
        return 0.0;
    }
    ((highest / GIMBAL_STEP).ceil() * GIMBAL_STEP).min(GIMBAL_UP)
}

/// The gimbal's pitch on a vertical scale at `x` across `span`: rings at level and straight down,
/// a dash every 7.5°, a dot at the pitch with its value on its left. Nothing without a gimbal.
pub(super) fn gimbal(ui: &Ui, flight: &FlightLog, t: f64, x: f32, span: RangeInclusive<f32>) {
    let Some(pitch) = value(flight, Channel::Gimbal(Angle::Pitch), t) else {
        return;
    };
    let painter = ui.painter();
    let (top, bottom) = (*span.start(), *span.end());
    let up = gimbal_top(flight);
    let y_of = |degrees: f32| top + (up - degrees) / (up - GIMBAL_DOWN) * (bottom - top);
    // Each mark over a darker one, to read over the land
    let halo = Stroke::new(3.5, theme::panel().gamma_multiply(0.6));
    let ink = theme::ink_2();
    let mut step = up;
    while step >= GIMBAL_DOWN - 0.01 {
        let y = y_of(step);
        if step == 0.0 || step == GIMBAL_DOWN {
            painter.circle_stroke(Pos2::new(x, y), 4.0, halo);
            painter.circle_stroke(Pos2::new(x, y), 4.0, Stroke::new(1.5, ink));
        } else {
            let half = if step % 30.0 == 0.0 { 4.0 } else { 2.5 };
            let ends = [Pos2::new(x - half, y), Pos2::new(x + half, y)];
            painter.line_segment(ends, halo);
            painter.line_segment(ends, Stroke::new(1.5, ink));
        }
        step -= GIMBAL_STEP;
    }
    let shown = (pitch as f32).clamp(GIMBAL_DOWN, up);
    let at = Pos2::new(x, y_of(shown));
    painter.circle(at, 6.0, theme::ink(), Stroke::new(1.5, theme::panel()));
    let label = format!("{:.0}°", pitch.round());
    let galley = painter.layout_no_wrap(label, theme::mono(11.0), theme::ink());
    let plate = Rect::from_min_size(
        Pos2::new(
            at.x - 12.0 - galley.size().x - 8.0,
            at.y - galley.size().y / 2.0 - 2.0,
        ),
        galley.size() + vec2(8.0, 4.0),
    );
    painter.rect_filled(
        plate,
        CornerRadius::same(theme::CONTROL_RADIUS),
        theme::overlay(),
    );
    painter.galley(plate.min + vec2(4.0, 2.0), galley, theme::ink());
}
