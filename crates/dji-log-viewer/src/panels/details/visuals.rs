//! The small drawings of the details, each as wide as the panel and a legend under it: the charge
//! of a battery and the flight modes along the flight.

use egui::{vec2, Color32, CornerRadius, Pos2, Rect, Sense, Ui, Vec2};
use flight_model::{Channel, FlightLog};

use crate::theme;
use crate::timeline::clock;

const BAR: f32 = 6.0;
const LEGEND_LINE: f32 = 18.0;
const DOT: f32 = 7.0;
/// Between two parts of a legend
const LEGEND_GAP: f32 = 14.0;
/// Most flight modes in the legend: the longest ones
const MOST_MODES: usize = 5;

pub(super) enum Visual {
    Charge(Charge),
    Modes(Modes),
}

impl Visual {
    pub(super) fn ui(&self, ui: &mut Ui) {
        match self {
            Visual::Charge(charge) => charge_bar(ui, *charge),
            Visual::Modes(modes) => modes_strip(ui, modes),
        }
    }
}

/// The charge of a battery at the start and at the end of the log, in percent, and the color of
/// what is left: amber under the low warning, red under the critical one
#[derive(Clone, Copy)]
pub(super) struct Charge {
    pub start: f64,
    pub end: f64,
    pub color: Color32,
}

/// What was empty at the start, the charge used during the flight and the charge left, across
/// 0 to 100 % from left to right
fn charge_bar(ui: &mut Ui, charge: Charge) {
    let start = charge.start.clamp(0.0, 100.0);
    let end = charge.end.clamp(0.0, start);
    let used = start - end;
    let (bar, response) = ui.allocate_exact_size(vec2(ui.available_width(), BAR), Sense::hover());
    let spoken = format!("Charge: {start:.0} % at the start, {used:.0} % used, {end:.0} % left");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &spoken));
    let (empty_color, used_color, left_color) = (theme::ink_3(), theme::accent(), charge.color);
    let painter = ui.painter();
    track(painter, bar, empty_color);
    // Each part from where it starts to the right end, the next over it
    part(painter, bar, 1.0 - start / 100.0, 1.0, used_color);
    part(painter, bar, 1.0 - end / 100.0, 1.0, left_color);
    legend(
        ui,
        &[
            (empty_color, theme::ink_3(), format!("{start:.0}% at start")),
            (used_color, used_color, format!("{used:.0}% used")),
            (left_color, left_color, format!("{end:.0}% left")),
        ],
    );
}

/// The flight modes along the flight: where each ran, as shares of the log's duration, and the
/// time spent in each
pub(super) struct Modes {
    runs: Vec<(f64, f64, Color32)>,
    /// The longest first
    totals: Vec<(String, f64, Color32)>,
}

pub(super) fn modes(flight: &FlightLog) -> Option<Modes> {
    let states = flight.states.get(&Channel::FlightMode)?;
    let t = &flight.timeline.t;
    let (first, last) = (*t.first()?, *t.last()?);
    let span = last - first;
    if span <= 0.0 {
        return None;
    }
    let time = |frame: usize| t.get(frame).copied().unwrap_or(last);
    let mut runs = Vec::new();
    let mut totals: Vec<(String, f64, Color32)> = Vec::new();
    for (start, end, value) in states.runs(t.len()) {
        let color = theme::state_color(Channel::FlightMode, value).unwrap_or(theme::line());
        let (from, to) = (time(start), time(end));
        runs.push(((from - first) / span, (to - first) / span, color));
        match totals.iter_mut().find(|(label, ..)| *label == value.label) {
            Some(total) => total.1 += to - from,
            None => totals.push((value.label.clone(), to - from, color)),
        }
    }
    totals.sort_by(|a, b| b.1.total_cmp(&a.1));
    Some(Modes { runs, totals })
}

fn modes_strip(ui: &mut Ui, modes: &Modes) {
    const STRIP: f32 = 10.0;
    let (strip, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), STRIP), Sense::hover());
    let spoken: Vec<String> = modes
        .totals
        .iter()
        .map(|(label, time, _)| format!("{label} {}", clock(*time)))
        .collect();
    let spoken = format!("Flight modes: {}", spoken.join(", "));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &spoken));
    let painter = ui.painter();
    track(painter, strip, theme::line());
    for &(from, to, color) in &modes.runs {
        let rect = Rect::from_x_y_ranges(
            strip.left() + strip.width() * from as f32..=strip.left() + strip.width() * to as f32,
            strip.y_range(),
        );
        let corners = |at_end: bool| if at_end { (STRIP / 2.0) as u8 } else { 0 };
        let radius = CornerRadius {
            nw: corners(from <= 0.0),
            sw: corners(from <= 0.0),
            ne: corners(to >= 1.0),
            se: corners(to >= 1.0),
        };
        painter.rect_filled(rect, radius, color);
    }
    let parts: Vec<_> = modes
        .totals
        .iter()
        .take(MOST_MODES)
        .map(|(label, time, color)| (*color, theme::ink_3(), format!("{label} {}", clock(*time))))
        .collect();
    legend(ui, &parts);
}

/// The whole of a bar, rounded at its ends
fn track(painter: &egui::Painter, bar: Rect, color: Color32) {
    painter.rect_filled(bar, CornerRadius::same((bar.height() / 2.0) as u8), color);
}

/// The part of a bar between two shares of its width: round where it ends the bar, square where
/// it meets another part
fn part(painter: &egui::Painter, bar: Rect, from: f64, to: f64, color: Color32) {
    if to <= from {
        return;
    }
    let x = |share: f64| bar.left() + bar.width() * share.clamp(0.0, 1.0) as f32;
    let round = (bar.height() / 2.0) as u8;
    let at = |end: bool| if end { round } else { 0 };
    let radius = CornerRadius {
        nw: at(from <= 0.0),
        sw: at(from <= 0.0),
        ne: at(to >= 1.0),
        se: at(to >= 1.0),
    };
    painter.rect_filled(
        Rect::from_x_y_ranges(x(from)..=x(to), bar.y_range()),
        radius,
        color,
    );
}

/// A legend centered under a drawing: a dot of its color before each part, the parts going to
/// the next line when the panel is narrow
fn legend(ui: &mut Ui, parts: &[(Color32, Color32, String)]) {
    let font = theme::body(11.5);
    let galleys: Vec<_> = parts
        .iter()
        .map(|(dot, ink, text)| {
            (
                *dot,
                ui.painter()
                    .layout_no_wrap(text.clone(), font.clone(), *ink),
            )
        })
        .collect();
    let width = ui.available_width();
    // The parts in lines as wide as the panel holds
    let mut lines: Vec<(Vec<usize>, f32)> = vec![(Vec::new(), 0.0)];
    for (index, (_, galley)) in galleys.iter().enumerate() {
        let part = DOT + 5.0 + galley.size().x;
        let (line, used) = lines.last_mut().expect("a line");
        let with = if line.is_empty() {
            part
        } else {
            *used + LEGEND_GAP + part
        };
        if line.is_empty() || with <= width {
            line.push(index);
            *used = with;
        } else {
            lines.push((vec![index], part));
        }
    }
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(
        vec2(width, LEGEND_LINE * lines.len() as f32),
        Sense::hover(),
    );
    let painter = ui.painter();
    for (row, (line, used)) in lines.iter().enumerate() {
        let y = rect.top() + LEGEND_LINE * (row as f32 + 0.5);
        let mut x = rect.center().x - used / 2.0;
        for &index in line {
            let (color, galley) = &galleys[index];
            let dot = Rect::from_center_size(Pos2::new(x + DOT / 2.0, y), Vec2::splat(DOT));
            painter.rect_filled(dot, CornerRadius::same(2), *color);
            x += DOT + 5.0;
            let size = galley.size();
            painter.galley(
                Pos2::new(x, y - size.y / 2.0),
                galley.clone(),
                theme::ink_3(),
            );
            x += size.x + LEGEND_GAP;
        }
    }
}
