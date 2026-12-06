//! Values at the playhead and the totals of the flight, flowing in as many columns as the panel's
//! width holds, like a wrapping row

use egui::{Align, Layout, Ui, Vec2};
use flight_commands::Session;
use flight_model::{BatteryChannel, BatteryId, Channel, FlightLog, Quantity};

use crate::theme;
use crate::ui::widgets;
use crate::units::Units;

/// Room between two columns, and between two rows
const COLUMN_GAP: f32 = 24.0;
const ROW_GAP: f32 = 14.0;

pub fn ui(ui: &mut Ui, flight: &FlightLog, session: &Session, units: Units) {
    let t = session.playhead();
    let now = now(flight, t, units);
    let totals = totals(flight, units);
    // One width of column for both groups, so that their columns line up
    let column = now
        .iter()
        .chain(&totals)
        .map(|r| widgets::readout_width(ui, r.color.is_some(), r.label, &r.text, r.unit))
        .fold(0.0, f32::max);
    egui::ScrollArea::vertical().show(ui, |ui| {
        widgets::section_label(ui, "At the playhead");
        ui.add_space(8.0);
        flow(ui, column, &now);
        ui.add_space(20.0);
        widgets::section_label(ui, "Flight");
        ui.add_space(8.0);
        flow(ui, column, &totals);
    });
}

struct Readout {
    color: Option<egui::Color32>,
    label: &'static str,
    text: String,
    unit: &'static str,
}

impl Readout {
    /// A number, or a dash without its unit when it is missing (NaN, a battery not read yet)
    fn number(
        color: Option<egui::Color32>,
        label: &'static str,
        value: Option<f64>,
        precision: usize,
        unit: &'static str,
    ) -> Self {
        match value.filter(|v| v.is_finite()) {
            Some(v) => Readout {
                color,
                label,
                text: widgets::number(v, precision),
                unit,
            },
            None => Readout {
                color,
                label,
                text: "—".to_owned(),
                unit: "",
            },
        }
    }
}

/// The flight mode, then the values of the channels, at `t`
fn now(flight: &FlightLog, t: f64, units: Units) -> Vec<Readout> {
    let battery = Channel::Battery(BatteryId::Total, BatteryChannel::ChargeLevel);
    let channels = [
        (Channel::HeightAboveTakeoff, "Height", 1),
        (Channel::HorizontalSpeed, "Speed", 1),
        (Channel::VerticalSpeed, "Vertical speed", 1),
        (Channel::DistanceToHome, "Distance to home", 0),
        (battery, "Battery", 0),
        (Channel::Satellites, "Satellites", 0),
    ];
    let mode = flight.state_at(Channel::FlightMode, t).map(|mode| Readout {
        color: theme::state_color(Channel::FlightMode, mode),
        label: "Flight mode",
        text: mode.label.clone(),
        unit: "",
    });
    let values = channels.into_iter().map(|(channel, label, precision)| {
        let quantity = channel.info().quantity;
        Readout::number(
            Some(theme::channel_color(channel)),
            label,
            flight
                .value_at(channel, t)
                .map(|v| units.convert(quantity, v)),
            precision,
            units.unit(quantity),
        )
    });
    mode.into_iter().chain(values).collect()
}

/// The totals of the flight
fn totals(flight: &FlightLog, units: Units) -> Vec<Readout> {
    let summary = &flight.summary;
    let length = units.unit(Quantity::Length);
    let speed = units.unit(Quantity::Speed);
    [
        ("Duration", Some(summary.duration / 60.0), 1, "min"),
        ("Air time", summary.air_time.map(|s| s / 60.0), 1, "min"),
        (
            "Max height",
            summary
                .max_height
                .map(|m| units.convert(Quantity::Length, m)),
            0,
            length,
        ),
        (
            "Distance",
            summary.distance_traveled.map(|m| units.distance(m).0),
            2,
            units.distance(0.0).1,
        ),
        (
            "Max speed",
            summary
                .max_horizontal_speed
                .map(|v| units.convert(Quantity::Speed, v)),
            1,
            speed,
        ),
        ("Charge used", summary.charge_used, 0, "%"),
    ]
    .into_iter()
    .map(|(label, value, precision, unit)| Readout::number(None, label, value, precision, unit))
    .collect()
}

/// The readouts in rows of as many columns of at least `column` as the width holds, the columns
/// sharing the width
fn flow(ui: &mut Ui, column: f32, readouts: &[Readout]) {
    let width = ui.available_width();
    let count = columns(width, column, COLUMN_GAP).min(readouts.len().max(1));
    let cell = ((width - COLUMN_GAP * (count - 1) as f32) / count as f32).max(column.min(width));
    for (index, row) in readouts.chunks(count).enumerate() {
        if index > 0 {
            ui.add_space(ROW_GAP);
        }
        // Aligned on their tops: a centered row would step each cell down
        ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.x = COLUMN_GAP;
            for r in row {
                ui.allocate_ui_with_layout(
                    Vec2::new(cell, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(cell);
                        widgets::text_readout(ui, r.color, r.label, &r.text, r.unit);
                    },
                );
            }
        });
    }
}

/// How many columns of at least `column` fit in `width`, one at least
fn columns(width: f32, column: f32, gap: f32) -> usize {
    (((width + gap) / (column + gap)).floor() as usize).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_follow_the_width() {
        assert_eq!(columns(100.0, 120.0, 24.0), 1);
        assert_eq!(columns(264.0, 120.0, 24.0), 2);
        assert_eq!(columns(263.0, 120.0, 24.0), 1);
        assert_eq!(columns(800.0, 120.0, 24.0), 5);
    }
}
