//! The flight at the playhead over the map, as a pilot's screen shows it: a status bar at the top
//! (flight mode, satellites, links, battery), the charge and the flight time left centered beside
//! it, a bar of the flight's values at the bottom
//! (height, distance, speeds), beside the attitude, and the gimbal's pitch down the right side.
//! Each can be switched off in the layers' panel.

use std::ops::RangeInclusive;
use std::sync::Arc;

use egui::{vec2, Color32, CornerRadius, Galley, Painter, Pos2, Rect, Stroke, Ui, Vec2};
use flight_model::{Angle, BatteryChannel, BatteryId, Channel, Direction, FlightLog, Link};

use crate::ground::{self, Channels};
use crate::theme;
use crate::ui::hint::{self, Hint, Outline, Side};
use crate::ui::widgets;
use crate::units::Units;

/// Between two parts of a line
const PART_GAP: f32 = 14.0;
/// The narrowest the charge's track gets where the room is short
const CHARGE_LEAST: f32 = 110.0;

/// The sizes of the bars at the top of the map, by the map's size: their text and names, their
/// height, the room inside them, and the widest the charge's track gets
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct BarStyle {
    pub text: f32,
    pub label: f32,
    pub height: f32,
    pub pad: f32,
    pub charge: f32,
}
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
    /// The charge on a track, all in percent: red up to the charge needed to land, amber up to
    /// the one needed to return home, marked by an H, green beyond, lit up to `level`; the
    /// warnings as hairlines
    Charge {
        width: f32,
        level: f32,
        land: Option<f32>,
        home: Option<f32>,
        warnings: [Option<f32>; 2],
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
            Piece::Charge { width, .. } => vec2(*width, 14.0),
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
            Piece::Charge {
                level,
                land,
                width: _,
                home,
                warnings,
            } => {
                let track = Rect::from_center_size(rect.center(), vec2(rect.width() - 8.0, 5.0));
                let x =
                    |percent: f32| track.left() + track.width() * (percent / 100.0).clamp(0.0, 1.0);
                let span =
                    |from: f32, to: f32| Rect::from_x_y_ranges(x(from)..=x(to), track.y_range());
                painter.rect_filled(track, 2.5, theme::ink_4());
                // Red what only lands, amber what returns home, green what is left to fly: lit
                // up to the charge, faint beyond
                let land = land.unwrap_or(0.0);
                let home = home.unwrap_or(land).max(land);
                for (from, to, color) in [
                    (0.0, land, theme::error()),
                    (land, home, theme::warning()),
                    (home, 100.0, theme::success()),
                ] {
                    if to <= from {
                        continue;
                    }
                    let lit = to.min(*level);
                    if lit > from {
                        painter.rect_filled(span(from, lit), 0.0, color);
                    }
                    if to > lit.max(from) {
                        painter.rect_filled(
                            span(lit.max(from), to),
                            0.0,
                            color.gamma_multiply(0.22),
                        );
                    }
                }
                // The warnings as hairlines across the track: the low one amber, the critical
                // one red
                let [low, critical] = *warnings;
                for (warning, color) in [(low, theme::warning()), (critical, theme::error())] {
                    if let Some(warning) = warning {
                        // Edged in the panel's color, to stand out on the band of its own color
                        let range = track.y_range().expand(4.0);
                        painter.vline(x(warning), range, Stroke::new(3.5, theme::panel()));
                        painter.vline(x(warning), range, Stroke::new(1.5, color));
                    }
                }
                // The return home as an H over the track
                if home > 0.0 {
                    let at = Pos2::new(x(home), track.center().y);
                    painter.circle(at, 6.5, theme::warning(), Stroke::new(1.0, theme::panel()));
                    painter.text(
                        at,
                        egui::Align2::CENTER_CENTER,
                        "H",
                        theme::semibold(8.5),
                        theme::panel(),
                    );
                }
                // The charge as a mark, over all
                painter.rect(
                    Rect::from_center_size(Pos2::new(x(*level), track.center().y), vec2(3.0, 11.0)),
                    1.0,
                    theme::ink(),
                    Stroke::new(1.0, theme::panel()),
                    egui::StrokeKind::Outside,
                );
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

    /// A name in small capitals of `size`, then room before its value
    fn label(&mut self, painter: &Painter, text: &str, size: f32) -> &mut Self {
        let job = widgets::caps(text, theme::mono(size), theme::ink_3());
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
    flight: Channels,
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
    ctx: &egui::Context,
    flight: Channels,
    channel: Channel,
    units: Units,
    precision: usize,
    unsigned: bool,
) -> Option<String> {
    let (lo, hi) = range(ctx, flight, channel)?;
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

/// A channel's lowest and highest values over the whole flight: found once, kept by the
/// series they are of
fn range(ctx: &egui::Context, flight: Channels, channel: Channel) -> Option<(f64, f64)> {
    let series = flight.series(channel)?;
    let data = series.as_f32().map_or_else(
        || series.as_f64().map_or(0, |v| v.as_ptr() as usize),
        |v| v.as_ptr() as usize,
    );
    let id = egui::Id::unique(("hud range", data, series.len()));
    if let Some(range) = ctx.data(|d| d.get_temp::<Option<(f64, f64)>>(id)) {
        return range;
    }
    let range =
        series
            .iter()
            .filter(|v| v.is_finite())
            .fold(None, |range: Option<(f64, f64)>, v| {
                Some(range.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))))
            });
    ctx.data_mut(|d| d.insert_temp(id, range));
    range
}

fn value(flight: &FlightLog, channel: Channel, t: f64) -> Option<f64> {
    flight.value_at(channel, t).filter(|v| v.is_finite())
}

/// The status bar in the top-left corner, at most `max_width` wide: the parts that don't fit
/// leave from the end. Returns its rectangle.
#[profiling::function]
pub(super) fn status(
    ui: &Ui,
    flight: &FlightLog,
    t: f64,
    style: BarStyle,
    at: Pos2,
    max_width: f32,
) -> Option<Rect> {
    let (parts, hints) = status_parts(ui, flight, t, style);
    let shown = bar(ui.painter(), &parts, style, at, max_width)?;
    let rect = shown.0;
    explain_parts(ui, "status", shown, hints, Side::Below);
    Some(rect)
}

/// The width the status bar takes within `max_width`, without drawing it
#[profiling::function]
pub(super) fn status_width(
    ui: &Ui,
    flight: &FlightLog,
    t: f64,
    style: BarStyle,
    max_width: f32,
) -> Option<f32> {
    let (parts, _) = status_parts(ui, flight, t, style);
    (1..=parts.len())
        .rev()
        .map(|count| bar_width(&parts, count, style))
        .find(|&width| width <= max_width)
}

/// The parts of the status bar and what each is
fn status_parts(ui: &Ui, flight: &FlightLog, t: f64, style: BarStyle) -> (Vec<Line>, Vec<Hint>) {
    let painter = ui.painter();
    let mut parts: Vec<Line> = Vec::new();
    let mut hints: Vec<Hint> = Vec::new();
    if let Some(mode) = flight.state_at(Channel::FlightMode, t) {
        hints.push(Hint {
            title: "Flight mode",
            values: vec![("Mode", mode.label.clone())],
            detail: None,
        });
        let mut line = Line::default();
        let color = theme::state_color(Channel::FlightMode, mode).unwrap_or(theme::ink_3());
        line.push(Piece::Dot(color)).push(Piece::Gap(5.0)).text(
            painter,
            &mode.label,
            theme::mono(style.text),
            theme::ink(),
        );
        parts.push(line);
    }
    if let Some(satellites) = value(flight, Channel::Satellites, t) {
        let quality = value(flight, Channel::PositionQuality, t);
        hints.push(Hint {
            title: "Positioning",
            values: std::iter::once(("Satellites", format!("{satellites:.0}")))
                .chain(quality.map(|q| ("Quality", format!("{q:.0}/5"))))
                .collect(),
            detail: None,
        });
        let mut line = Line::default();
        let few = satellites < 6.0;
        let ink = if few { theme::warning() } else { theme::ink() };
        line.label(painter, "Gps", style.label).text(
            painter,
            &format!("{satellites:.0}"),
            theme::mono(style.text),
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
    for (link, name, title) in [
        (Link::Uplink, "Up", "Uplink"),
        (Link::Downlink, "Down", "Downlink"),
    ] {
        if let Some(level) = value(flight, Channel::Signal(link), t) {
            hints.push(Hint {
                title,
                values: vec![("Signal", format!("{level:.0}%"))],
                detail: None,
            });
            let lit = (level.clamp(0.0, 100.0) / 20.0).ceil() as usize;
            let color = if level < 40.0 {
                theme::warning()
            } else {
                theme::ink_2()
            };
            let mut line = Line::default();
            line.label(painter, name, style.label).push(Piece::Bars {
                lit,
                count: 5,
                color,
            });
            parts.push(line);
        }
    }
    if let Some(charge) = Charge::at(flight, t) {
        let voltage = value(
            flight,
            Channel::Battery(BatteryId::Total, BatteryChannel::Voltage),
            t,
        );
        hints.push(Hint {
            title: "Battery",
            values: std::iter::once(("Charge", format!("{:.0}%", charge.level)))
                .chain(voltage.map(|v| ("Voltage", format!("{v:.2} V"))))
                .collect(),
            detail: None,
        });
        let mut line = Line::default();
        line.push(Piece::Gauge {
            level: (charge.level / 100.0) as f32,
            color: charge.color,
        })
        .push(Piece::Gap(5.0))
        .text(
            painter,
            &format!("{:.0}%", charge.level),
            theme::mono(style.text),
            theme::ink(),
        );
        parts.push(line);
    }
    (parts, hints)
}

/// The width of a bar of these parts, the first `count` of them
fn bar_width(parts: &[Line], count: usize, style: BarStyle) -> f32 {
    2.0 * style.pad
        + parts.iter().take(count).map(Line::width).sum::<f32>()
        + PART_GAP * count.saturating_sub(1) as f32
}

/// The parts on a plate from `at`, its top left, split by hairlines: as many as fit in
/// `max_width`, from the first. Returns its rectangle, and that of each part shown.
fn bar(
    painter: &Painter,
    parts: &[Line],
    style: BarStyle,
    at: Pos2,
    max_width: f32,
) -> Option<(Rect, Vec<Rect>)> {
    let shown = (0..=parts.len())
        .rev()
        .find(|&count| bar_width(parts, count, style) <= max_width)
        .filter(|&count| count > 0)?;
    let rect = Rect::from_min_size(at, vec2(bar_width(parts, shown, style), style.height));
    plate(painter, rect);
    let mut x = rect.left() + style.pad;
    let mut rects = Vec::with_capacity(shown);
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
        rects.push(Rect::from_x_y_ranges(x..=x + part.width(), rect.y_range()));
        x += part.width();
    }
    Some((rect, rects))
}

/// Over a part of a bar, outlines it and says what it is, under the bar or over it
#[profiling::function]
fn explain_parts(ui: &Ui, id: &str, bar: (Rect, Vec<Rect>), hints: Vec<Hint>, side: Side) {
    let (rect, parts) = bar;
    let Some((response, pointer)) = hint::hovered(ui, rect, id) else {
        return;
    };
    let Some((part, hint)) = parts
        .into_iter()
        .zip(hints)
        .find(|(part, _)| part.expand2(vec2(PART_GAP / 2.0, 0.0)).contains(pointer))
    else {
        return;
    };
    let outline = part.expand2(vec2(5.0, -4.0));
    let gap = (outline.top() - rect.top()).max(rect.bottom() - outline.bottom()) + 4.0;
    hint::show(ui, &response, Outline::Rect(outline), side, gap, hint);
}

/// The battery at a time, all in percent: its charge, what the aircraft needs to land and to
/// return home, the warnings the pilot set, and its color
struct Charge {
    level: f64,
    land: Option<f64>,
    home: Option<f64>,
    low: Option<f64>,
    critical: Option<f64>,
    color: Color32,
}

impl Charge {
    fn at(flight: &FlightLog, t: f64) -> Option<Charge> {
        let battery = |channel| value(flight, Channel::Battery(BatteryId::Total, channel), t);
        let level = battery(BatteryChannel::ChargeLevel)?;
        let land = battery(BatteryChannel::LandCharge);
        let home = battery(BatteryChannel::ReturnCharge);
        let low = battery(BatteryChannel::LowWarning);
        let critical = battery(BatteryChannel::CriticalWarning);
        // Red once it can only land, or past the critical warning; amber once it must return
        // home, or past the low warning
        let reached = |threshold: Option<f64>, default: f64| level <= threshold.unwrap_or(default);
        let color = if reached(land, 0.0) || reached(critical, 15.0) {
            theme::error()
        } else if reached(home, 0.0) || reached(low, 30.0) {
            theme::warning()
        } else {
            theme::ink_2()
        };
        Some(Charge {
            level,
            land,
            home,
            low,
            critical,
            color,
        })
    }
}

/// The charge's line at its widest, the charge and the flight time left: nothing without the
/// charges the aircraft needs nor the time left
fn battery_line(
    painter: &Painter,
    flight: &FlightLog,
    t: f64,
    style: BarStyle,
) -> Option<(Line, Charge, Option<f64>)> {
    let charge = Charge::at(flight, t)?;
    let left = value(
        flight,
        Channel::Battery(BatteryId::Total, BatteryChannel::FlightTimeLeft),
        t,
    );
    if charge.land.is_none() && charge.home.is_none() && left.is_none() {
        return None;
    }
    let mut line = Line::default();
    line.push(Piece::Charge {
        width: style.charge,
        level: charge.level as f32,
        land: charge.land.map(|v| v as f32),
        home: charge.home.map(|v| v as f32),
        warnings: [charge.low, charge.critical].map(|v| v.map(|v| v as f32)),
    });
    if let Some(left) = left {
        let ink = if charge.color == theme::ink_2() {
            theme::ink()
        } else {
            charge.color
        };
        let seconds = left.round() as u64;
        line.push(Piece::Gap(10.0)).text(
            painter,
            &format!("{}:{:02}", seconds / 60, seconds % 60),
            theme::mono(style.text),
            ink,
        );
    }
    Some((line, charge, left))
}

/// The least width the charge's bar takes, its track at its narrowest, without drawing it
#[profiling::function]
pub(super) fn battery_width(ui: &Ui, flight: &FlightLog, t: f64, style: BarStyle) -> Option<f32> {
    let (mut line, ..) = battery_line(ui.painter(), flight, t, style)?;
    if let Some(Piece::Charge { width, .. }) = line.0.first_mut() {
        *width = CHARGE_LEAST;
    }
    Some(bar_width(&[line], 1, style))
}

/// The charge on its track, with the flight time left, centered on `center` at `top` within
/// `room` and as wide as it allows: nothing without the charges the aircraft needs nor the
/// time left. Returns its rectangle.
#[profiling::function]
pub(super) fn battery(
    ui: &Ui,
    flight: &FlightLog,
    t: f64,
    style: BarStyle,
    center: f32,
    top: f32,
    room: RangeInclusive<f32>,
) -> Option<Rect> {
    let painter = ui.painter();
    let (line, charge, left) = battery_line(painter, flight, t, style)?;
    let mut parts = vec![line];
    // Narrower where the room is short, down to the narrowest track
    let available = room.end() - room.start();
    let excess = bar_width(&parts, 1, style) - available;
    if excess > 0.0 {
        if let Some(Piece::Charge { width, .. }) = parts[0].0.first_mut() {
            *width = (*width - excess).max(CHARGE_LEAST);
        }
    }
    let width = bar_width(&parts, 1, style);
    if width > available {
        return None;
    }
    let x = (center - width / 2.0).clamp(*room.start(), room.end() - width);
    let track_width = match parts[0].0.first() {
        Some(Piece::Charge { width, .. }) => *width,
        _ => 0.0,
    };
    let (rect, _) = bar(painter, &parts, style, Pos2::new(x, top), width)?;
    let back = value(
        flight,
        Channel::Battery(BatteryId::Total, BatteryChannel::ReturnTime),
        t,
    );
    explain(ui, rect, style.pad, track_width, &charge, left, back);
    Some(rect)
}

/// A part of the charge's bar the pointer can be over: where, how it is outlined, what it is
struct Part {
    hit: Rect,
    outline: Outline,
    title: &'static str,
    values: Vec<(&'static str, String)>,
    detail: &'static str,
}

/// Over a part of the charge's bar, outlines it and says what it is, at once
#[profiling::function]
fn explain(
    ui: &Ui,
    rect: Rect,
    pad: f32,
    track_width: f32,
    charge: &Charge,
    left: Option<f64>,
    back: Option<f64>,
) {
    let Some((response, pointer)) = hint::hovered(ui, rect, "battery") else {
        return;
    };
    // The track as the charge piece paints it: the piece first in the bar, 4 points in
    let piece = Rect::from_min_size(
        Pos2::new(rect.left() + pad, rect.top()),
        vec2(track_width, rect.height()),
    );
    let track = Rect::from_center_size(piece.center(), vec2(piece.width() - 8.0, 5.0));
    let x = |percent: f64| track.left() + track.width() * (percent as f32 / 100.0).clamp(0.0, 1.0);
    let percent = |v: f64| format!("{v:.0}%");
    let time = |v: f64| {
        let seconds = v.round() as u64;
        format!("{}:{:02}", seconds / 60, seconds % 60)
    };
    let mark = |at: f32, size: Vec2| Rect::from_center_size(Pos2::new(at, track.center().y), size);
    let land = charge.land.unwrap_or(0.0);
    let home = charge.home.unwrap_or(land).max(land);
    // The smallest first: the first under the pointer is the one explained
    let mut parts = vec![Part {
        hit: mark(x(charge.level), vec2(9.0, 18.0)),
        outline: Outline::Rect(mark(x(charge.level), vec2(3.0, 11.0)).expand(3.0)),
        title: "Charge",
        values: vec![("Charge", percent(charge.level))],
        detail: "What is left in the battery",
    }];
    if charge.home.is_some() && home > 0.0 {
        let at = Pos2::new(x(home), track.center().y);
        parts.push(Part {
            hit: Rect::from_center_size(at, Vec2::splat(16.0)),
            outline: Outline::Circle(at, 9.0),
            title: "Return home",
            values: std::iter::once(("Charge", percent(home)))
                .chain(back.map(|back| ("Time", time(back))))
                .collect(),
            detail: "The charge and the time the flight back home needs",
        });
    }
    for (warning, title, detail) in [
        (
            charge.low,
            "Low battery warning",
            "Set by the pilot: the app warns below it",
        ),
        (
            charge.critical,
            "Critical battery warning",
            "Set by the pilot: the aircraft lands below it",
        ),
    ] {
        if let Some(warning) = warning {
            let line = mark(x(warning), vec2(1.5, 13.0));
            parts.push(Part {
                hit: line.expand2(vec2(4.0, 3.0)),
                outline: Outline::Rect(line.expand(3.0)),
                title,
                values: vec![("Charge", percent(warning))],
                detail,
            });
        }
    }
    let band = |from: f64, to: f64| Rect::from_x_y_ranges(x(from)..=x(to), track.y_range());
    for (from, to, title, value, detail) in [
        (
            0.0,
            land,
            "Charge to land",
            percent(land),
            "Below it, the aircraft can only land where it is",
        ),
        (
            land,
            home,
            "Charge to return home",
            percent(home),
            "Below it, the aircraft must head back home",
        ),
        (
            home,
            100.0,
            "Free to fly",
            percent((charge.level - home).max(0.0)),
            "The charge above what the flight back needs",
        ),
    ] {
        if to > from {
            parts.push(Part {
                hit: band(from, to).expand2(vec2(0.0, 7.0)),
                outline: Outline::Rect(band(from, to).expand(3.0)),
                title,
                values: vec![("Charge", value)],
                detail,
            });
        }
    }
    if let Some(left) = left {
        let text = Rect::from_x_y_ranges(piece.right() + 10.0..=rect.right() - pad, rect.y_range());
        parts.push(Part {
            hit: text,
            outline: Outline::Rect(text.shrink2(vec2(-4.0, 5.0))),
            title: "Flight time left",
            values: vec![("Time", time(left))],
            detail: "Estimated by the aircraft from its charge and its draw",
        });
    }
    let Some(part) = parts.into_iter().find(|part| part.hit.contains(pointer)) else {
        return;
    };
    let hint = Hint {
        title: part.title,
        values: part.values,
        detail: Some(part.detail),
    };
    // Under the part, below the bar
    let bottom = match part.outline {
        Outline::Rect(outline) => outline.bottom(),
        Outline::Circle(at, r) => at.y + r,
    };
    let gap = rect.bottom() + 4.0 - bottom;
    hint::show(ui, &response, part.outline, Side::Below, gap, hint);
}

/// A value of the telemetry: its name, its number and unit at the playhead, and the widest its
/// number is written over the flight, which it is given the room of
struct Reading {
    name: &'static str,
    now: Option<(String, &'static str)>,
    widest: Option<String>,
}

/// The values of the flight: height, distance, vertical and horizontal speeds, the vision
/// height
fn readings(ctx: &egui::Context, flight: Channels, t: f64, units: Units) -> Vec<Reading> {
    let read = |channel: Channel, precision: usize| reading(flight, channel, t, units, precision);
    let room = |channel: Channel, precision: usize, unsigned: bool| {
        widest(ctx, flight, channel, units, precision, unsigned)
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
    let mut readings = vec![
        Reading {
            name: "Height",
            now: read(Channel::HeightAboveTakeoff, 1),
            widest: room(Channel::HeightAboveTakeoff, 1, false),
        },
        Reading {
            name: "Dist",
            now: read(Channel::DistanceToHome, 0),
            widest: room(Channel::DistanceToHome, 0, false),
        },
        Reading {
            name: "V speed",
            now: vertical,
            widest: room(Channel::VerticalSpeed, 1, true).map(|n| format!("↑{n}")),
        },
        Reading {
            name: "H speed",
            now: read(Channel::HorizontalSpeed, 1),
            widest: room(Channel::HorizontalSpeed, 1, false),
        },
    ];
    // The vision height whenever the flight has it, a dash while it is out of its reach
    if let Some(most) = room(Channel::VisionHeight, 1, false) {
        readings.push(Reading {
            name: "VPS",
            now: read(Channel::VisionHeight, 1),
            widest: Some(most),
        });
    }
    // The height above the ground once the ground under the flight is known, last: from
    // elevation data rather than the aircraft, the first to leave when the room is short
    if let Some(most) = room(ground::ABOVE_GROUND, 1, false) {
        readings.push(Reading {
            name: "AGL",
            now: read(ground::ABOVE_GROUND, 1),
            widest: Some(most),
        });
    }
    readings
}

/// What each part of the values' bar is, in its order, with the most of the flight
fn values_hints(ctx: &egui::Context, flight: Channels, t: f64, units: Units) -> Vec<Hint> {
    let now = |channel, precision| {
        reading(flight, channel, t, units, precision)
            .map_or_else(|| "—".to_owned(), |(n, unit)| format!("{n} {unit}"))
    };
    let most = |channel: Channel, precision, highest: bool| {
        let (lo, hi) = range(ctx, flight, channel)?;
        let v = if highest { hi } else { lo };
        v.is_finite().then(|| {
            let quantity = channel.info().quantity;
            format!(
                "{} {}",
                widgets::number(units.convert(quantity, v).abs(), precision),
                units.unit(quantity)
            )
        })
    };
    let hint = |title, channel, precision| Hint {
        title,
        values: std::iter::once(("Now", now(channel, precision)))
            .chain(most(channel, precision, true).map(|m| ("Highest", m)))
            .collect(),
        detail: None,
    };
    let mut hints = vec![
        hint("Height", Channel::HeightAboveTakeoff, 1),
        hint("Distance to home", Channel::DistanceToHome, 0),
        Hint {
            title: "Vertical speed",
            values: std::iter::once(("Now", now(Channel::VerticalSpeed, 1)))
                .chain(most(Channel::VerticalSpeed, 1, true).map(|m| ("Fastest up", m)))
                .chain(most(Channel::VerticalSpeed, 1, false).map(|m| ("Fastest down", m)))
                .collect(),
            detail: None,
        },
        hint("Horizontal speed", Channel::HorizontalSpeed, 1),
    ];
    if flight.series(Channel::VisionHeight).is_some() {
        hints.push(Hint {
            title: "Vision height",
            values: vec![("Now", now(Channel::VisionHeight, 1))],
            detail: None,
        });
    }
    if range(ctx, flight, ground::ABOVE_GROUND).is_some() {
        hints.push(hint("Height above ground", ground::ABOVE_GROUND, 1));
    }
    hints
}

/// The sizes of the telemetry's text, in points: the values and their names
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct TelemetryText {
    pub value: f32,
    pub label: f32,
    /// Room on each side of a column's text
    pub pad: f32,
}

/// Room over and under the text of the telemetry, and between a name and its value
const CELL_TOP: f32 = 7.0;
const NAME_GAP: f32 = 2.0;

/// A column of the telemetry, laid out: its name, its number and unit, and how wide its number
/// may get
struct Cell {
    name: Arc<Galley>,
    number: Vec<Piece>,
    unit: Option<Arc<Galley>>,
    /// The number's room, its widest over the flight
    room: f32,
    pad: f32,
}

impl Cell {
    fn new(painter: &Painter, reading: &Reading, text: TelemetryText) -> Cell {
        let font = theme::mono(text.value);
        let name = painter.layout_job(widgets::caps(
            reading.name,
            theme::mono(text.label),
            theme::ink_3(),
        ));
        let (number, color) = match &reading.now {
            Some((number, _)) => (number.as_str(), theme::ink()),
            None => ("—", theme::ink_3()),
        };
        let number = written(painter, number, &font, color);
        let width = |pieces: &[Piece]| pieces.iter().map(|p| p.size().x).sum::<f32>();
        let room = reading
            .widest
            .as_deref()
            .map_or(0.0, |widest| width(&written(painter, widest, &font, color)));
        let room = room.max(width(&number));
        let unit = reading
            .now
            .as_ref()
            .map(|(_, unit)| *unit)
            .filter(|unit| !unit.is_empty())
            .map(|unit| {
                painter.layout_no_wrap(
                    unit.to_owned(),
                    theme::mono((text.value * 0.65).max(9.0)),
                    theme::ink_3(),
                )
            });
        Cell {
            name,
            number,
            unit,
            room,
            pad: text.pad,
        }
    }

    /// The width of the number in its room, and of its unit
    fn value_width(&self) -> f32 {
        self.room + self.unit.as_ref().map_or(0.0, |unit| 2.0 + unit.size().x)
    }

    /// The least width of its column
    fn width(&self) -> f32 {
        self.name.size().x.max(self.value_width()) + 2.0 * self.pad
    }

    fn value_height(&self) -> f32 {
        self.number.iter().map(|p| p.size().y).fold(0.0, f32::max)
    }

    /// Its name centered at the top of `rect`, its value centered under it, the number
    /// right-aligned in its room so that it keeps its place as it changes, the unit on the
    /// number's baseline
    fn paint(&self, painter: &Painter, rect: Rect, value_top: f32) {
        let name = self.name.size();
        painter.galley(
            Pos2::new(rect.center().x - name.x / 2.0, rect.top() + CELL_TOP),
            self.name.clone(),
            theme::ink_3(),
        );
        let height = self.value_height();
        let middle = value_top + height / 2.0;
        let mut x = rect.center().x - self.value_width() / 2.0;
        let width: f32 = self.number.iter().map(|p| p.size().x).sum();
        x += self.room - width;
        for piece in &self.number {
            piece.paint(painter, x, middle);
            x += piece.size().x;
        }
        if let Some(unit) = &self.unit {
            // On the number's baseline, about: the bottoms of their digits together
            let bottom = value_top + height - (height - unit.size().y) * 0.22;
            painter.galley(
                Pos2::new(x + 2.0, bottom - unit.size().y),
                unit.clone(),
                theme::ink_3(),
            );
        }
    }
}

/// The telemetry's columns at `text`, and the height of its plate
fn cells(ui: &Ui, flight: Channels, t: f64, units: Units, text: TelemetryText) -> (Vec<Cell>, f32) {
    let painter = ui.painter();
    let cells: Vec<Cell> = readings(ui.ctx(), flight, t, units)
        .iter()
        .map(|reading| Cell::new(painter, reading, text))
        .collect();
    let name = cells.iter().map(|c| c.name.size().y).fold(0.0, f32::max);
    let value = cells.iter().map(Cell::value_height).fold(0.0, f32::max);
    (cells, CELL_TOP + name + NAME_GAP + value + CELL_TOP)
}

/// The least width of the telemetry with all its columns, all as wide as the widest, and its
/// height
#[profiling::function]
pub(super) fn telemetry_size(
    ui: &Ui,
    flight: Channels,
    t: f64,
    units: Units,
    text: TelemetryText,
) -> Vec2 {
    let (cells, height) = cells(ui, flight, t, units, text);
    let column = cells.iter().map(Cell::width).fold(0.0, f32::max);
    vec2(column * cells.len() as f32, height)
}

/// The telemetry as an instrument: a plate at `rect` of columns of equal width, each a value
/// under its name, split by hairlines. As many columns as hold in it, from the first. Returns the
/// plate's rectangle, as wide as the columns shown.
#[profiling::function]
pub(super) fn telemetry(
    ui: &Ui,
    flight: Channels,
    t: f64,
    units: Units,
    text: TelemetryText,
    rect: Rect,
) -> Option<Rect> {
    let (cells, height) = cells(ui, flight, t, units, text);
    let column = cells.iter().map(Cell::width).fold(0.0, f32::max);
    let shown = ((rect.width() / column).floor() as usize).min(cells.len());
    if shown == 0 {
        return None;
    }
    // Fewer columns than room for all: as wide as they need, centered where they were to be
    let width = if shown < cells.len() {
        column * shown as f32
    } else {
        rect.width()
    };
    let plate_rect = Rect::from_center_size(
        Pos2::new(rect.center().x, rect.bottom() - height / 2.0),
        vec2(width, height),
    );
    let painter = ui.painter();
    plate(painter, plate_rect);
    let each = width / shown as f32;
    let name = cells.iter().map(|c| c.name.size().y).fold(0.0, f32::max);
    let value_top = plate_rect.top() + CELL_TOP + name + NAME_GAP;
    let mut parts = Vec::with_capacity(shown);
    for (i, cell) in cells.iter().take(shown).enumerate() {
        let left = plate_rect.left() + each * i as f32;
        let part = Rect::from_x_y_ranges(left..=left + each, plate_rect.y_range());
        if i > 0 {
            painter.vline(
                left,
                plate_rect.y_range().shrink(10.0),
                Stroke::new(1.0, theme::line()),
            );
        }
        cell.paint(painter, part, value_top);
        parts.push(part.shrink2(vec2(PART_GAP / 2.0, 0.0)));
    }
    explain_parts(
        ui,
        "values",
        (plate_rect, parts),
        values_hints(ui.ctx(), flight, t, units),
        Side::Above,
    );
    Some(plate_rect)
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
#[profiling::function]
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
    let column = Rect::from_x_y_ranges(x - 8.0..=x + 8.0, top - 6.0..=bottom + 6.0);
    if let Some((response, pointer)) = hint::hovered(ui, column.union(plate), "gimbal") {
        if column.contains(pointer) || plate.contains(pointer) {
            let yaw = value(flight, Channel::Gimbal(Angle::Yaw), t);
            let hint = Hint {
                title: "Gimbal",
                values: std::iter::once(("Pitch", format!("{:.0}°", pitch.round())))
                    .chain(yaw.map(|y| ("Heading", format!("{:.0}°", y.rem_euclid(360.0).round()))))
                    .collect(),
                detail: None,
            };
            hint::show(ui, &response, Outline::Rect(column), Side::Left, 6.0, hint);
        }
    }
}

/// The rows of the obstacle's arcs, from the farthest at the top: each lit within its distance,
/// in meters, amber then red
const OBSTACLE_ROWS: [(f64, bool); 4] = [(10.0, false), (7.0, false), (4.0, true), (2.0, true)];

/// The obstacle ahead or behind as the FPV view shows it: flat arcs over the view as if lying
/// ahead of the aircraft, the nearer ones lower and wider, centered on `center` from `edge`
/// down, the nearest `width` wide; behind, the same turned upside down, from `edge` up, as in
/// a mirror under the view. Lit amber then red as it comes closer, the others faint, its
/// distance on the nearest. Nothing without one within 10 m.
#[allow(clippy::too_many_arguments)]
#[profiling::function]
pub(super) fn obstacle(
    ui: &Ui,
    flight: &FlightLog,
    t: f64,
    units: Units,
    behind: bool,
    center: f32,
    edge: f32,
    width: f32,
) {
    let direction = if behind {
        Direction::Back
    } else {
        Direction::Front
    };
    let Some(distance) =
        value(flight, Channel::Obstacle(direction), t).filter(|d| *d <= OBSTACLE_ROWS[0].0)
    else {
        return;
    };
    // Laid out as ahead, from `edge` down; behind, turned over about `edge`
    let top = edge;
    let flip = |y: f32| if behind { 2.0 * edge - y } else { y };
    let flipped = |shape: egui::Shape| match shape {
        egui::Shape::Mesh(mut mesh) if behind => {
            let mesh_mut = std::sync::Arc::make_mut(&mut mesh);
            for vertex in &mut mesh_mut.vertices {
                vertex.pos.y = flip(vertex.pos.y);
            }
            egui::Shape::Mesh(mesh)
        }
        shape => shape,
    };
    let painter = ui.painter();
    // Edges soft over a pixel, as egui's own shapes
    let feather = 1.0 / ui.ctx().pixels_per_point();
    let rows = OBSTACLE_ROWS.len();
    let widest = width / 2.0;
    // Thicker and further apart as it grows
    let scale = (widest / 200.0).clamp(0.9, 1.6);
    // Each row: its far edge in the middle, its half width, how much its ends sink
    let row = |i: usize| {
        let near = i as f32 / (rows - 1) as f32;
        let half = widest * (0.78 + 0.22 * near);
        let y = top + i as f32 * (12.0 + 2.0 * near) * scale;
        (y, half, half * (0.07 + 0.03 * near))
    };
    let faint = theme::ink().gamma_multiply(0.08);
    // The cuts between the wings and the middle, from the farthest row to the nearest, toward
    // the vanishing point
    let (first, last) = (row(0), row(rows - 1));
    let cuts = [-0.36_f32, 0.36].map(|u| {
        let at = |(y, half, sag): (f32, f32, f32)| Pos2::new(center + u * half, y + sag * u * u);
        [at(first), at(last)]
    });
    for (i, (within, red)) in OBSTACLE_ROWS.into_iter().enumerate() {
        let (y, half, sag) = row(i);
        let curve = Curve {
            center,
            half,
            sag,
            feather,
        };
        if distance > within {
            painter.add(flipped(curve.band(y, 1.2, (-1.0, -1.0), (1.0, 1.0), faint)));
            continue;
        }
        let color = if red {
            theme::error()
        } else {
            theme::warning()
        };
        // Wings and a middle, split along the cuts, a soft glow under them
        let thick = 4.0 * scale;
        let pad = 2.0 * scale;
        let layers = [
            (y - pad, thick + 2.0 * pad, color.gamma_multiply(0.14)),
            (y, thick, color.gamma_multiply(0.9)),
        ];
        for (top, thick, color) in layers {
            // Where a cut crosses the band, at its top and its bottom edge, `gap` aside
            let across = |cut: &[Pos2; 2], gap: f32| {
                let at = |edge: f32| curve.cross(cut, edge) + gap / half;
                (at(top), at(top + thick))
            };
            let gap = 2.5;
            for (from, to) in [
                ((-1.0, -1.0), across(&cuts[0], -gap)),
                (across(&cuts[0], gap), across(&cuts[1], -gap)),
                (across(&cuts[1], gap), (1.0, 1.0)),
            ] {
                painter.add(flipped(curve.band(top, thick, from, to, color)));
            }
        }
    }
    for cut in cuts {
        let cut = cut.map(|p| Pos2::new(p.x, flip(p.y)));
        painter.line_segment(cut, Stroke::new(1.0, faint));
    }
    // The distance on the nearest row, outlined in the color of the nearest row lit
    let (number, unit) = (
        widgets::number(units.convert(flight_model::Quantity::Length, distance), 1),
        units.unit(flight_model::Quantity::Length),
    );
    let mut line = Line::default();
    line.value(painter, Some((number, unit)), None, 13.0);
    let height = 20.0;
    let size = vec2(line.width() + 2.0 * 10.0, height);
    let pill = Rect::from_center_size(Pos2::new(center, flip(last.0 + 6.0)), size);
    let outline = OBSTACLE_ROWS
        .iter()
        .rev()
        .find(|(within, _)| distance <= *within)
        .map_or(theme::line(), |(_, red)| {
            if *red {
                theme::error()
            } else {
                theme::warning()
            }
        });
    painter.rect(
        pill,
        CornerRadius::same((height / 2.0) as u8),
        theme::overlay(),
        Stroke::new(1.0, outline),
        egui::StrokeKind::Inside,
    );
    line.paint(painter, pill.left() + 10.0, pill.center().y);
    let (near, far) = (flip(first.0 - 6.0), flip(last.0 + 6.0 + height / 2.0 + 2.0));
    let area = Rect::from_x_y_ranges(
        center - widest..=center + widest,
        near.min(far)..=near.max(far),
    );
    let (id, title, side) = if behind {
        ("obstacle behind", "Obstacle behind", Side::Above)
    } else {
        ("obstacle ahead", "Obstacle ahead", Side::Below)
    };
    if let Some((response, _)) = hint::hovered(ui, area, id) {
        let quantity = flight_model::Quantity::Length;
        let hint = Hint {
            title,
            values: vec![(
                "Distance",
                format!(
                    "{} {}",
                    widgets::number(units.convert(quantity, distance), 1),
                    units.unit(quantity)
                ),
            )],
            detail: None,
        };
        hint::show(ui, &response, Outline::Rect(area), side, 6.0, hint);
    }
}

/// An arc bowed down at its ends: `half` wide each side of `center`, sinking by `sag` at the
/// ends, its edges softened over `feather`
struct Curve {
    center: f32,
    half: f32,
    sag: f32,
    feather: f32,
}

impl Curve {
    /// Where across the curve (-1 to 1) the line `cut` crosses it, its middle at `top`
    fn cross(&self, cut: &[Pos2; 2], top: f32) -> f32 {
        let [a, b] = *cut;
        let mut u = (a.x - self.center) / self.half;
        // The curve is nearly flat: a few steps settle it
        for _ in 0..4 {
            let y = top + self.sag * u * u;
            let x = a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y);
            u = (x - self.center) / self.half;
        }
        u
    }

    /// A band along the curve, its top at `top` in the middle, from `from` to `to` across it
    /// (-1 to 1), each given at its top and at its bottom edge, fading out toward the ends
    fn band(
        &self,
        top: f32,
        thick: f32,
        from: (f32, f32),
        to: (f32, f32),
        color: Color32,
    ) -> egui::Shape {
        let steps = (((to.0 - from.0) * self.half / 4.0).ceil() as usize).max(2);
        let mut mesh = egui::Mesh::default();
        let f = self.feather;
        for i in 0..=steps {
            let s = i as f32 / steps as f32;
            let upper = from.0 + (to.0 - from.0) * s;
            let lower = from.1 + (to.1 - from.1) * s;
            // From above to below: clear, the top edge, the bottom edge, clear
            for (u, dy, clear) in [
                (upper, -f / 2.0, true),
                (upper, f / 2.0, false),
                (lower, thick - f / 2.0, false),
                (lower, thick + f / 2.0, true),
            ] {
                let shade = if clear {
                    Color32::TRANSPARENT
                } else {
                    color.gamma_multiply((1.0 - u.powi(4)).max(0.0))
                };
                let x = self.center + u * self.half;
                mesh.colored_vertex(Pos2::new(x, top + self.sag * u * u + dy), shade);
            }
            if i > 0 {
                let k = 4 * i as u32;
                for j in 0..3 {
                    let (a, b) = (k - 4 + j, k + j);
                    mesh.add_triangle(a, a + 1, b);
                    mesh.add_triangle(a + 1, b + 1, b);
                }
            }
        }
        egui::Shape::mesh(mesh)
    }
}
